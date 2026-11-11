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

/// Soniox caps a file at 300 minutes; a transcription never takes this long.
const GIVE_UP_AFTER: Duration = Duration::from_secs(60 * 60);
/// How many checks in a row may go unanswered before the transcription is given up on. Each
/// waits twice as long as the last, which is about two minutes in all.
const CHECKS_TO_REPEAT: u32 = 5;

enum Check {
    Answered(Status),
    Unreachable(anyhow::Error),
}
/// A transcript runs to megabytes of tokens for a long meeting.
const MAX_TRANSCRIPT_BYTES: u64 = 256 * 1024 * 1024;

pub struct Soniox {
    agent: Agent,
    base_url: String,
    api_key: String,
    model: String,
    language_hints: Vec<String>,
    poll_every: Duration,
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

        let response = self
            .agent
            .post(self.url("files"))
            .header("Authorization", self.auth())
            .content_type(format!("multipart/form-data; boundary={boundary}"))
            .send(&body[..])
            .context("uploading audio to Soniox")?;
        let file: Created = read_json(response, "uploading audio to Soniox")?;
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
        let response = self
            .agent
            .post(self.url("transcriptions"))
            .header("Authorization", self.auth())
            .send_json(&request)
            .context("starting Soniox transcription")?;
        let created: Created = read_json(response, "starting Soniox transcription")?;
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
                Check::Unreachable(why) if failed < CHECKS_TO_REPEAT => {
                    failed += 1;
                    log::warn!("{why:#}; checking again");
                    sleep(self.poll_every * (1 << failed));
                    continue;
                }
                Check::Unreachable(why) => return Err(why),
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
            Err(e) => return Ok(Check::Unreachable(anyhow::Error::new(e).context(doing))),
        };
        let status = response.status();
        if status.is_server_error() || status.as_u16() == 429 {
            return Ok(Check::Unreachable(anyhow::anyhow!("{doing}: HTTP {status}")));
        }
        Ok(Check::Answered(read_json(response, doing)?))
    }

    fn fetch(&self, id: &str) -> Result<Vec<Token>> {
        let response = self
            .agent
            .get(self.url(&format!("transcriptions/{id}/transcript")))
            .header("Authorization", self.auth())
            .call()
            .context("fetching Soniox transcript")?;
        let transcript: TranscriptBody = read_json(response, "fetching Soniox transcript")?;
        Ok(transcript.tokens)
    }

    /// Removes something uploaded to Soniox. Left alone it would sit there for
    /// thirty days, so a failure is worth a warning but not a lost transcript.
    fn delete(&self, path: &str) {
        let outcome = self.agent.delete(self.url(path)).header("Authorization", self.auth()).call();
        match outcome {
            Ok(response) if response.status().is_success() => {}
            Ok(response) => log::warn!("could not delete {path} from Soniox: HTTP {}", response.status()),
            Err(e) => log::warn!("could not delete {path} from Soniox: {e}"),
        }
    }
}

impl Engine for Soniox {
    fn name(&self) -> String {
        format!("soniox:{}", self.model)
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
        let engine = Soniox::new("secret").base_url(base).language_hints(vec!["en".into()]).poll_every(Duration::ZERO);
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
        let engine = Soniox::new("secret").base_url(base).poll_every(Duration::ZERO);
        let got = engine.transcribe_track(audio_file().path(), false).unwrap();
        assert_eq!(got[0].text, "Hi there.");
    }

    #[test]
    fn soniox_staying_unreachable_is_an_error_in_the_end() {
        let (base, seen) = fake_soniox(vec!["busy"; 6]);
        let engine = Soniox::new("secret").base_url(base).poll_every(Duration::ZERO);
        let error = engine.transcribe_track(audio_file().path(), false).unwrap_err();
        assert!(format!("{error:#}").contains("503"), "{error:#}");
        assert!(seen.lock().unwrap().iter().any(|l| l.starts_with("DELETE /v1/files/file-1")), "still cleaned up");
    }

    #[test]
    fn a_failed_transcription_reports_why_and_still_cleans_up() {
        let (base, seen) = fake_soniox(vec!["processing", "error"]);
        let engine = Soniox::new("secret").base_url(base).poll_every(Duration::ZERO);
        let audio = audio_file();

        let error = engine.transcribe_track(audio.path(), false).unwrap_err();
        assert!(error.to_string().contains("Audio is corrupt."), "{error}");
        let seen = seen.lock().unwrap();
        assert!(seen.iter().any(|l| l.starts_with("DELETE /v1/transcriptions/tr-1")));
        assert!(seen.iter().any(|l| l.starts_with("DELETE /v1/files/file-1")));
    }
}
