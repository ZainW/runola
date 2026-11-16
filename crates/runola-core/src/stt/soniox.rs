//! Soniox's asynchronous file API: upload, transcribe, poll, fetch, delete.
//!
//! Audio leaves the machine with this engine. Everything uploaded is deleted again as soon as
//! the transcript is back. What Soniox acknowledged creating is written down first (in a private
//! file in Runola's state folder: ids only, never audio or keys), so a deletion that fails, or a
//! run cut off by a crash, is tried again the next time Soniox is used.
//!
//! Soniox's API takes no idempotency key, as far as its reference says, so a request that
//! creates something is sent again only when it certainly didn't arrive (no connection, or an
//! answer saying it wasn't taken: 408, 429, 503). After an answer that leaves it unknown (a
//! dropped connection mid-request, 500, 502, 504) it isn't repeated: that could upload or
//! transcribe twice and leave a copy nobody knows to delete. The write-up fails as one that may
//! pass, and is tried again later from the start; whatever Soniox may have kept from the lost
//! request is beyond Runola's reach.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::json;
use ureq::Agent;

use super::{Engine, Piece, Utterance, group};
use crate::jobs::Cancel;

pub const DEFAULT_BASE_URL: &str = "https://api.soniox.com/v1";
pub const DEFAULT_MODEL: &str = "stt-async-v6";

/// Soniox takes files of up to 300 minutes. Longer tracks go in parts of at most this, which
/// leaves room for a track whose length is read a little short.
const LONGEST_FILE: Duration = Duration::from_secs(290 * 60);
/// A transcription never takes this long, even of the longest file: the most time spent
/// waiting for one, checks and pauses included.
const GIVE_UP_AFTER: Duration = Duration::from_secs(60 * 60);
/// How many checks in a row may go unanswered before the transcription is given up on. Each
/// waits about twice as long as the last, starting at 4 s: about two minutes in all.
const CHECKS_TO_REPEAT: u32 = 5;
/// How many times a request Soniox didn't answer (or answered "busy") is made again.
const REQUESTS_TO_REPEAT: u32 = 4;
/// The first wait before a request is made again. Each one after waits about twice as long.
const FIRST_WAIT: Duration = Duration::from_secs(2);
/// No wait is longer than this, whatever Soniox asks for.
const LONGEST_WAIT: Duration = Duration::from_secs(120);

/// How long each kind of request may take. An upload has no limit on the whole, which would
/// depend on the connection, only on going quiet.
const QUICK_REQUEST: Duration = Duration::from_secs(30);
const UPLOAD_STALL: Duration = Duration::from_secs(60);
const ANSWER_AFTER_UPLOAD: Duration = Duration::from_secs(5 * 60);
const FETCH_STALL: Duration = Duration::from_secs(60);
const FETCH_AT_MOST: Duration = Duration::from_secs(15 * 60);
/// Things left at Soniox are given up on after this long. Runola assumes nothing about how long
/// Soniox keeps them; it only stops trying.
const FORGET_AFTER: Duration = Duration::from_secs(30 * 24 * 60 * 60);

enum Check {
    Answered(Status),
    /// No answer, and how long Soniox asked to be left alone, if it did.
    Unreachable(anyhow::Error, Option<Duration>),
}
/// A transcript runs to megabytes of tokens for a long meeting.
const MAX_TRANSCRIPT_BYTES: u64 = 256 * 1024 * 1024;

/// Soniox couldn't be reached, or said it was too busy, for longer than it was worth waiting.
/// Unlike a refused key, this may well pass by itself.
#[derive(Debug)]
pub struct Unreachable;

impl std::fmt::Display for Unreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Soniox couldn't be reached")
    }
}

impl std::error::Error for Unreachable {}

/// Whether a request is worth making again, given how the last try went.
fn worth_repeating(status: Option<u16>) -> bool {
    match status {
        // No answer at all: the network, a timeout, a dropped connection.
        None => true,
        Some(code) => matches!(code, 408 | 429) || (500..600).contains(&code),
    }
}

/// Whether a request that creates something certainly wasn't taken, so sending it again can't
/// make a second one: no connection was made, or the answer says it wasn't accepted.
fn certainly_not_taken(outcome: &Result<u16, &ureq::Error>) -> bool {
    match outcome {
        Ok(code) => matches!(code, 408 | 429 | 503),
        Err(ureq::Error::HostNotFound | ureq::Error::ConnectionFailed) => true,
        Err(ureq::Error::Timeout(ureq::Timeout::Resolve | ureq::Timeout::Connect)) => true,
        Err(ureq::Error::Io(e)) => {
            matches!(e.kind(), std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound)
        }
        Err(_) => false,
    }
}

/// How long to wait before try number `attempt` (from 1) is made again: twice as long each
/// time from `first`, plus up to a quarter more at random, so many clients that failed together
/// don't all come back together.
fn backoff(first: Duration, attempt: u32) -> Duration {
    let nominal = first.saturating_mul(1 << attempt.saturating_sub(1).min(16)).min(LONGEST_WAIT);
    nominal + nominal.mul_f64(jitter() * 0.25)
}

/// A number from 0 to 1 that differs from call to call. Good enough to spread retries out.
fn jitter() -> f64 {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    let mixed = (u64::from(nanos) ^ 0x9e37_79b9_7f4a_7c15).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    (mixed >> 11) as f64 / (1u64 << 53) as f64
}

/// What a `Retry-After` header asks for, when it gives seconds.
fn retry_after(response: &ureq::http::Response<ureq::Body>) -> Option<Duration> {
    let seconds: u64 = response.headers().get("retry-after")?.to_str().ok()?.trim().parse().ok()?;
    Some(Duration::from_secs(seconds).min(LONGEST_WAIT))
}

/// Whether a request may be sent again after a try that went wrong.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Repeat {
    /// Reading or deleting: doing it twice is the same as once.
    Freely,
    /// Creating something: only when the first certainly wasn't taken.
    IfNotTaken,
}

pub struct Soniox {
    agent: Agent,
    base_url: String,
    api_key: String,
    model: String,
    language_hints: Vec<String>,
    poll_every: Duration,
    first_wait: Duration,
    give_up_after: Duration,
    cancel: Cancel,
    /// Where what was created at Soniox is noted until it is deleted. `None` notes nothing.
    journal: Option<PathBuf>,
}

impl Soniox {
    pub fn new(api_key: impl Into<String>) -> Self {
        let agent = Agent::config_builder()
            .http_status_as_error(false)
            .user_agent(concat!("runola/", env!("CARGO_PKG_VERSION")))
            .timeout_connect(Some(Duration::from_secs(15)))
            .build()
            .into();
        Self {
            agent,
            base_url: DEFAULT_BASE_URL.to_owned(),
            api_key: api_key.into(),
            model: DEFAULT_MODEL.to_owned(),
            language_hints: Vec::new(),
            poll_every: Duration::from_secs(2),
            first_wait: FIRST_WAIT,
            give_up_after: GIVE_UP_AFTER,
            cancel: Cancel::never(),
            journal: None,
        }
    }

    pub fn base_url(mut self, url: impl Into<String>) -> Self {
        self.base_url = url.into().trim_end_matches('/').to_owned();
        self
    }

    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = model.into();
        self
    }

    /// Languages to expect, as ISO codes. Empty lets Soniox detect them.
    pub fn language_hints(mut self, hints: Vec<String>) -> Self {
        self.language_hints = hints;
        self
    }

    pub fn poll_every(mut self, interval: Duration) -> Self {
        self.poll_every = interval;
        self
    }

    /// The first wait before a request that failed in passing is made again.
    pub fn first_wait(mut self, wait: Duration) -> Self {
        self.first_wait = wait;
        self
    }

    /// The longest a transcription is waited for, checks and pauses included.
    pub fn give_up_after(mut self, wait: Duration) -> Self {
        self.give_up_after = wait;
        self
    }

    /// Stops between requests and while waiting, once `cancel` is set, deleting what was
    /// uploaded on the way out.
    pub fn cancel(mut self, cancel: Cancel) -> Self {
        self.cancel = cancel;
        self
    }

    /// Notes what is created at Soniox in `path` until it is deleted, so it is deleted later if
    /// it can't be now.
    pub fn journal(mut self, path: impl Into<PathBuf>) -> Self {
        self.journal = Some(path.into());
        self
    }

    /// Makes a request, and makes it again (waiting longer each time) while Soniox can't be
    /// reached or says it is busy, as far as `repeat` allows. Any other answer, success or not,
    /// is returned as it is.
    fn send(
        &self,
        doing: &str,
        repeat: Repeat,
        request: impl Fn() -> Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Result<ureq::http::Response<ureq::Body>> {
        let mut attempt = 0;
        loop {
            self.cancel.check()?;
            attempt += 1;
            let outcome = request();
            let may_repeat =
                repeat == Repeat::Freely || certainly_not_taken(&outcome.as_ref().map(|r| r.status().as_u16()));
            let (why, asked) = match outcome {
                Ok(response) if !worth_repeating(Some(response.status().as_u16())) => return Ok(response),
                Ok(response) => (anyhow::anyhow!("HTTP {}", response.status()), retry_after(&response)),
                Err(e) => (anyhow::Error::new(e), None),
            };
            if !may_repeat {
                return Err(why.context(Unreachable).context(format!(
                    "{doing}: Soniox may or may not have taken it, so it wasn't sent again, which could have made a second copy"
                )));
            }
            if attempt > REQUESTS_TO_REPEAT {
                return Err(why.context(Unreachable).context(doing.to_owned()));
            }
            let wait = asked.unwrap_or_else(|| backoff(self.first_wait, attempt));
            log::warn!("{doing}: {why:#}; trying again in {:.0} s", wait.as_secs_f32());
            self.cancel.sleep(wait)?;
        }
    }

    fn auth(&self) -> String {
        format!("Bearer {}", self.api_key)
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{path}", self.base_url)
    }

    /// Sends the track as it is read from disk, never whole in memory: the multipart head,
    /// the file, the tail, with their length said up front. Each try opens the file afresh.
    fn upload(&self, audio: &Path) -> Result<String> {
        let name = audio.file_name().unwrap_or_default().to_string_lossy().replace(['"', '\r', '\n'], "");
        let size = std::fs::metadata(audio).with_context(|| format!("reading {}", audio.display()))?.len();
        // Long and time-seeded, so it cannot turn up inside the audio.
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let boundary = format!("runola-boundary-{nanos:032x}-{size:016x}");
        let head = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\
             Content-Type: audio/ogg\r\n\r\n"
        );
        let tail = format!("\r\n--{boundary}--\r\n");
        let length = head.len() as u64 + size + tail.len() as u64;

        let doing = "uploading audio to Soniox";
        let response = self.send(doing, Repeat::IfNotTaken, || {
            let file = std::fs::File::open(audio).map_err(ureq::Error::Io)?;
            // A track that changed size since is sent as it was measured, never past it.
            let body = std::io::Cursor::new(head.clone().into_bytes())
                .chain(file.take(size))
                .chain(std::io::Cursor::new(tail.clone().into_bytes()));
            self.agent
                .post(self.url("files"))
                .config()
                .timeout_per_write(Some(UPLOAD_STALL))
                .timeout_recv_response(Some(ANSWER_AFTER_UPLOAD))
                .build()
                .header("Authorization", self.auth())
                .header("Content-Length", length.to_string())
                .content_type(format!("multipart/form-data; boundary={boundary}"))
                .send(ureq::SendBody::from_owned_reader(body))
        })?;
        let file: Created = read_json(response, doing)?;
        self.note(&format!("files/{}", file.id));
        Ok(file.id)
    }

    fn start(&self, file_id: &str, diarize: bool) -> Result<String> {
        let mut request = json!({
            "model": self.model,
            "file_id": file_id,
            "enable_speaker_diarization": diarize,
        });
        if !self.language_hints.is_empty() {
            request["language_hints"] = json!(self.language_hints);
        }
        let doing = "starting Soniox transcription";
        let response = self.send(doing, Repeat::IfNotTaken, || {
            self.agent
                .post(self.url("transcriptions"))
                .config()
                .timeout_global(Some(QUICK_REQUEST))
                .build()
                .header("Authorization", self.auth())
                .send_json(&request)
        })?;
        let created: Created = read_json(response, doing)?;
        self.note(&format!("transcriptions/{}", created.id));
        Ok(created.id)
    }

    fn wait(&self, id: &str) -> Result<()> {
        let deadline = Instant::now() + self.give_up_after;
        let mut failed = 0;
        loop {
            self.cancel.check()?;
            if Instant::now() >= deadline {
                bail!(
                    "Soniox transcription {id} did not finish in {} minutes, so it was given up on",
                    self.give_up_after.as_secs() / 60
                );
            }
            let pause = match self.check(id)? {
                Check::Answered(status) => {
                    failed = 0;
                    match status.status.as_str() {
                        "completed" => return Ok(()),
                        // The API reference says `error`; one of its error texts says `failed`.
                        "error" | "failed" => bail!(
                            "Soniox could not transcribe the audio: {}",
                            status.error_message.or(status.error_type).unwrap_or_else(|| "no reason given".into())
                        ),
                        _ => self.poll_every,
                    }
                }
                // The transcription carries on at Soniox whether or not it can be reached, and
                // giving up deletes it, so a check that fails in passing is made again.
                Check::Unreachable(why, asked) if failed < CHECKS_TO_REPEAT => {
                    failed += 1;
                    log::warn!("{why:#}; checking again");
                    asked.unwrap_or_else(|| backoff(self.first_wait * 2, failed))
                }
                Check::Unreachable(why, _) => return Err(why.context(Unreachable)),
            };
            // Never past the deadline: the last look is at it.
            self.cancel.sleep(pause.min(deadline.saturating_duration_since(Instant::now())))?;
        }
    }

    /// Asks how a transcription is doing. Not getting an answer (the network dropped, Soniox is
    /// busy) says nothing about the transcription itself, so it is not an error here.
    fn check(&self, id: &str) -> Result<Check> {
        let doing = "checking Soniox transcription";
        let request = self
            .agent
            .get(self.url(&format!("transcriptions/{id}")))
            .config()
            .timeout_global(Some(QUICK_REQUEST))
            .build()
            .header("Authorization", self.auth());
        let response = match request.call() {
            Ok(response) => response,
            Err(e) => return Ok(Check::Unreachable(anyhow::Error::new(e).context(doing), None)),
        };
        let status = response.status();
        if worth_repeating(Some(status.as_u16())) {
            return Ok(Check::Unreachable(anyhow::anyhow!("{doing}: HTTP {status}"), retry_after(&response)));
        }
        Ok(Check::Answered(read_json(response, doing)?))
    }

    /// Fetches a finished transcript. A long one is tens of megabytes, so a connection that
    /// drops part-way through is fetched again too.
    fn fetch(&self, id: &str) -> Result<Vec<Token>> {
        let doing = "fetching Soniox transcript";
        let url = self.url(&format!("transcriptions/{id}/transcript"));
        let mut attempt = 0;
        loop {
            attempt += 1;
            let response = self.send(doing, Repeat::Freely, || {
                self.agent
                    .get(&url)
                    .config()
                    .timeout_per_read(Some(FETCH_STALL))
                    .timeout_global(Some(FETCH_AT_MOST))
                    .build()
                    .header("Authorization", self.auth())
                    .call()
            })?;
            match read_json::<TranscriptBody>(response, doing) {
                Ok(transcript) => return Ok(transcript.tokens),
                Err(e) if attempt <= REQUESTS_TO_REPEAT && cut_off(&e) => {
                    let wait = backoff(self.first_wait, attempt);
                    log::warn!("{e:#}; trying again in {:.0} s", wait.as_secs_f32());
                    self.cancel.sleep(wait)?;
                }
                Err(e) if cut_off(&e) => return Err(e.context(Unreachable)),
                Err(e) => return Err(e),
            }
        }
    }

    /// Removes something created at Soniox, once, quickly. Gone already counts as removed.
    /// What can't be removed now stays noted for [`Soniox::clean_up_earlier`].
    fn delete(&self, path: &str) -> bool {
        let outcome = self
            .agent
            .delete(self.url(path))
            .config()
            .timeout_global(Some(QUICK_REQUEST))
            .build()
            .header("Authorization", self.auth())
            .call();
        let removed = match outcome {
            Ok(response) if response.status().is_success() || response.status().as_u16() == 404 => true,
            Ok(response) => {
                log::warn!(
                    "couldn't delete {path} from Soniox yet (HTTP {}); it is tried again later",
                    response.status()
                );
                false
            }
            Err(e) => {
                log::warn!("couldn't delete {path} from Soniox yet ({e}); it is tried again later");
                false
            }
        };
        if removed {
            self.forget(path);
        } else {
            in_use().remove(&self.key(path));
        }
        removed
    }

    /// Deletes what earlier runs left at Soniox: deletions that failed, and runs cut off by a
    /// crash. What another running Runola is still working with is left to it.
    pub fn clean_up_earlier(&self) {
        let Some(journal) = &self.journal else { return };
        let pending = Journal::read(journal);
        for entry in pending.entries.iter().filter(|e| e.base == self.base_url) {
            let key = self.key(&entry.path);
            let mine_now = in_use().contains(&key);
            let theirs = entry.pid != std::process::id() && process_alive(entry.pid);
            if mine_now || theirs {
                continue;
            }
            if entry.age() > FORGET_AFTER {
                log::warn!("giving up on deleting {} from Soniox after 30 days", entry.path);
                self.forget(&entry.path);
                continue;
            }
            if self.cancel.is_cancelled() {
                return;
            }
            in_use().insert(key);
            self.delete(&entry.path);
        }
    }

    fn key(&self, path: &str) -> String {
        format!("{} {path}", self.base_url)
    }

    /// Notes something Soniox created, before anything else is done with it.
    fn note(&self, path: &str) {
        in_use().insert(self.key(path));
        let Some(journal) = &self.journal else { return };
        let entry = Pending {
            base: self.base_url.clone(),
            path: path.to_owned(),
            pid: std::process::id(),
            at: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
        };
        if let Err(e) = Journal::change(journal, |pending| pending.entries.push(entry)) {
            log::warn!("couldn't note {path} for deleting from Soniox later: {e:#}");
        }
    }

    fn forget(&self, path: &str) {
        in_use().remove(&self.key(path));
        let Some(journal) = &self.journal else { return };
        let base = &self.base_url;
        if let Err(e) =
            Journal::change(journal, |pending| pending.entries.retain(|e| !(e.base == *base && e.path == path)))
        {
            log::warn!("couldn't take {path} off the list of things to delete from Soniox: {e:#}");
        }
    }
}

impl Engine for Soniox {
    fn name(&self) -> String {
        format!("soniox:{}", self.model)
    }

    fn identity(&self) -> String {
        format!("soniox:{} hints={} at {}", self.model, self.language_hints.join(","), self.base_url)
    }

    fn longest_track(&self) -> Option<Duration> {
        Some(LONGEST_FILE)
    }

    fn transcribe_track(&self, audio: &Path, diarize: bool) -> Result<Vec<Utterance>> {
        let file_id = self.upload(audio)?;
        let tokens = self.start(&file_id, diarize).and_then(|id| {
            let tokens = self.wait(&id).and_then(|()| self.fetch(&id));
            self.delete(&format!("transcriptions/{id}"));
            tokens
        });
        self.delete(&format!("files/{file_id}"));
        Ok(utterances(&tokens?))
    }
}

/// What this process is working with at Soniox right now, so a clean-up leaves it be.
fn in_use() -> std::sync::MutexGuard<'static, std::collections::HashSet<String>> {
    static IN_USE: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::LazyLock::new(Default::default);
    IN_USE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn process_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        // SAFETY: signal 0 checks the process exists, sending nothing.
        let alive = unsafe { libc::kill(pid as libc::pid_t, 0) } == 0;
        alive || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

/// The things created at Soniox and not yet deleted.
#[derive(Default, Serialize, Deserialize)]
struct Journal {
    entries: Vec<Pending>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Pending {
    /// Which Soniox: its API address.
    base: String,
    /// `files/<id>` or `transcriptions/<id>`.
    path: String,
    /// The process that created it.
    pid: u32,
    /// When, in seconds since 1970.
    at: u64,
}

impl Pending {
    fn age(&self) -> Duration {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        Duration::from_secs(now.saturating_sub(self.at))
    }
}

impl Journal {
    fn read(path: &Path) -> Journal {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                log::warn!("ignoring {}: {e}", path.display());
                Journal::default()
            }),
            Err(_) => Journal::default(),
        }
    }

    /// Changes the journal as it is on disk now, with every other Runola kept out meanwhile.
    fn change(path: &Path, edit: impl FnOnce(&mut Journal)) -> Result<()> {
        if let Some(dir) = path.parent() {
            crate::paths::private_dir(dir)?;
        }
        let _held = crate::fsx::Lock::wait(&path.with_extension("lock"))?;
        let mut journal = Journal::read(path);
        edit(&mut journal);
        crate::fsx::write_atomic(path, &serde_json::to_vec_pretty(&journal)?, true)
    }
}

/// Where what is created at Soniox is noted until deleted: in Runola's private state folder.
pub fn journal_path() -> Result<PathBuf> {
    // Tests never touch the real state folder.
    if cfg!(test) {
        return Ok(std::env::temp_dir()
            .join(format!("runola-test-{}", std::process::id()))
            .join("soniox-pending.json"));
    }
    Ok(crate::paths::state_dir()?.join("soniox-pending.json"))
}

#[derive(Deserialize)]
struct Created {
    id: String,
}

#[derive(Deserialize)]
struct Status {
    status: String,
    error_type: Option<String>,
    error_message: Option<String>,
}

#[derive(Deserialize)]
struct TranscriptBody {
    tokens: Vec<Token>,
}

#[derive(Deserialize)]
struct Token {
    /// Carries its own leading space, so tokens concatenate into text.
    text: String,
    start_ms: u64,
    end_ms: u64,
    speaker: Option<String>,
    is_audio_event: Option<bool>,
}

/// Whether reading an answer failed because the connection went, not because of what it said.
fn cut_off(error: &anyhow::Error) -> bool {
    matches!(error.downcast_ref::<ureq::Error>(), Some(ureq::Error::Io(_) | ureq::Error::Timeout(_)))
}

fn read_json<T: serde::de::DeserializeOwned>(mut response: ureq::http::Response<ureq::Body>, doing: &str) -> Result<T> {
    let status = response.status();
    if !status.is_success() {
        let detail = response.body_mut().read_to_string().unwrap_or_default();
        let detail: String = detail.chars().take(400).collect();
        match status.as_u16() {
            401 => bail!("{doing}: Soniox rejected the API key"),
            402 => bail!("{doing}: the Soniox account is out of credit or over its budget"),
            _ => bail!("{doing}: HTTP {status} {detail}"),
        }
    }
    response
        .body_mut()
        .with_config()
        .limit(MAX_TRANSCRIPT_BYTES)
        .read_json()
        .with_context(|| format!("{doing}: unexpected response"))
}

fn utterances(tokens: &[Token]) -> Vec<Utterance> {
    // Sounds such as laughter are reported as tokens too; they are not speech.
    let spoken = tokens.iter().filter(|token| token.is_audio_event != Some(true));
    group(spoken.map(|token| Piece {
        text: token.text.clone(),
        start_ms: token.start_ms,
        end_ms: token.end_ms,
        speaker: token.speaker.clone().unwrap_or_else(|| "1".to_owned()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn tokens(json: serde_json::Value) -> Vec<Token> {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn tokens_join_into_utterances_per_speaker() {
        // Shaped like the example in Soniox's speaker diarization docs.
        let got = utterances(&tokens(json!([
            {"text": "How", "start_ms": 100, "end_ms": 200, "confidence": 0.9, "speaker": "1"},
            {"text": " are", "start_ms": 210, "end_ms": 300, "confidence": 0.9, "speaker": "1"},
            {"text": " you", "start_ms": 310, "end_ms": 400, "confidence": 0.9, "speaker": "1"},
            {"text": "?", "start_ms": 400, "end_ms": 410, "confidence": 0.9, "speaker": "1"},
            {"text": " I", "start_ms": 900, "end_ms": 950, "confidence": 0.9, "speaker": "2"},
            {"text": " am", "start_ms": 960, "end_ms": 1000, "confidence": 0.9, "speaker": "2"},
            {"text": " fan", "start_ms": 1010, "end_ms": 1100, "confidence": 0.9, "speaker": "2"},
            {"text": "tastic", "start_ms": 1100, "end_ms": 1300, "confidence": 0.9, "speaker": "2"},
            {"text": ".", "start_ms": 1300, "end_ms": 1310, "confidence": 0.9, "speaker": "2"},
        ])));
        assert_eq!(
            got,
            [
                Utterance { speaker: "1".into(), start_ms: 100, end_ms: 410, text: "How are you?".into() },
                Utterance { speaker: "2".into(), start_ms: 900, end_ms: 1310, text: "I am fantastic.".into() },
            ]
        );
    }

    #[test]
    fn a_long_pause_splits_one_speaker_and_noises_are_skipped() {
        let got = utterances(&tokens(json!([
            {"text": "Right", "start_ms": 0, "end_ms": 300, "confidence": 0.9},
            {"text": ".", "start_ms": 300, "end_ms": 310, "confidence": 0.9},
            {"text": " [laughter]", "start_ms": 400, "end_ms": 900, "confidence": 0.9, "is_audio_event": true},
            {"text": " Next", "start_ms": 4000, "end_ms": 4300, "confidence": 0.9},
            {"text": " item", "start_ms": 4310, "end_ms": 4600, "confidence": 0.9},
        ])));
        let texts: Vec<_> = got.iter().map(|u| (u.start_ms, u.text.as_str())).collect();
        assert_eq!(texts, [(0, "Right."), (4000, "Next item")]);
    }

    #[test]
    fn what_is_kept_for_a_retry_knows_how_soniox_was_asked_and_where() {
        let soniox = || Soniox::new("secret-key").model("stt-async-v6");
        let plain = soniox().identity();
        assert_ne!(soniox().language_hints(vec!["en".into()]).identity(), plain);
        assert_ne!(
            soniox().language_hints(vec!["en".into()]).identity(),
            soniox().language_hints(vec!["fr".into()]).identity()
        );
        assert_ne!(soniox().base_url("https://eu.example.com/v1").identity(), plain);
        assert_eq!(soniox().language_hints(vec!["fr".into()]).name(), soniox().name(), "the name stays plain");
        assert!(!plain.contains("secret-key"));
    }

    /// Plays the part of Soniox and records every request it receives.
    fn fake_soniox(statuses: Vec<&'static str>) -> (String, Arc<Mutex<Vec<String>>>) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", server.server_addr());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            let mut statuses = statuses.into_iter();
            for mut request in server.incoming_requests() {
                let mut body = Vec::new();
                request.as_reader().read_to_end(&mut body).unwrap();
                let body = String::from_utf8_lossy(&body).into_owned();
                let auth = request
                    .headers()
                    .iter()
                    .find(|h| h.field.equiv("Authorization"))
                    .map(|h| h.value.to_string())
                    .unwrap_or_default();
                let line = format!("{} {}", request.method(), request.url());
                log.lock().unwrap().push(format!("{line} [{auth}] {body}"));
                let (code, reply) = match line.as_str() {
                    "POST /v1/files" => (201, json!({"id": "file-1", "filename": "mic.ogg", "size": 3})),
                    "POST /v1/transcriptions" => (201, json!({"id": "tr-1", "status": "queued"})),
                    "GET /v1/transcriptions/tr-1" => match statuses.next().unwrap() {
                        "error" => {
                            (200, json!({"id": "tr-1", "status": "error", "error_message": "Audio is corrupt."}))
                        }
                        "busy" => (503, json!({"message": "try again"})),
                        status => (200, json!({"id": "tr-1", "status": status})),
                    },
                    "GET /v1/transcriptions/tr-1/transcript" => (
                        200,
                        json!({"id": "tr-1", "text": "Hi there.", "tokens": [
                            {"text": "Hi", "start_ms": 10, "end_ms": 90, "confidence": 0.95, "speaker": "1"},
                            {"text": " there", "start_ms": 100, "end_ms": 300, "confidence": 0.95, "speaker": "1"},
                            {"text": ".", "start_ms": 300, "end_ms": 310, "confidence": 0.95, "speaker": "1"},
                        ]}),
                    ),
                    _ if line.starts_with("DELETE ") => (204, json!(null)),
                    _ => (404, json!({"message": "not found"})),
                };
                let response =
                    tiny_http::Response::from_string(if code == 204 { String::new() } else { reply.to_string() })
                        .with_status_code(code);
                request.respond(response).unwrap();
            }
        });
        (base, seen)
    }

    fn audio_file() -> tempfile::NamedTempFile {
        let file = tempfile::Builder::new().suffix(".ogg").tempfile().unwrap();
        std::fs::write(file.path(), b"OggS-not-really").unwrap();
        file
    }

    #[test]
    fn full_exchange_uploads_polls_fetches_and_cleans_up() {
        let (base, seen) = fake_soniox(vec!["queued", "processing", "completed"]);
        let engine = Soniox::new("secret")
            .base_url(base)
            .language_hints(vec!["en".into()])
            .poll_every(Duration::ZERO)
            .first_wait(Duration::ZERO);
        let audio = audio_file();

        let got = engine.transcribe_track(audio.path(), true).unwrap();
        assert_eq!(got, [Utterance { speaker: "1".into(), start_ms: 10, end_ms: 310, text: "Hi there.".into() }]);

        let seen = seen.lock().unwrap();
        let lines: Vec<&str> = seen.iter().map(|l| l.split(" [").next().unwrap()).collect();
        assert_eq!(
            lines,
            [
                "POST /v1/files",
                "POST /v1/transcriptions",
                "GET /v1/transcriptions/tr-1",
                "GET /v1/transcriptions/tr-1",
                "GET /v1/transcriptions/tr-1",
                "GET /v1/transcriptions/tr-1/transcript",
                "DELETE /v1/transcriptions/tr-1",
                "DELETE /v1/files/file-1",
            ]
        );
        assert!(seen.iter().all(|l| l.contains("[Bearer secret]")), "every request is authenticated");
        assert!(seen[0].contains("name=\"file\"") && seen[0].contains("OggS-not-really"));
        let request: serde_json::Value = serde_json::from_str(seen[1].split("] ").nth(1).unwrap()).unwrap();
        assert_eq!(
            request,
            json!({"model": "stt-async-v6", "file_id": "file-1", "enable_speaker_diarization": true, "language_hints": ["en"]})
        );
    }

    #[test]
    fn a_check_that_goes_unanswered_is_made_again() {
        let (base, _) = fake_soniox(vec!["processing", "busy", "busy", "completed"]);
        let engine = Soniox::new("secret").base_url(base).poll_every(Duration::ZERO).first_wait(Duration::ZERO);
        let got = engine.transcribe_track(audio_file().path(), false).unwrap();
        assert_eq!(got[0].text, "Hi there.");
    }

    #[test]
    fn soniox_staying_unreachable_is_an_error_in_the_end() {
        let (base, seen) = fake_soniox(vec!["busy"; 6]);
        let engine = Soniox::new("secret").base_url(base).poll_every(Duration::ZERO).first_wait(Duration::ZERO);
        let error = engine.transcribe_track(audio_file().path(), false).unwrap_err();
        assert!(format!("{error:#}").contains("503"), "{error:#}");
        assert!(seen.lock().unwrap().iter().any(|l| l.starts_with("DELETE /v1/files/file-1")), "still cleaned up");
    }

    #[test]
    fn a_failed_transcription_reports_why_and_still_cleans_up() {
        let (base, seen) = fake_soniox(vec!["processing", "error"]);
        let engine = Soniox::new("secret").base_url(base).poll_every(Duration::ZERO).first_wait(Duration::ZERO);
        let audio = audio_file();

        let error = engine.transcribe_track(audio.path(), false).unwrap_err();
        assert!(error.to_string().contains("Audio is corrupt."), "{error}");
        let seen = seen.lock().unwrap();
        assert!(seen.iter().any(|l| l.starts_with("DELETE /v1/transcriptions/tr-1")));
        assert!(seen.iter().any(|l| l.starts_with("DELETE /v1/files/file-1")));
    }

    /// Soniox having a bad day: each request line answers with the failures queued for it, in
    /// order, and then as Soniox normally would. A failure is a status and a `Retry-After`.
    fn flaky_soniox(failures: Vec<(&'static str, u16, Option<&'static str>)>) -> (String, Arc<Mutex<Vec<String>>>) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", server.server_addr());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            let mut failures = failures;
            for mut request in server.incoming_requests() {
                let _ = request.as_reader().read_to_end(&mut Vec::new());
                let line = format!("{} {}", request.method(), request.url());
                log.lock().unwrap().push(line.clone());
                if let Some(at) = failures.iter().position(|(l, _, _)| *l == line) {
                    let (_, code, after) = failures.remove(at);
                    let mut response = tiny_http::Response::from_string("{}").with_status_code(code);
                    if let Some(after) = after {
                        response.add_header(tiny_http::Header::from_bytes("Retry-After", after).unwrap());
                    }
                    let _ = request.respond(response);
                    continue;
                }
                let (code, reply) = match line.as_str() {
                    "POST /v1/files" => (201, json!({"id": "file-1"})),
                    "POST /v1/transcriptions" => (201, json!({"id": "tr-1", "status": "queued"})),
                    "GET /v1/transcriptions/tr-1" => (200, json!({"id": "tr-1", "status": "completed"})),
                    "GET /v1/transcriptions/tr-1/transcript" => (
                        200,
                        json!({"id": "tr-1", "text": "Hi.", "tokens": [
                            {"text": "Hi.", "start_ms": 10, "end_ms": 90, "confidence": 0.95, "speaker": "1"},
                        ]}),
                    ),
                    _ if line.starts_with("DELETE ") => (204, json!(null)),
                    _ => (404, json!({"message": "not found"})),
                };
                let text = if code == 204 { String::new() } else { reply.to_string() };
                let _ = request.respond(tiny_http::Response::from_string(text).with_status_code(code));
            }
        });
        (base, seen)
    }

    fn patient(base: String) -> Soniox {
        Soniox::new("secret").base_url(base).poll_every(Duration::ZERO).first_wait(Duration::ZERO)
    }

    fn count(seen: &Mutex<Vec<String>>, line: &str) -> usize {
        seen.lock().unwrap().iter().filter(|l| *l == line).count()
    }

    #[test]
    fn requests_soniox_was_too_busy_for_are_made_again() {
        let (base, seen) = flaky_soniox(vec![
            ("POST /v1/files", 503, None),
            ("POST /v1/files", 429, Some("1")),
            ("POST /v1/transcriptions", 503, None),
            ("POST /v1/transcriptions", 408, None),
            ("GET /v1/transcriptions/tr-1/transcript", 500, None),
        ]);
        let started = Instant::now();
        let got = patient(base).transcribe_track(audio_file().path(), false).unwrap();
        assert_eq!(got[0].text, "Hi.");
        assert!(started.elapsed() >= Duration::from_secs(1), "Soniox asked for a second's wait, and got it");
        assert_eq!(count(&seen, "POST /v1/files"), 3);
        assert_eq!(count(&seen, "POST /v1/transcriptions"), 3);
        assert_eq!(count(&seen, "GET /v1/transcriptions/tr-1/transcript"), 2);
        assert_eq!(count(&seen, "DELETE /v1/files/file-1"), 1, "and cleaned up after");
    }

    #[test]
    fn a_refused_request_is_not_made_again_and_what_was_uploaded_is_deleted() {
        let (base, seen) = flaky_soniox(vec![("POST /v1/transcriptions", 400, None)]);
        let error = patient(base).transcribe_track(audio_file().path(), false).unwrap_err();
        assert!(format!("{error:#}").contains("HTTP 400"), "{error:#}");
        assert!(crate::pipeline::lasting(&error), "trying again unchanged won't help");
        assert_eq!(count(&seen, "POST /v1/transcriptions"), 1);
        assert_eq!(count(&seen, "DELETE /v1/files/file-1"), 1);
    }

    #[test]
    fn soniox_staying_busy_is_given_up_on_as_something_that_may_pass() {
        let (base, seen) = flaky_soniox(vec![("POST /v1/files", 503, None); 8]);
        let error = patient(base).transcribe_track(audio_file().path(), false).unwrap_err();
        assert_eq!(count(&seen, "POST /v1/files"), 1 + REQUESTS_TO_REPEAT as usize);
        assert!(error.downcast_ref::<Unreachable>().is_some(), "{error:#}");
        assert!(!crate::pipeline::lasting(&error), "a later try may get through");
    }

    #[test]
    fn no_soniox_at_all_may_pass_too() {
        let engine = Soniox::new("secret").base_url("http://127.0.0.1:9/v1").first_wait(Duration::ZERO);
        let error = engine.transcribe_track(audio_file().path(), false).unwrap_err();
        assert!(!crate::pipeline::lasting(&error), "{error:#}");
    }

    #[test]
    fn a_failed_delete_is_noted_and_tried_again_on_the_next_use() {
        let (base, seen) = flaky_soniox(vec![("DELETE /v1/files/file-1", 503, None)]);
        let dir = tempfile::tempdir().unwrap();
        let journal = dir.path().join("pending.json");
        let engine = patient(base.clone()).journal(&journal);
        let got = engine.transcribe_track(audio_file().path(), false).unwrap();
        assert_eq!(got[0].text, "Hi.", "the transcript doesn't wait for the clean-up");
        assert_eq!(count(&seen, "DELETE /v1/files/file-1"), 1, "one quick try, then on with the transcript");
        let noted = std::fs::read_to_string(&journal).unwrap();
        assert!(noted.contains("files/file-1") && !noted.contains("transcriptions/tr-1"), "{noted}");
        assert!(!noted.contains("secret"), "the key is never written down");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&journal).unwrap().permissions().mode() & 0o777, 0o600);

        // Next time, by another Soniox (another run of Runola), it goes first.
        patient(base).journal(&journal).clean_up_earlier();
        assert_eq!(count(&seen, "DELETE /v1/files/file-1"), 2);
        assert!(!std::fs::read_to_string(&journal).unwrap().contains("files/file-1"));
    }

    #[test]
    fn what_a_crash_left_is_deleted_but_not_what_another_runola_is_using() {
        let (base, seen) = flaky_soniox(vec![]);
        let dir = tempfile::tempdir().unwrap();
        let journal = dir.path().join("pending.json");
        let left = |path: &str, pid: u32| Pending { base: base.clone(), path: path.into(), pid, at: 1 << 40 };
        // A process that has gone (pid far past any real one), and one still running: this test's parent.
        let parent = std::os::unix::process::parent_id();
        Journal::change(&journal, |j| {
            j.entries = vec![left("files/crashed", 999_999_999), left("transcriptions/busy", parent)];
        })
        .unwrap();
        patient(base).journal(&journal).clean_up_earlier();
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen, ["DELETE /v1/files/crashed"]);
        let noted = std::fs::read_to_string(&journal).unwrap();
        assert!(!noted.contains("crashed") && noted.contains("transcriptions/busy"), "{noted}");
    }

    #[test]
    fn a_create_that_may_have_arrived_is_not_sent_twice() {
        for code in [500, 502, 504] {
            let (base, seen) = flaky_soniox(vec![("POST /v1/files", code, None)]);
            let error = patient(base).transcribe_track(audio_file().path(), false).unwrap_err();
            assert_eq!(count(&seen, "POST /v1/files"), 1, "HTTP {code}: no second upload");
            assert!(format!("{error:#}").contains("may or may not have taken it"), "{error:#}");
            assert!(!crate::pipeline::lasting(&error), "a later write-up may get through");
        }
        // A read is safe to repeat whatever happened.
        let (base, seen) = flaky_soniox(vec![("GET /v1/transcriptions/tr-1/transcript", 502, None)]);
        patient(base).transcribe_track(audio_file().path(), false).unwrap();
        assert_eq!(count(&seen, "GET /v1/transcriptions/tr-1/transcript"), 2);
    }

    #[test]
    fn the_wait_has_a_deadline_even_while_checks_go_unanswered() {
        let (base, seen) = fake_soniox(vec!["processing"; 200].into_iter().chain(["busy"; 200]).collect());
        let started = Instant::now();
        let engine = Soniox::new("secret")
            .base_url(base)
            .poll_every(Duration::from_millis(20))
            .first_wait(Duration::from_millis(20))
            .give_up_after(Duration::from_millis(400));
        let error = engine.transcribe_track(audio_file().path(), false).unwrap_err();
        assert!(format!("{error:#}").contains("did not finish"), "{error:#}");
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
        assert!(seen.lock().unwrap().iter().any(|l| l.starts_with("DELETE /v1/files/file-1")), "still cleaned up");
    }

    #[test]
    fn a_cancelled_transcription_stops_waiting_and_cleans_up() {
        let (base, seen) = fake_soniox(vec!["processing"; 1000]);
        let cancel = Cancel::default();
        let engine = Soniox::new("secret").base_url(base).poll_every(Duration::from_millis(20)).cancel(cancel.clone());
        let stop = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            cancel.cancel();
        });
        let error = engine.transcribe_track(audio_file().path(), false).unwrap_err();
        stop.join().unwrap();
        assert!(error.is::<crate::jobs::Cancelled>(), "{error:#}");
        let seen = seen.lock().unwrap();
        assert!(seen.iter().any(|l| l.starts_with("DELETE /v1/transcriptions/tr-1")));
        assert!(seen.iter().any(|l| l.starts_with("DELETE /v1/files/file-1")));
    }

    #[test]
    fn an_upload_is_streamed_from_the_file_with_its_length_said() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", server.server_addr());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut request = server.recv().unwrap();
            let length = request.body_length();
            let chunked = request.headers().iter().any(|h| h.field.equiv("Transfer-Encoding"));
            let mut body = Vec::new();
            request.as_reader().read_to_end(&mut body).unwrap();
            tx.send((length, chunked, body)).unwrap();
            let _ = request.respond(tiny_http::Response::from_string("{}").with_status_code(400));
        });
        let audio = tempfile::Builder::new().suffix(".ogg").tempfile().unwrap();
        let bytes: Vec<u8> = (0..300_000u32).map(|i| (i * 7) as u8).collect();
        std::fs::write(audio.path(), &bytes).unwrap();
        let _ = patient(base).upload(audio.path());
        let (length, chunked, body) = rx.recv().unwrap();
        assert_eq!(length, Some(body.len()), "the length is said up front");
        assert!(!chunked);
        let at = memchr::memmem::find(&body, &bytes[..64]).unwrap();
        assert_eq!(&body[at..at + bytes.len()], &bytes[..], "the file, whole and in order");
    }

    #[test]
    fn waits_grow_and_unanswered_checks_are_given_about_two_minutes() {
        for attempt in 1..=6 {
            let wait = backoff(Duration::from_secs(1), attempt);
            let nominal = Duration::from_secs(1 << (attempt - 1));
            assert!(wait >= nominal && wait <= nominal.mul_f64(1.25), "{attempt}: {wait:?}");
        }
        assert!(backoff(Duration::from_secs(1), 30) <= LONGEST_WAIT.mul_f64(1.25), "never longer than the cap");
        let checks: Duration = (1..=CHECKS_TO_REPEAT).map(|n| backoff(FIRST_WAIT * 2, n)).sum();
        assert!((Duration::from_secs(110)..Duration::from_secs(160)).contains(&checks), "{checks:?}");
    }

    #[test]
    fn only_busy_and_unanswered_requests_are_made_again() {
        for code in [408, 429, 500, 502, 503, 504] {
            assert!(worth_repeating(Some(code)), "{code}");
        }
        for code in [200, 201, 400, 401, 402, 403, 404, 413, 422] {
            assert!(!worth_repeating(Some(code)), "{code}");
        }
        assert!(worth_repeating(None), "no answer at all");
    }
}
