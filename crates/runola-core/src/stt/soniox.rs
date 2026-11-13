//! Soniox's asynchronous file API: upload, transcribe, poll, fetch, delete.
//!
//! Audio leaves the machine with this engine. Everything uploaded is deleted
//! again as soon as the transcript is back.

use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::json;
use ureq::Agent;

use super::{Engine, Piece, Utterance, group};

pub const DEFAULT_BASE_URL: &str = "https://api.soniox.com/v1";
pub const DEFAULT_MODEL: &str = "stt-async-v6";

/// Soniox takes files of up to 300 minutes. Longer tracks go in parts of at most this, which
/// leaves room for a track whose length is read a little short.
const LONGEST_FILE: Duration = Duration::from_secs(290 * 60);
/// A transcription never takes this long, even of the longest file.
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

pub struct Soniox {
    agent: Agent,
    base_url: String,
    api_key: String,
    model: String,
    language_hints: Vec<String>,
    poll_every: Duration,
    first_wait: Duration,
}

impl Soniox {
    pub fn new(api_key: impl Into<String>) -> Self {
        let agent = Agent::config_builder()
            .http_status_as_error(false)
            .user_agent(concat!("runola/", env!("CARGO_PKG_VERSION")))
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_global(Some(Duration::from_secs(15 * 60)))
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

    /// Makes a request, and makes it again (waiting longer each time) while Soniox can't be
    /// reached or says it is busy. Any other answer, success or not, is returned as it is.
    fn send(
        &self,
        doing: &str,
        request: impl Fn() -> Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Result<ureq::http::Response<ureq::Body>> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            let (why, asked) = match request() {
                Ok(response) if !worth_repeating(Some(response.status().as_u16())) => return Ok(response),
                Ok(response) => (anyhow::anyhow!("HTTP {}", response.status()), retry_after(&response)),
                Err(e) => (anyhow::Error::new(e), None),
            };
            if attempt > REQUESTS_TO_REPEAT {
                return Err(why.context(Unreachable).context(doing.to_owned()));
            }
            let wait = asked.unwrap_or_else(|| backoff(self.first_wait, attempt));
            log::warn!("{doing}: {why:#}; trying again in {:.0} s", wait.as_secs_f32());
            sleep(wait);
        }
    }

    fn auth(&self) -> String {
        format!("Bearer {}", self.api_key)
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{path}", self.base_url)
    }

    fn upload(&self, audio: &Path) -> Result<String> {
        let bytes = std::fs::read(audio).with_context(|| format!("reading {}", audio.display()))?;
        let name = audio.file_name().unwrap_or_default().to_string_lossy().replace('"', "");
        // Long and time-seeded, so it cannot turn up inside the audio.
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let boundary = format!("runola-boundary-{nanos:032x}-{:016x}", bytes.len());
        let mut body = Vec::with_capacity(bytes.len() + 256);
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\
                 Content-Type: audio/ogg\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(&bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

        let doing = "uploading audio to Soniox";
        let response = self.send(doing, || {
            self.agent
                .post(self.url("files"))
                .header("Authorization", self.auth())
                .content_type(format!("multipart/form-data; boundary={boundary}"))
                .send(&body[..])
        })?;
        let file: Created = read_json(response, doing)?;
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
        let response = self.send(doing, || {
            self.agent.post(self.url("transcriptions")).header("Authorization", self.auth()).send_json(&request)
        })?;
        let created: Created = read_json(response, doing)?;
        Ok(created.id)
    }

    fn wait(&self, id: &str) -> Result<()> {
        let started = Instant::now();
        let mut failed = 0;
        loop {
            let status = match self.check(id)? {
                Check::Answered(status) => status,
                // The transcription carries on at Soniox whether or not it can be reached, and
                // giving up deletes it, so a check that fails in passing is made again.
                Check::Unreachable(why, asked) if failed < CHECKS_TO_REPEAT => {
                    failed += 1;
                    log::warn!("{why:#}; checking again");
                    sleep(asked.unwrap_or_else(|| backoff(self.first_wait * 2, failed)));
                    continue;
                }
                Check::Unreachable(why, _) => return Err(why.context(Unreachable)),
            };
            failed = 0;
            match status.status.as_str() {
                "completed" => return Ok(()),
                // The API reference says `error`; one of its error texts says `failed`.
                "error" | "failed" => bail!(
                    "Soniox could not transcribe the audio: {}",
                    status.error_message.or(status.error_type).unwrap_or_else(|| "no reason given".into())
                ),
                _ if started.elapsed() > GIVE_UP_AFTER => bail!("Soniox transcription {id} did not finish in an hour"),
                _ => sleep(self.poll_every),
            }
        }
    }

    /// Asks how a transcription is doing. Not getting an answer (the network dropped, Soniox is
    /// busy) says nothing about the transcription itself, so it is not an error here.
    fn check(&self, id: &str) -> Result<Check> {
        let doing = "checking Soniox transcription";
        let request = self.agent.get(self.url(&format!("transcriptions/{id}"))).header("Authorization", self.auth());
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
            let response = self.send(doing, || self.agent.get(&url).header("Authorization", self.auth()).call())?;
            match read_json::<TranscriptBody>(response, doing) {
                Ok(transcript) => return Ok(transcript.tokens),
                Err(e) if attempt <= REQUESTS_TO_REPEAT && cut_off(&e) => {
                    let wait = backoff(self.first_wait, attempt);
                    log::warn!("{e:#}; trying again in {:.0} s", wait.as_secs_f32());
                    sleep(wait);
                }
                Err(e) if cut_off(&e) => return Err(e.context(Unreachable)),
                Err(e) => return Err(e),
            }
        }
    }

    /// Removes something uploaded to Soniox, trying again while Soniox is busy. Left alone it
    /// would sit there for thirty days, so a failure is worth a warning but not a lost transcript.
    fn delete(&self, path: &str) {
        let url = self.url(path);
        let outcome =
            self.send("deleting from Soniox", || self.agent.delete(&url).header("Authorization", self.auth()).call());
        match outcome {
            // Already gone is as good as deleted.
            Ok(response) if response.status().is_success() || response.status().as_u16() == 404 => {}
            Ok(response) => log::warn!("could not delete {path} from Soniox: HTTP {}", response.status()),
            Err(e) => log::warn!("could not delete {path} from Soniox: {e:#}"),
        }
    }
}

impl Engine for Soniox {
    fn name(&self) -> String {
        format!("soniox:{}", self.model)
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
            ("POST /v1/transcriptions", 502, None),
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
    fn a_failed_delete_is_tried_again() {
        let (base, seen) = flaky_soniox(vec![("DELETE /v1/files/file-1", 503, None)]);
        patient(base).transcribe_track(audio_file().path(), false).unwrap();
        assert_eq!(count(&seen, "DELETE /v1/files/file-1"), 2);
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
