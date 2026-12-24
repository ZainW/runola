//! The command line driven as a person does, in a sandbox of its own, so its output and exit
//! codes are what a terminal sees.

use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

use runola_core::store::Library;
use tempfile::TempDir;

/// A runtime lock folder all tests in this process share, before any meeting lock is taken.
fn shared_runtime() -> &'static Path {
    static RUNTIME: std::sync::OnceLock<TempDir> = std::sync::OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            let dir = tempfile::tempdir().unwrap();
            // SAFETY: set once before any test takes a meeting lock, and only this test binary
            // reads it in the parent process.
            unsafe { std::env::set_var("XDG_RUNTIME_DIR", dir.path()) };
            // A Mac keeps its locks under the home folder and ignores `XDG_RUNTIME_DIR`: so that
            // what this process locks is where a command line given the same home looks, and not
            // in the real home of whoever runs the tests, the home is this folder too.
            #[cfg(target_os = "macos")]
            unsafe {
                std::env::set_var("HOME", dir.path())
            };
            dir
        })
        .path()
}

/// A folder for one sandbox. On a Mac the system's temp folder (`/var/folders/…/T/…`) is so long
/// that the control socket under it can't exist, so the sandbox is made under `/tmp`, which is
/// short there.
fn sandbox_root() -> TempDir {
    if cfg!(target_os = "macos") {
        tempfile::Builder::new().prefix("rn").tempdir_in("/tmp").unwrap()
    } else {
        tempfile::tempdir().unwrap()
    }
}

struct Sandbox {
    tmp: TempDir,
    home: PathBuf,
    config: PathBuf,
    state: PathBuf,
    data: PathBuf,
    cache: PathBuf,
    run: PathBuf,
    library: PathBuf,
}

impl Sandbox {
    fn new() -> Sandbox {
        let _ = shared_runtime();
        let tmp = sandbox_root();
        let dir = |name: &str| tmp.path().join(name);
        let sandbox = Sandbox {
            home: dir("home"),
            config: dir("config"),
            state: dir("state"),
            data: dir("data"),
            cache: dir("cache"),
            run: dir("run"),
            library: dir("library"),
            tmp,
        };
        for path in [&sandbox.home, &sandbox.config, &sandbox.state, &sandbox.data, &sandbox.cache, &sandbox.run] {
            std::fs::create_dir_all(path).unwrap();
        }
        std::fs::create_dir_all(&sandbox.library).unwrap();
        sandbox
    }

    fn sandbox_env(&self, command: &mut Command) {
        command
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.config)
            .env("XDG_STATE_HOME", &self.state)
            .env("XDG_DATA_HOME", &self.data)
            .env("XDG_CACHE_HOME", &self.cache)
            .env("XDG_RUNTIME_DIR", &self.run)
            .env("RUNOLA_LIBRARY", &self.library)
            .env("RUNOLA_KEYRING", "off");
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_runola-cli"));
        command.args(args);
        self.sandbox_env(&mut command);
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn library(&self) -> Library {
        Library::open(&self.library).unwrap()
    }

    /// Where the command line, started in this sandbox, keeps its control socket and its state
    /// folder. Asked of the crate's own functions, run in a process with the sandbox's
    /// environment (see [`print_the_paths_asked_for`]), since the places differ by platform: a
    /// Mac ignores `XDG_*` and uses the home folder.
    fn paths(&self) -> Paths {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", "print_the_paths_asked_for", "--nocapture", "--test-threads=1"]);
        self.sandbox_env(&mut command);
        let out = command.env(ASK_FOR_PATHS, "1").output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        let find = |name: &str| {
            said.lines()
                // The first line follows the harness's "test … ... ".
                .find_map(|line| line.split_once(name).map(|(_, rest)| rest))
                .map(PathBuf::from)
                .unwrap_or_else(|| panic!("no {name} in: {said}"))
        };
        Paths { socket: find("RUNOLA-SOCKET="), state: find("RUNOLA-STATE="), runtime: find("RUNOLA-RUNTIME=") }
    }
}

/// What a sandboxed command line uses, as it works it out.
struct Paths {
    socket: PathBuf,
    state: PathBuf,
    runtime: PathBuf,
}

const ASK_FOR_PATHS: &str = "RUNOLA_TEST_ASK_FOR_PATHS";

/// Not a test: [`Sandbox::paths`] runs this binary again with a sandbox's environment, and this
/// says what the crate's path functions make of it. Run on its own it does nothing.
#[test]
fn print_the_paths_asked_for() {
    if std::env::var_os(ASK_FOR_PATHS).is_none() {
        return;
    }
    use runola_core::paths;
    println!("RUNOLA-SOCKET={}", paths::socket_path().unwrap().display());
    println!("RUNOLA-STATE={}", paths::state_dir().unwrap().display());
    println!("RUNOLA-RUNTIME={}", paths::runtime_dir().unwrap().display());
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn assert_success(out: &Output) {
    assert!(out.status.success(), "exit {:?}\nstdout: {}\nstderr: {}", out.status.code(), stdout(out), stderr(out));
}

fn create_meeting(library: &Library, title: &str, at: &str) -> runola_core::store::Meeting {
    let _ = shared_runtime();
    let mut meeting = library.create(title, at.parse().unwrap()).unwrap();
    meeting.set_notes("- my notes").unwrap();
    meeting
        .set_transcript(&runola_core::stt::Transcript {
            engine: "test".into(),
            segments: vec![runola_core::stt::Segment {
                speaker: "s1".into(),
                start_ms: 0,
                end_ms: 900,
                text: "Hello.".into(),
            }],
        })
        .unwrap();
    meeting.rename_speaker("s1", "Priya").unwrap();
    meeting.set_enhanced("## Notes\n\n## Action items\n- Priya: do the thing\n", "model").unwrap();
    meeting
}

fn enable_assistants(sandbox: &Sandbox, access: &str) {
    assert_success(&sandbox.run(&["assistants", "on"]));
    assert_success(&sandbox.run(&["assistants", "access", access]));
}

fn mcp_session(
    sandbox: &Sandbox,
    calls: &[(u64, &str, serde_json::Value)],
) -> (Vec<serde_json::Value>, String, String) {
    mcp_session_within(sandbox, calls, Duration::from_secs(120))
}

fn mcp_session_within(
    sandbox: &Sandbox,
    calls: &[(u64, &str, serde_json::Value)],
    limit: Duration,
) -> (Vec<serde_json::Value>, String, String) {
    let mut input = String::new();
    input.push_str(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"clientInfo\":{\"name\":\"test\",\"version\":\"1\"}}}\n",
    );
    input.push_str("{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n");
    for (id, tool, args) in calls {
        let request = serde_json::json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": tool, "arguments": args},
        });
        input.push_str(&request.to_string());
        input.push('\n');
    }
    let mut child =
        sandbox.command(&["mcp"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    let started = Instant::now();
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if started.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the MCP session did not finish within {limit:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let replies = stdout.lines().filter_map(|line| serde_json::from_str(line).ok()).collect();
    (replies, stdout, stderr)
}

fn dir_exists(path: &Path) -> bool {
    path.exists()
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn shell_word(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// Runs the command line on a pseudo-terminal, so it asks its questions as it would for a
/// person, and calls `on_prompt` once the question is waiting for an answer.
fn interactive(sandbox: &Sandbox, args: &[&str], answer: &str, on_prompt: impl FnOnce()) -> (ExitStatus, String) {
    let mut child_command = Command::new("script");
    if cfg!(target_os = "macos") {
        // BSD `script`: the file to write the typescript to, then the command and its arguments.
        child_command.args(["-q", "/dev/null", env!("CARGO_BIN_EXE_runola-cli")]).args(args);
    } else {
        // util-linux `script`: the command as one string for a shell.
        let command = format!(
            "{} {}",
            shell_word(env!("CARGO_BIN_EXE_runola-cli")),
            args.iter().map(|a| shell_word(a)).collect::<Vec<_>>().join(" ")
        );
        child_command.args(["-qec", &command, "/dev/null"]);
    }
    sandbox.sandbox_env(&mut child_command);
    let mut child = child_command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let reader = std::thread::spawn(move || {
        let mut bytes = [0u8; 256];
        loop {
            match stdout.read(&mut bytes) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(String::from_utf8_lossy(&bytes[..n]).into_owned()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let mut seen = String::new();
    let until = Instant::now() + Duration::from_secs(10);
    while !(seen.contains("to the trash?") && seen.contains("[y/N]")) {
        let left = until.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(chunk) => seen.push_str(&chunk),
            Err(_) => {
                let _ = child.kill();
                panic!("the question never came: {seen:?}");
            }
        }
    }
    on_prompt();
    writeln!(stdin, "{answer}").unwrap();
    let _ = stdin.flush();
    // Kept open until the child is gone: a Mac's `script` passes on the end of its input as the
    // terminal's end-of-file before the answer queued ahead of it, and the question then reads
    // nothing.
    let status = child.wait().unwrap();
    drop(stdin);
    let mut err = String::new();
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_string(&mut err);
    }
    let _ = reader.join();
    for chunk in rx.try_iter() {
        seen.push_str(&chunk);
    }
    seen.push_str(&err);
    (status, seen)
}

/// The human output is what master's was, byte for byte, on the platform the fixture was made on.
#[test]
#[cfg(target_os = "linux")]
fn doctor_human_output_matches_master_byte_for_byte() {
    let sandbox = Sandbox::new();
    let out = sandbox.run(&["doctor"]);
    assert_success(&out);
    assert!(out.stderr.is_empty(), "stderr: {}", stderr(&out));
    let expected = if cfg!(feature = "local") {
        include_str!("fixtures/doctor-human-local.txt")
    } else {
        include_str!("fixtures/doctor-human-nolocal.txt")
    };
    let expected = expected.replace("{{SANDBOX}}", &sandbox.tmp.path().display().to_string());
    assert_eq!(stdout(&out), expected, "doctor's human output changed from master's");
}

/// On every platform `--json` carries the checks the human output shows, in its order.
#[test]
fn doctor_json_carries_the_checks_the_human_output_shows_in_order() {
    let sandbox = Sandbox::new();
    let out = sandbox.run(&["doctor"]);
    assert_success(&out);
    let human = stdout(&out);
    let json_out = sandbox.run(&["doctor", "--json"]);
    assert_success(&json_out);
    let rows: Vec<serde_json::Value> = serde_json::from_str(&stdout(&json_out)).unwrap();
    assert!(!rows.is_empty());
    for row in &rows {
        assert!(row["check"].is_string(), "{row}");
        assert!(row["ok"].is_boolean(), "{row}");
        assert!(row["detail"].is_string(), "{row}");
        assert!(row.get("fix").is_some(), "{row}");
    }
    // Each check's words are in the human output, one after another, and a fix after its check.
    let mut from = 0;
    for row in &rows {
        let detail = row["detail"].as_str().unwrap();
        let at = human[from..].find(detail).unwrap_or_else(|| panic!("{detail:?} not found in order in:\n{human}"));
        from += at + detail.len();
        if let Some(fix) = row["fix"].as_str() {
            let at = human[from..].find(fix).unwrap_or_else(|| panic!("fix {fix:?} not found in order in:\n{human}"));
            from += at + fix.len();
        }
    }
}

struct FakeService {
    requests: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

#[test]
fn the_cli_and_mcp_tell_the_caller_when_recording_has_only_been_accepted() {
    use serde_json::json;
    use std::sync::Mutex;

    let sandbox = Sandbox::new();
    enable_assistants(&sandbox, "record");
    let attempt = Mutex::new((false, None));
    let _service = FakeService::start(&sandbox, move |request| {
        let (starting, failed) = &mut *attempt.lock().unwrap();
        Some(match request["op"].as_str()? {
            "ping" => json!({"ok": true}),
            "start" | "toggle" => {
                *starting = true;
                *failed = (request["title"] == "Fail").then_some("no audio device");
                json!({"ok": true, "meeting": "mtest", "pending": true})
            }
            "status" => {
                let status = match *failed {
                    Some(message) if !*starting => json!({
                        "version": "test", "start_failed": {"meeting": "mtest", "message": message}
                    }),
                    _ if *starting => json!({"version": "test", "starting": "mtest"}),
                    _ => json!({"version": "test"}),
                };
                if failed.is_some() {
                    *starting = false;
                }
                json!({"ok": true, "status": status})
            }
            "stop" => {
                *starting = false;
                json!({"ok": true, "meeting": "mtest", "cancelled_start": true})
            }
            _ => return None,
        })
    });
    for command in ["start", "toggle"] {
        let out = sandbox.run(&[command]);
        assert_success(&out);
        assert_eq!(stdout(&out).trim(), "Recording is starting…");
        assert!(stdout(&sandbox.run(&["status"])).contains("starting recording…"));
        assert_eq!(stdout(&sandbox.run(&["stop"])).trim(), "Recording start cancelled.");
    }
    let out = sandbox.run(&["record", "Fail"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("Recording is starting…"));
    assert!(stderr(&out).contains("no audio device"));
    assert!(stdout(&sandbox.run(&["status"])).contains("no audio device"));

    let tool = |name| {
        let (replies, _, _) = mcp_session(&sandbox, &[(2, name, json!({}))]);
        let reply = replies.iter().find(|reply| reply["id"] == 2).unwrap();
        assert!(reply["result"]["structuredContent"].is_object(), "{reply}");
        reply["result"]["structuredContent"].clone()
    };
    let accepted = tool("start_recording");
    assert_eq!(accepted["starting"], true);
    assert_eq!(accepted["recording"], false);
    assert_eq!(tool("recording_status")["meeting"], accepted["meeting"]);
    assert_eq!(tool("stop_recording")["note"], "Recording start cancelled.");
    assert_eq!(tool("recording_status")["recording"], false);
}

impl FakeService {
    fn start(
        sandbox: &Sandbox,
        handler: impl Fn(&serde_json::Value) -> Option<serde_json::Value> + Send + 'static,
    ) -> FakeService {
        // Where the command line will look for it, whatever the platform says that is.
        let path = sandbox.paths().socket;
        let _ = std::fs::remove_file(&path);
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = requests.clone();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let done = stop.clone();
        let handle = std::thread::spawn(move || {
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        use std::io::{BufRead, BufReader, Write};
                        // macOS gives an accepted socket the listener's non-blocking flag, and Linux
                        // does not. The command line may not have written its request yet, so a
                        // non-blocking read here sees WouldBlock, drops the connection, and the
                        // command line reports "couldn't reach Runola: Broken pipe (os error 32)".
                        stream.set_nonblocking(false).unwrap();
                        let mut reader = BufReader::new(stream.try_clone().unwrap());
                        let mut line = String::new();
                        if reader.read_line(&mut line).is_err() {
                            continue;
                        }
                        let request: serde_json::Value = serde_json::from_str(&line).unwrap();
                        seen.lock().unwrap().push(request.clone());
                        let Some(reply) = handler(&request) else { continue };
                        let mut stream = stream;
                        let _ = writeln!(stream, "{reply}");
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        FakeService { requests, stop, handle: Some(handle) }
    }

    fn requests(&self) -> Vec<serde_json::Value> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for FakeService {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn status_reply(window: bool) -> serde_json::Value {
    serde_json::json!({
        "ok": true,
        "status": {
            "version": "test", "recording": null, "working": [], "problems": [],
            "stopped": [], "window": window,
        },
    })
}

#[test]
fn trash_asks_a_running_service_even_without_a_window_and_is_refused_while_edited() {
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let meeting = create_meeting(&library, "Pricing call", "2026-11-16T15:00:00[UTC]");
    let folder = meeting.id();
    let service = FakeService::start(&sandbox, move |request| match request["op"].as_str().unwrap_or_default() {
        "status" => Some(status_reply(false)),
        "trash" => Some(serde_json::json!({
            "ok": false,
            "error": "it is open for editing; finish or cancel the notes edit first",
        })),
        _ => Some(serde_json::json!({"ok": true})),
    });
    let out = sandbox.run(&["trash", &meeting.id(), "--yes"]);
    assert_eq!(out.status.code(), Some(5), "busy is exit 5\nstdout: {}\nstderr: {}", stdout(&out), stderr(&out));
    assert!(stderr(&out).contains("it is open for editing"), "{}", stderr(&out));
    assert!(meeting.dir().join("meeting.json").is_file(), "the meeting was not moved");
    let requests = service.requests();
    assert!(
        requests.iter().any(|r| r["op"] == "trash" && r["meeting"] == folder),
        "the CLI asked the running service even with no window showing: {requests:?}"
    );
    assert!(!requests.iter().any(|r| r["op"] == "changed"), "{requests:?}");
}

#[test]
fn trash_lets_a_running_service_move_the_meeting() {
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let meeting = create_meeting(&library, "Pricing call", "2026-11-16T15:00:00[UTC]");
    let folder = meeting.id();
    let dir = meeting.dir().to_path_buf();
    let service = FakeService::start(&sandbox, move |request| match request["op"].as_str().unwrap_or_default() {
        "status" => Some(status_reply(false)),
        "trash" => {
            std::fs::remove_dir_all(&dir).unwrap();
            Some(serde_json::json!({"ok": true, "meeting": request["meeting"]}))
        }
        _ => Some(serde_json::json!({"ok": true})),
    });
    let out = sandbox.run(&["trash", &meeting.id(), "--yes"]);
    assert_success(&out);
    assert!(stdout(&out).contains("Moved \"Pricing call\" to the trash."), "{}", stdout(&out));
    assert!(!meeting.dir().exists(), "the service moved the folder");
    let requests = service.requests();
    assert!(requests.iter().any(|r| r["op"] == "trash" && r["meeting"] == folder), "{requests:?}");
    assert!(!requests.iter().any(|r| r["op"] == "changed"), "no extra changed notice: {requests:?}");
}

#[test]
fn trash_refuses_when_the_running_service_gives_an_unclear_status() {
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let meeting = create_meeting(&library, "Pricing call", "2026-11-16T15:00:00[UTC]");
    let service = FakeService::start(&sandbox, |request| match request["op"].as_str().unwrap_or_default() {
        "status" => Some(serde_json::json!({"ok": true})),
        _ => Some(serde_json::json!({"ok": true})),
    });
    let out = sandbox.run(&["trash", &meeting.id(), "--yes"]);
    assert_eq!(out.status.code(), Some(5), "{}", stderr(&out));
    assert!(stderr(&out).contains("Runola is running but didn't answer"), "{}", stderr(&out));
    assert!(meeting.dir().join("meeting.json").is_file(), "nothing was moved");
    assert!(!service.requests().iter().any(|r| r["op"] == "trash"));
}

#[test]
fn trash_refuses_when_the_running_service_does_not_answer_the_request() {
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let meeting = create_meeting(&library, "Pricing call", "2026-11-16T15:00:00[UTC]");
    let service = FakeService::start(&sandbox, |request| match request["op"].as_str().unwrap_or_default() {
        "status" => Some(status_reply(false)),
        "trash" => None,
        _ => Some(serde_json::json!({"ok": true})),
    });
    let out = sandbox.run(&["trash", &meeting.id(), "--yes"]);
    assert_eq!(out.status.code(), Some(5), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("Runola didn't answer in time; check whether the meeting was moved"),
        "{}",
        stderr(&out)
    );
    assert!(meeting.dir().join("meeting.json").is_file(), "nothing was moved");
    assert!(service.requests().iter().any(|r| r["op"] == "trash"));
}

#[test]
fn mcp_errors_never_show_paths_and_list_action_items_reports_unreadable() {
    let kinds: Vec<(&str, Vec<u8>)> = vec![
        ("notes.md", vec![0xff, 0xfe]),
        ("enhanced.md", vec![0xff, 0xfe]),
        ("transcript.json", b"{ not json".to_vec()),
        ("action-items.json", b"{ not json".to_vec()),
        ("meeting.json", b"{".to_vec()),
    ];
    for (file, bytes) in kinds {
        let sandbox = Sandbox::new();
        let library = sandbox.library();
        let meeting = create_meeting(&library, "Pricing call", "2026-11-16T15:00:00[UTC]");
        let mut hidden = create_meeting(&library, "Hidden Salary Review", "2026-11-15T15:00:00[UTC]");
        hidden.set_keep_from_assistants(true).unwrap();
        let hidden_folder = hidden.id();
        enable_assistants(&sandbox, "read,edit,write_up");
        std::fs::write(meeting.dir().join(file), &bytes).unwrap();
        std::fs::write(hidden.dir().join(file), &bytes).unwrap();
        let id = meeting.id();
        let calls = vec![
            (2, "runola_status", serde_json::json!({})),
            (3, "list_meetings", serde_json::json!({})),
            (4, "list_action_items", serde_json::json!({"status": "all"})),
            (5, "search_meetings", serde_json::json!({"query": "Pricing"})),
            (6, "read_meeting", serde_json::json!({"meeting": id})),
            (7, "read_transcript", serde_json::json!({"meeting": id})),
            (8, "rename_speaker", serde_json::json!({"meeting": id, "speaker": "s1", "name": "Priya"})),
            (9, "retitle_meeting", serde_json::json!({"meeting": id, "title": "Pricing call"})),
            (10, "write_up_meeting", serde_json::json!({"meeting": id})),
            (11, "rewrite_notes", serde_json::json!({"meeting": id})),
            (12, "start_recording", serde_json::json!({})),
            (13, "stop_recording", serde_json::json!({})),
        ];
        let (replies, out, err) = mcp_session(&sandbox, &calls);
        // The paths as written, and as the system resolves them (`/tmp` is `/private/tmp` on a Mac).
        let spelled = |path: &Path| {
            let mut names = vec![path.display().to_string()];
            names.extend(path.canonicalize().ok().map(|p| p.display().to_string()));
            names
        };
        let mut secrets = spelled(&sandbox.library);
        secrets.extend(spelled(&sandbox.home));
        let leaked = |said: &str| secrets.iter().any(|path| said.contains(path.as_str()));
        assert!(!leaked(&err), "{file}: stderr leaked a path: {err}");
        assert!(!leaked(&out), "{file}: stdout leaked a path: {out}");
        let log_path = sandbox.paths().state.join("assistants.jsonl");
        let log = std::fs::read_to_string(&log_path).unwrap_or_default();
        assert!(!leaked(&log), "{file}: activity log leaked a path: {log}");
        for secret in [hidden_folder.as_str(), "Hidden Salary Review"] {
            assert!(!out.contains(secret), "{file}: stdout named a hidden meeting: {out}");
            assert!(!err.contains(secret), "{file}: stderr named a hidden meeting: {err}");
            assert!(!log.contains(secret), "{file}: activity log named a hidden meeting: {log}");
        }
        assert!(replies.iter().any(|r| r["id"] == 11), "{file}: the last call was answered");

        if file == "meeting.json" {
            assert!(err.contains("2 meetings' details couldn't be read"), "{err}");
            for (id, tool) in [(2, "status"), (3, "meetings"), (4, "items"), (5, "search")] {
                let reply = replies.iter().find(|r| r["id"] == id).unwrap();
                let count = reply["result"]["structuredContent"]["unreadable"]["count"].as_u64();
                assert_eq!(count, Some(2), "{tool}: {reply}");
            }
            assert!(
                log.lines().any(|line| line.contains("2 meetings' details couldn't be read")),
                "the activity log carries the count: {log}"
            );
        }

        // A file that makes the meeting unreadable is named in the list, not silently left out.
        let listed = replies.iter().find(|r| r["id"] == 4).unwrap();
        let out = &listed["result"]["structuredContent"];
        if matches!(file, "enhanced.md" | "action-items.json") {
            assert_eq!(out["unreadable"]["count"], 1, "{file}: {listed}");
            assert_eq!(out["unreadable"]["meetings"][0], "Pricing call", "{file}: {listed}");
        }
    }
}

/// Makes a FIFO at `path` with the platform call an app's file read could meet.
#[cfg(unix)]
fn fifo(path: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "making a FIFO at {}: {}", path.display(), std::io::Error::last_os_error());
}

#[test]
#[cfg(unix)]
fn mcp_sessions_skip_fifo_files_quickly_and_count_them_unreadable() {
    // A FIFO where meeting.json should be: listing must not block, and the folder counts as
    // unreadable rather than breaking the list.
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let visible = create_meeting(&library, "Pricing call", "2026-11-16T15:00:00[UTC]");
    let mystery = library.root().join("2026-11-17 10.00 Mystery FIFO");
    std::fs::create_dir(&mystery).unwrap();
    fifo(&mystery.join("meeting.json"));
    enable_assistants(&sandbox, "read");
    let calls = vec![(2, "list_meetings", serde_json::json!({}))];
    let (replies, out, err) = mcp_session_within(&sandbox, &calls, Duration::from_secs(10));
    let listed = replies.iter().find(|r| r["id"] == 2).unwrap_or_else(|| panic!("no answer: {out}\n{err}"));
    let meetings = listed["result"]["structuredContent"]["meetings"].as_array().unwrap();
    assert_eq!(meetings.len(), 1, "{listed}");
    assert_eq!(meetings[0]["title"], "Pricing call", "{listed}");
    assert_eq!(listed["result"]["structuredContent"]["unreadable"]["count"], 1, "{listed}");

    // A FIFO where a content file should be: the meeting stays listed, and saying what it
    // couldn't read is a report, not a wait.
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let meeting = create_meeting(&library, "Pricing call", "2026-11-16T15:00:00[UTC]");
    std::fs::remove_file(meeting.dir().join("enhanced.md")).unwrap();
    fifo(&meeting.dir().join("enhanced.md"));
    enable_assistants(&sandbox, "read");
    let calls = vec![(2, "list_action_items", serde_json::json!({"status": "all"}))];
    let (replies, out, err) = mcp_session_within(&sandbox, &calls, Duration::from_secs(10));
    let listed = replies.iter().find(|r| r["id"] == 2).unwrap_or_else(|| panic!("no answer: {out}\n{err}"));
    let card = &listed["result"]["structuredContent"];
    assert_eq!(card["unreadable"]["count"], 1, "{listed}");
    assert_eq!(card["unreadable"]["meetings"][0], "Pricing call", "{listed}");
}

/// The window's "new notes" mark: a person's `--json` carries it, a terminal reading doesn't
/// clear it, and an assistant never sees it.
#[test]
fn unread_notes_show_in_json_for_a_person_and_never_to_an_assistant() {
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let meeting = create_meeting(&library, "Pricing call", "2026-11-16T15:00:00[UTC]");
    let json = |args: &[&str]| -> serde_json::Value { serde_json::from_str(&stdout(&sandbox.run(args))).unwrap() };
    assert_eq!(json(&["list", "--json"])[0]["unread"], true);
    assert_eq!(json(&["show", &meeting.id(), "--json"])["unread"], true);
    // Reading it in a terminal isn't opening it in the window.
    sandbox.run(&["show", &meeting.id()]);
    assert_eq!(json(&["list", "--json"])[0]["unread"], true);

    enable_assistants(&sandbox, "read");
    let calls = vec![
        (2, "list_meetings", serde_json::json!({})),
        (3, "read_meeting", serde_json::json!({"meeting": meeting.id()})),
    ];
    let (replies, out, err) = mcp_session(&sandbox, &calls);
    for id in [2, 3] {
        let reply = replies.iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("no answer: {out}\n{err}"));
        assert!(!reply.to_string().contains("unread"), "{reply}");
    }

    runola_core::store::Library::open(&sandbox.library).unwrap().find("Pricing").unwrap().mark_notes_read().unwrap();
    assert!(json(&["list", "--json"])[0].get("unread").is_none(), "read meetings carry no mark");
}

#[test]
fn trash_sends_the_uid_it_resolved_and_refuses_a_changed_meeting() {
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let meeting = create_meeting(&library, "Pricing call", "2026-11-16T15:00:00[UTC]");
    let folder = meeting.id();
    let uid = meeting.uid();
    let service = FakeService::start(&sandbox, move |request| match request["op"].as_str().unwrap_or_default() {
        "status" => Some(status_reply(false)),
        "trash" => Some(serde_json::json!({
            "ok": false,
            "error": "the meeting changed while you were deciding; nothing was moved",
        })),
        _ => Some(serde_json::json!({"ok": true})),
    });
    let out = sandbox.run(&["trash", &meeting.id(), "--yes"]);
    assert_eq!(out.status.code(), Some(5), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("the meeting changed while you were deciding; nothing was moved"),
        "{}",
        stderr(&out)
    );
    assert!(meeting.dir().join("meeting.json").is_file(), "nothing was moved");
    let requests = service.requests();
    let sent = requests.iter().find(|r| r["op"] == "trash").expect("a trash request");
    assert_eq!(sent["meeting"], folder, "{sent}");
    assert_eq!(sent["uid"], uid, "the request names the meeting the CLI resolved: {sent}");
}

#[test]
fn trash_timeout_says_to_check_whether_the_meeting_moved() {
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let meeting = create_meeting(&library, "Pricing call", "2026-11-16T15:00:00[UTC]");
    let service = FakeService::start(&sandbox, |request| match request["op"].as_str().unwrap_or_default() {
        "status" => Some(status_reply(false)),
        "trash" => Some(serde_json::json!({
            "ok": false,
            "error": "Runola didn't answer in time",
        })),
        _ => Some(serde_json::json!({"ok": true})),
    });
    let out = sandbox.run(&["trash", &meeting.id(), "--yes"]);
    assert_eq!(out.status.code(), Some(5), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("Runola didn't answer in time; check whether the meeting was moved"),
        "{}",
        stderr(&out)
    );
    assert!(meeting.dir().join("meeting.json").is_file());
    let requests = service.requests();
    assert!(requests.iter().any(|r| r["op"] == "trash"), "{requests:?}");
}

#[test]
fn mcp_assistant_write_up_reports_an_old_service_and_does_not_fall_back() {
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let meeting = create_meeting(&library, "Pricing call", "2026-11-16T15:00:00[UTC]");
    let folder = meeting.id();
    enable_assistants(&sandbox, "read,write_up");
    let service = FakeService::start(&sandbox, move |request| match request["op"].as_str().unwrap_or_default() {
        "status" => Some(status_reply(true)),
        "write_up_for_assistant" | "rewrite_notes_for_assistant" => Some(serde_json::json!({
            "ok": false,
            "error": "this Runola doesn't understand that request (unknown variant); is it older?",
        })),
        "write_up" | "rewrite_notes" => {
            Some(serde_json::json!({"ok": true, "meeting": request["meeting"], "started": false}))
        }
        _ => Some(serde_json::json!({"ok": true})),
    });
    let calls = vec![
        (2, "write_up_meeting", serde_json::json!({"meeting": folder})),
        (3, "rewrite_notes", serde_json::json!({"meeting": folder})),
    ];
    let (replies, out, err) = mcp_session(&sandbox, &calls);
    for id in [2, 3] {
        let reply = replies.iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("no reply {id}: {out}\n{err}"));
        assert_eq!(reply["result"]["isError"], true, "{reply}");
        let said = reply["result"]["content"][0]["text"].as_str().unwrap_or_default();
        assert!(said.contains("restart Runola to finish updating"), "{said}");
    }
    let requests = service.requests();
    assert!(
        !requests.iter().any(|r| matches!(r["op"].as_str(), Some("write_up" | "rewrite_notes"))),
        "the old plain request must not be tried after the assistant one: {requests:?}"
    );
}

#[test]
fn mcp_write_up_and_rewrite_ask_the_service_as_an_assistant() {
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let meeting = create_meeting(&library, "Pricing call", "2026-11-16T15:00:00[UTC]");
    let folder = meeting.id();
    enable_assistants(&sandbox, "read,write_up");
    let service = FakeService::start(&sandbox, move |request| match request["op"].as_str().unwrap_or_default() {
        "status" => Some(status_reply(true)),
        "write_up" | "rewrite_notes" => {
            Some(serde_json::json!({"ok": true, "meeting": request["meeting"], "started": false}))
        }
        _ => Some(serde_json::json!({"ok": true})),
    });
    let calls = vec![
        (2, "write_up_meeting", serde_json::json!({"meeting": folder})),
        (3, "rewrite_notes", serde_json::json!({"meeting": folder})),
    ];
    let (_replies, out, err) = mcp_session(&sandbox, &calls);
    assert!(err.is_empty(), "{err}");
    let requests = service.requests();
    for op in ["write_up_for_assistant", "rewrite_notes_for_assistant"] {
        let sent = requests
            .iter()
            .find(|r| r["op"] == op)
            .unwrap_or_else(|| panic!("{op} wasn't sent to the service; {out}\n{requests:?}"));
        assert_eq!(sent["origin"]["assistant"], true, "{sent}");
        assert!(sent["origin"]["by"].as_str().is_some_and(|by| !by.is_empty()), "{sent}");
        assert!(sent["uid"].as_str().is_some_and(|uid| uid.starts_with('m')), "{sent}");
    }
}

#[test]
fn keep_refuses_when_the_recording_is_already_gone() {
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let mut gone = create_meeting(&library, "Pricing call", "2026-11-10T09:00:00[UTC]");
    std::fs::write(gone.mic_track(), b"audio").unwrap();
    gone.modify(|meta| {
        meta.audio_removed = Some(runola_core::store::AudioRemoved { at: jiff::Timestamp::now(), after_days: 30 });
    })
    .unwrap();
    let out = sandbox.run(&["keep", &gone.id()]);
    assert!(!out.status.success(), "nothing to keep: {out:?}");
    let said = stderr(&out);
    assert!(said.contains("recording") && said.contains("already gone"), "{said}");
    assert!(!library.find(&gone.id()).unwrap().meta.keep_audio);

    let kept = create_meeting(&library, "Design crit", "2026-11-11T09:00:00[UTC]");
    assert_success(&sandbox.run(&["keep", &kept.id()]));
    let shown = sandbox.run(&["show", &kept.id(), "--json"]);
    assert_success(&shown);
    let value: serde_json::Value = serde_json::from_str(&stdout(&shown)).unwrap();
    assert_eq!(value["keep_audio"], true);
}

#[test]
fn trash_on_a_busy_meeting_exits_with_the_busy_code() {
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let meeting = create_meeting(&library, "Pricing call", "2026-11-10T09:00:00[UTC]");
    let claimed = library.find(&meeting.id()).unwrap();
    let _claim = claimed.claim().unwrap();
    let mut command = sandbox.command(&["trash", &meeting.id(), "--yes"]);
    command.env("XDG_RUNTIME_DIR", shared_runtime());
    // Where this process took the claim, as the command line finds it on a Mac.
    #[cfg(target_os = "macos")]
    command.env("HOME", shared_runtime());
    let out = command.output().unwrap();
    assert_eq!(out.status.code(), Some(5), "busy is exit 5\nstdout: {}\nstderr: {}", stdout(&out), stderr(&out));
    assert!(meeting.dir().join("meeting.json").is_file(), "the meeting is still there");
}

#[test]
fn declining_trash_with_json_says_nothing_was_moved_and_exits_zero() {
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let meeting = create_meeting(&library, "Pricing call", "2026-11-10T09:00:00[UTC]");
    let (status, said) = interactive(&sandbox, &["trash", &meeting.id(), "--json"], "n", || {});
    assert!(status.success(), "declining exits 0 as other confirm-first commands do: {said}");
    let start = said.find('{').expect("a JSON answer");
    let value: serde_json::Value =
        serde_json::Deserializer::from_str(&said[start..]).into_iter().next().unwrap().unwrap();
    assert_eq!(value["moved"], false, "{said}");
    assert_eq!(value["message"], "Nothing was moved.", "{said}");
    assert!(meeting.dir().join("meeting.json").is_file(), "nothing was moved");
}

#[test]
fn trash_refuses_when_the_runtime_folder_is_unusable() {
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let meeting = create_meeting(&library, "Pricing call", "2026-11-10T09:00:00[UTC]");
    // The folder the command line keeps its socket in, made a file. On Linux it is told where
    // that is; on a Mac it is under the state folder, wherever the home folder puts it.
    let mut command = sandbox.command(&["trash", &meeting.id(), "--yes"]);
    if cfg!(target_os = "linux") {
        let unusable = sandbox.tmp.path().join("not a runtime folder");
        std::fs::write(&unusable, "not a folder").unwrap();
        command.env("XDG_RUNTIME_DIR", &unusable);
    } else {
        let runtime = sandbox.paths().runtime;
        std::fs::remove_dir_all(&runtime).unwrap();
        std::fs::write(&runtime, "not a folder").unwrap();
    }
    let out = command.output().unwrap();
    assert_eq!(out.status.code(), Some(5), "not safe to act alone: {} {}", stdout(&out), stderr(&out));
    let said = stderr(&out);
    assert!(said.contains("Runola is running but didn't answer"), "{said}");
    assert!(meeting.dir().join("meeting.json").is_file(), "the meeting is still there");
}

/// A Runola whose socket path is too long to bind keeps its window, so the command line can't
/// take the silence for an empty room. On Linux the runtime folder can be pointed somewhere
/// long; on a Mac the path follows the home folder, which the sandbox keeps short on purpose.
#[cfg(target_os = "linux")]
#[test]
fn trash_refuses_when_the_socket_path_is_too_long_to_ask_a_running_runola() {
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let meeting = create_meeting(&library, "Pricing call", "2026-11-10T09:00:00[UTC]");
    let long = sandbox.tmp.path().join("r".repeat(120));
    std::fs::create_dir_all(&long).unwrap();
    std::fs::set_permissions(&long, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let mut command = sandbox.command(&["trash", &meeting.id(), "--yes"]);
    command.env("XDG_RUNTIME_DIR", &long);
    let out = command.output().unwrap();
    assert_eq!(out.status.code(), Some(5), "not safe to act alone: {} {}", stdout(&out), stderr(&out));
    let said = stderr(&out);
    assert!(said.contains("too long") && said.contains("nothing was moved"), "{said}");
    assert!(meeting.dir().join("meeting.json").is_file(), "the meeting is still there");
}

#[test]
fn trash_refuses_when_the_folder_changed_while_deciding() {
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let first = create_meeting(&library, "Pricing call", "2026-11-10T09:00:00[UTC]");
    let second = create_meeting(&library, "Design crit", "2026-11-11T09:00:00[UTC]");
    let first_dir = first.dir().to_path_buf();
    let second_dir = second.dir().to_path_buf();
    let held = sandbox.tmp.path().join("held");
    let swap_first = first_dir.clone();
    let swap_second = second_dir.clone();
    let swap_held = held.clone();
    let (status, said) = interactive(&sandbox, &["trash", &first.id()], "y", move || {
        // Someone moves the meeting just shown away and puts another one in its folder.
        std::fs::rename(&swap_first, &swap_held).unwrap();
        std::fs::rename(&swap_second, &swap_first).unwrap();
    });
    assert!(!status.success(), "refused: {said}");
    assert!(said.contains("the meeting changed while you were deciding; nothing was moved"), "{said}");
    assert!(held.is_dir(), "the meeting first shown is still there");
    assert!(first_dir.join("meeting.json").is_file(), "the meeting swapped in wasn't moved either");
}

#[test]
fn trash_refuses_a_symlinked_meeting_folder() {
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let outside = Library::open(sandbox.tmp.path().join("outside")).unwrap();
    let target = create_meeting(&outside, "Outside", "2026-11-10T09:00:00[UTC]");
    let link = library.root().join("alias");
    std::os::unix::fs::symlink(target.dir(), &link).unwrap();

    let out = sandbox.run(&["trash", "alias", "--yes"]);
    assert!(!out.status.success(), "a symlink isn't moved: {out:?}");
    let said = stderr(&out);
    assert!(said.contains("link") && said.contains("wasn't moved"), "{said}");
    assert!(dir_exists(target.dir()), "the folder it pointed at is still there");
    assert!(std::fs::symlink_metadata(&link).is_ok(), "and the link is still there");
}
