//! Talking to the Runola that is running: the service that owns the microphone and the
//! write-ups. The window, a hotkey, the command line and assistants all reach it here.
//!
//! The socket lives in a folder only this user can enter, and the service also checks who is
//! connecting, so no other account on the machine can reach it. Each connection carries one
//! request as a line of JSON and gets one line back. A bare word (`toggle`, `start`, `stop`,
//! `show`, `quit`) still works, as older builds sent.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Who asked for something, so the service can say who started a recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    /// "Claude Code", "the command line": shown in notifications as it is.
    pub by: String,
    /// An assistant rather than you, so Runola says so where you will see it.
    #[serde(default)]
    pub assistant: bool,
}

impl Origin {
    /// You, from somewhere other than the window.
    pub fn you(by: impl Into<String>) -> Origin {
        Origin { by: by.into(), assistant: false }
    }

    pub fn assistant(by: impl Into<String>) -> Origin {
        Origin { by: by.into(), assistant: true }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Ping,
    Status,
    /// Starts recording, or stops if already recording.
    Toggle {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin: Option<Origin>,
    },
    Start {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin: Option<Origin>,
    },
    Stop {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin: Option<Origin>,
    },
    /// Shows the window, with a meeting open if one is named.
    Show {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        meeting: Option<String>,
    },
    Quit,
    /// Writes a meeting up in the service, as a person's job. With `again`, from a new
    /// transcript. An older service ignored the assistant `origin` field and ran an
    /// assistant's job as a person's, so an assistant's request is a variant of its own; a new
    /// service receiving an old MCP's plain request treats it as a person's for one restart,
    /// which can't be told apart from a person's.
    WriteUp {
        meeting: String,
        #[serde(default)]
        uid: String,
        #[serde(default)]
        again: bool,
    },
    RewriteNotes {
        meeting: String,
        #[serde(default)]
        uid: String,
    },
    /// Writes a meeting up because an assistant asked. A distinct request so an older service
    /// refuses it as one it doesn't know instead of opening files as a person's job would.
    WriteUpForAssistant {
        meeting: String,
        #[serde(default)]
        uid: String,
        #[serde(default)]
        again: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin: Option<Origin>,
    },
    RewriteNotesForAssistant {
        meeting: String,
        #[serde(default)]
        uid: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin: Option<Origin>,
    },
    /// Retitling moves the meeting's folder, so it happens where recordings and write-ups are
    /// tracked.
    SetTitle {
        meeting: String,
        #[serde(default)]
        uid: String,
        title: String,
    },
    /// A meeting was changed on disk by someone else: read it again. A missing folder means
    /// it was moved to the trash and the window should drop it.
    Changed {
        meeting: String,
    },
    /// Moves a meeting's folder to the trash, in the running Runola and under its claim. Refuses
    /// while it is being edited, recorded, played, written up or has unsaved notes.
    Trash {
        meeting: String,
        /// The uid the command line resolved before asking. The service reloads the folder
        /// under its claim and refuses if another meeting is there now.
        #[serde(default)]
        uid: String,
    },
}

impl Request {
    /// What an older build's bare word asked for.
    fn from_word(word: &str) -> Option<Request> {
        Some(match word.trim() {
            "toggle" => Request::Toggle { origin: None },
            "start" => Request::Start { title: None, origin: None },
            "stop" => Request::Stop { origin: None },
            "show" => Request::Show { meeting: None },
            "quit" => Request::Quit,
            _ => return None,
        })
    }
}

/// What the service replies when the app's own thread didn't get to a request in time.
pub const NO_ANSWER: &str = "Runola didn't answer in time";

/// The service's answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The meeting the request was about, by folder name, once it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    /// For a write-up: whether one began. There may have been nothing left to do.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub started: bool,
    /// A recording start was accepted, but audio is not attached yet. `meeting` is its uid.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pending: bool,
    /// A stop cancelled a pending start before it recorded anything.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancelled_start: bool,
}

impl Reply {
    pub fn ok() -> Reply {
        Reply { ok: true, ..Reply::default() }
    }

    pub fn meeting(id: impl Into<String>) -> Reply {
        Reply { ok: true, meeting: Some(id.into()), ..Reply::default() }
    }

    pub fn error(message: impl Into<String>) -> Reply {
        Reply { ok: false, error: Some(message.into()), ..Reply::default() }
    }

    /// The reply as a result, its error as the error.
    pub fn into_result(self) -> anyhow::Result<Reply> {
        match self.ok {
            true => Ok(self),
            false => Err(anyhow::anyhow!(self.error.unwrap_or_else(|| "Runola refused".into()))),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording: Option<Recording>,
    /// The uid reserved for an accepted start that's connecting to audio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starting: Option<String>,
    /// The last start that failed, by uid, until a new start is accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_failed: Option<Problem>,
    /// Meetings being written up now.
    #[serde(default)]
    pub working: Vec<Job>,
    /// Meetings whose write-up failed, and why, since Runola started.
    #[serde(default)]
    pub problems: Vec<Problem>,
    /// Meetings whose write-up was stopped, by folder name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stopped: Vec<String>,
    /// Whether the window is on screen.
    #[serde(default)]
    pub window: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    /// The meeting's folder name.
    pub meeting: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recording {
    /// The meeting's folder name.
    pub meeting: String,
    /// The same uid that was returned while this recording was starting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid: Option<String>,
    pub title: String,
    pub seconds: u64,
    /// Input levels as meter positions, 0 to 1: your microphone, and everyone else.
    #[serde(default)]
    pub mic: f32,
    #[serde(default)]
    pub system: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    /// The meeting's folder name.
    pub meeting: String,
    /// "transcribing… 40%, about 4 min left", "writing the notes…".
    pub step: String,
    /// How far the whole write-up is, out of 100 ([`Step::progress`](crate::pipeline::Step::progress)).
    /// Missing from a Runola that doesn't say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<u8>,
}

/// Why a request didn't reach the service.
#[derive(Debug)]
pub enum CallError {
    /// No Runola is running.
    NotRunning,
    /// The control path is too long to be a socket's address, so no Runola can be asked here.
    /// One may still be running, with its window open: it carries on without the socket.
    NoEndpoint,
    Failed(std::io::Error),
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CallError::NotRunning => write!(f, "Runola isn't running"),
            CallError::NoEndpoint => {
                write!(f, "Runola can't be asked here: the path to its control socket is too long")
            }
            CallError::Failed(e) => write!(f, "couldn't reach Runola: {e}"),
        }
    }
}

impl std::error::Error for CallError {}

/// The longest request or reply accepted, so a stuck or hostile peer can't make it grow.
const LIMIT: u64 = 256 * 1024;

/// Sends a request to the running Runola and waits for its reply.
pub fn call(request: &Request) -> Result<Reply, CallError> {
    let path = crate::paths::socket_path().map_err(|e| CallError::Failed(std::io::Error::other(e)))?;
    call_at(&path, request, Duration::from_secs(30))
}

/// Whether a Runola is running and answering.
pub fn running() -> bool {
    call(&Request::Ping).is_ok_and(|reply| reply.ok)
}

/// Whether `path` is too long to be a socket's address, which is a few dozen bytes less than a
/// path can be (104 on a Mac, 108 on Linux, one of them for the end of the name). No socket can
/// be at such a path, so nothing can be listening there.
pub fn too_long_for_a_socket(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt as _;
    // SAFETY: a zeroed `sockaddr_un` is a valid value, and only its size is read.
    let room = std::mem::size_of_val(&unsafe { std::mem::zeroed::<libc::sockaddr_un>() }.sun_path);
    path.as_os_str().as_bytes().len() >= room
}

pub fn call_at(path: &Path, request: &Request, timeout: Duration) -> Result<Reply, CallError> {
    // Nothing can listen at a path like that, so nothing was asked and nothing "didn't answer".
    // That is not the same as no Runola running: a window that couldn't bind its socket keeps
    // running, and whoever is about to act alone must know it may be there.
    if too_long_for_a_socket(path) {
        return Err(CallError::NoEndpoint);
    }
    let mut stream = UnixStream::connect(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused => CallError::NotRunning,
        _ => CallError::Failed(e),
    })?;
    let failed = CallError::Failed;
    stream.set_write_timeout(Some(Duration::from_secs(5))).map_err(failed)?;
    stream.set_read_timeout(Some(timeout)).map_err(failed)?;
    let mut line = serde_json::to_string(request).map_err(|e| failed(e.into()))?;
    line.push('\n');
    stream.write_all(line.as_bytes()).map_err(failed)?;
    let mut answer = String::new();
    BufReader::new(stream.take(LIMIT)).read_line(&mut answer).map_err(failed)?;
    if answer.trim().is_empty() {
        return Err(failed(std::io::Error::other("Runola closed the connection without answering")));
    }
    serde_json::from_str(&answer).map_err(|e| failed(e.into()))
}

/// Listening for requests. Dropping it stops nothing; the listener lives as long as the process.
pub struct Server {
    pub path: PathBuf,
}

/// Starts answering requests on `path`, calling `handle` for each on a thread of its own.
/// Connections from other users are dropped unanswered. Call it once nobody answers at `path`:
/// whatever is left there then is from a Runola that has gone.
pub fn serve_at(path: &Path, handle: impl Fn(Request) -> Reply + Send + Sync + 'static) -> std::io::Result<Server> {
    // Two Runolas starting at once both find nobody there. A lock held for as long as this
    // process lives settles which one answers, before either touches the socket; the other
    // must not take it, or two would fight over the microphone.
    let lock =
        std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path.with_extension("lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "another Runola is already running"));
        }
        Err(std::fs::TryLockError::Error(e)) => return Err(e),
    }
    static HELD: std::sync::Mutex<Vec<std::fs::File>> = std::sync::Mutex::new(Vec::new());
    HELD.lock().unwrap_or_else(|p| p.into_inner()).push(lock);
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    let handle = Arc::new(handle);
    std::thread::Builder::new().name("runola-control".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let handle = handle.clone();
            let _ = std::thread::Builder::new().name("runola-request".into()).spawn(move || answer(stream, &*handle));
        }
    })?;
    Ok(Server { path: path.to_path_buf() })
}

/// Starts answering at the usual place.
pub fn serve(handle: impl Fn(Request) -> Reply + Send + Sync + 'static) -> anyhow::Result<Server> {
    let path = crate::paths::socket_path()?;
    Ok(serve_at(&path, handle)?)
}

fn answer(stream: UnixStream, handle: &dyn Fn(Request) -> Reply) {
    if !same_user(&stream) {
        log::warn!("refused a control connection from another user");
        return;
    }
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let Ok(reader) = stream.try_clone() else { return };
    let mut line = String::new();
    if BufReader::new(reader.take(LIMIT)).read_line(&mut line).is_err() {
        return;
    }
    let reply = if line.trim_start().starts_with('{') {
        match serde_json::from_str::<Request>(&line) {
            Ok(request) => handle(request),
            Err(e) => Reply::error(format!("this Runola doesn't understand that request ({e}); is it older?")),
        }
    } else {
        match Request::from_word(&line) {
            Some(request) => handle(request),
            None => Reply::error(format!("unknown command \"{}\"", line.trim())),
        }
    };
    let mut stream = stream;
    if let Ok(mut out) = serde_json::to_string(&reply) {
        out.push('\n');
        let _ = stream.write_all(out.as_bytes());
    }
}

/// Whether the process at the other end runs as this user.
fn same_user(stream: &UnixStream) -> bool {
    // SAFETY: geteuid has no preconditions and cannot fail.
    peer_uid(stream).is_some_and(|uid| uid == unsafe { libc::geteuid() })
}

#[cfg(target_os = "linux")]
fn peer_uid(stream: &UnixStream) -> Option<u32> {
    use std::os::fd::AsRawFd;
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the buffer is a ucred of the length passed, and the descriptor is open.
    let done = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    (done == 0).then_some(cred.uid)
}

#[cfg(not(target_os = "linux"))]
fn peer_uid(stream: &UnixStream) -> Option<u32> {
    use std::os::fd::AsRawFd;
    let (mut uid, mut gid) = (0, 0);
    // SAFETY: both out-pointers are valid, and the descriptor is open.
    let done = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
    (done == 0).then_some(uid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn server() -> (tempfile::TempDir, PathBuf, Arc<Mutex<Vec<Request>>>) {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("runola.sock");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        serve_at(&path, move |request| {
            log.lock().unwrap().push(request.clone());
            match request {
                Request::Status => {
                    Reply { status: Some(Status { version: "test".into(), ..Status::default() }), ..Reply::ok() }
                }
                Request::Start { title, .. } => Reply::meeting(title.unwrap_or_default()),
                Request::Stop { .. } => Reply::error("nothing is being recorded"),
                _ => Reply::ok(),
            }
        })
        .unwrap();
        (tmp, path, seen)
    }

    #[test]
    fn requests_get_replies() {
        let (_tmp, path, seen) = server();
        let timeout = Duration::from_secs(5);
        assert!(call_at(&path, &Request::Ping, timeout).unwrap().ok);
        let status = call_at(&path, &Request::Status, timeout).unwrap().status.unwrap();
        assert_eq!(status.version, "test");
        let start = Request::Start { title: Some("Sync".into()), origin: Some(Origin::assistant("Claude Code")) };
        assert_eq!(call_at(&path, &start, timeout).unwrap().meeting.as_deref(), Some("Sync"));
        let refused = call_at(&path, &Request::Stop { origin: None }, timeout).unwrap();
        assert_eq!((refused.ok, refused.error.as_deref()), (false, Some("nothing is being recorded")));
        assert_eq!(seen.lock().unwrap()[2], start, "the origin travels with the request");
    }

    #[test]
    fn bare_words_from_older_builds_still_work() {
        let (_tmp, path, seen) = server();
        let mut stream = UnixStream::connect(&path).unwrap();
        writeln!(stream, "toggle").unwrap();
        let mut answer = String::new();
        BufReader::new(stream).read_line(&mut answer).unwrap();
        assert!(serde_json::from_str::<Reply>(&answer).unwrap().ok);
        assert_eq!(seen.lock().unwrap()[0], Request::Toggle { origin: None });
    }

    #[test]
    fn nonsense_is_refused_with_a_reason() {
        let (_tmp, path, seen) = server();
        for line in ["{\"op\":\"format_disk\"}", "rm -rf"] {
            let mut stream = UnixStream::connect(&path).unwrap();
            writeln!(stream, "{line}").unwrap();
            let mut answer = String::new();
            BufReader::new(stream).read_line(&mut answer).unwrap();
            let reply: Reply = serde_json::from_str(&answer).unwrap();
            assert!(!reply.ok && reply.error.is_some(), "{line}: {answer}");
        }
        assert!(seen.lock().unwrap().is_empty());
    }

    #[test]
    fn nobody_listening_is_not_running() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("runola.sock");
        assert!(matches!(call_at(&missing, &Request::Ping, Duration::from_secs(1)), Err(CallError::NotRunning)));
    }

    #[test]
    fn a_path_too_long_to_be_a_socket_is_its_own_answer_not_a_failure_and_not_nobody_home() {
        let tmp = tempfile::tempdir().unwrap();
        let long = tmp.path().join("a".repeat(120)).join("runola.sock");
        assert!(too_long_for_a_socket(&long));
        assert!(!too_long_for_a_socket(&tmp.path().join("runola.sock")));
        assert!(matches!(call_at(&long, &Request::Ping, Duration::from_secs(1)), Err(CallError::NoEndpoint)));
    }

    #[test]
    fn a_second_runola_does_not_take_the_socket() {
        let (_tmp, path, _) = server();
        let second = serve_at(&path, |_| Reply::error("the second one"));
        assert_eq!(second.err().map(|e| e.kind()), Some(std::io::ErrorKind::AddrInUse));
        assert!(call_at(&path, &Request::Ping, Duration::from_secs(2)).unwrap().ok, "the first still answers");
    }

    #[test]
    fn the_socket_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let (_tmp, path, _) = server();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
}
