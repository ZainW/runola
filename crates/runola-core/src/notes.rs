//! Turning rough notes plus a transcript into finished notes, through any
//! provider that speaks the OpenAI chat completions protocol.
//!
//! Only text is sent: the notes, the transcript and the speaker names.

use std::fmt::Write as _;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::json;
use ureq::Agent;

use crate::store::Meeting;
use crate::stt::Transcript;

/// OpenCode Zen, pay as you go.
pub const ZEN_BASE_URL: &str = "https://opencode.ai/inference/openai/v1";
/// OpenCode Go, the subscription. Its docs describe it as meant for coding agents.
pub const GO_BASE_URL: &str = "https://opencode.ai/inference/go/openai/v1";
/// Served over chat completions by both Zen and Go.
pub const DEFAULT_MODEL: &str = "glm-5.3";

const SYSTEM_PROMPT: &str = "\
You turn a person's rough meeting notes and the meeting transcript into the notes they wish they had written.

Rules:
- The person's own notes are the backbone. Keep every point they wrote, in their order and their wording where it is clear, and build on it. What they chose to write down is what mattered to them.
- Fill in from the transcript: the detail behind each point, decisions, numbers, names, dates, and anything important they missed.
- Use only what the notes and the transcript say. If something is unclear or cut off, leave it out instead of guessing.
- Attribute by name only when the transcript names the speaker. \"Speaker 2\" is not a name; write around it.
- Write plain Markdown: a few `##` sections with short bullet points under each. No title heading, no preamble, no closing remarks.
- Put the words that come from the person's own notes in **bold**, tidied up but still theirs, and leave everything you added from the transcript plain. Bold nothing else. If they took no notes, use no bold at all.
- If anything was agreed or assigned, end with a `## Action items` section, one bullet each, owner first when there is one.
- Match the language of the notes and transcript. Be brief: a reader should finish in under two minutes.";

pub struct Writer {
    agent: Agent,
    base_url: String,
    api_key: String,
    model: String,
}

impl Writer {
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>, model: impl Into<String>) -> Self {
        let agent = Agent::config_builder()
            .http_status_as_error(false)
            // OpenCode asks clients to identify themselves instead of sending an SDK default.
            .user_agent(concat!("runola/", env!("CARGO_PKG_VERSION")))
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_global(Some(Duration::from_secs(5 * 60)))
            .build()
            .into();
        Self {
            agent,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            api_key: api_key.into(),
            model: model.into(),
        }
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// Writes finished notes for a meeting. Works without a transcript's worth
    /// of notes, and without notes, but not without a transcript.
    pub fn enhance(&self, meeting: &Meeting) -> Result<String> {
        let transcript = meeting.transcript()?.context("this meeting has no transcript yet")?;
        if transcript.segments.is_empty() {
            bail!("the transcript is empty, so there is nothing to write notes from");
        }
        let prompt = prompt(meeting, &meeting.notes()?, &transcript);
        let request = json!({
            "model": self.model,
            "stream": false,
            "messages": [
                {"role": "system", "content": SYSTEM_PROMPT},
                {"role": "user", "content": prompt},
            ],
        });
        let mut response = self
            .agent
            .post(format!("{}/chat/completions", self.base_url))
            .header("Authorization", format!("Bearer {}", self.api_key))
            .send_json(&request)
            .with_context(|| format!("asking {} for notes", self.model))?;
        let status = response.status();
        if !status.is_success() {
            let detail: String = response.body_mut().read_to_string().unwrap_or_default().chars().take(400).collect();
            match status.as_u16() {
                401 | 403 => bail!("the notes provider rejected the API key (HTTP {status}) {detail}"),
                404 => bail!("the notes provider has no model \"{}\" at {} {detail}", self.model, self.base_url),
                _ => bail!("the notes provider answered HTTP {status} {detail}"),
            }
        }
        let completion: Completion = response.body_mut().read_json().context("reading the notes provider's answer")?;
        let text = completion.choices.into_iter().next().and_then(|c| c.message.content).unwrap_or_default();
        let text = strip_fence(text.trim());
        if text.is_empty() {
            bail!("{} returned no notes", self.model);
        }
        Ok(format!("{text}\n"))
    }
}

#[derive(Deserialize)]
struct Completion {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: Message,
}

#[derive(Deserialize)]
struct Message {
    content: Option<String>,
}

/// Some models wrap the whole answer in a Markdown code fence.
fn strip_fence(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("```") else { return text };
    let Some(body) = rest.strip_suffix("```") else { return text };
    match body.split_once('\n') {
        Some((language, inner)) if !language.contains(' ') => inner.trim(),
        _ => text,
    }
}

fn prompt(meeting: &Meeting, notes: &str, transcript: &Transcript) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Meeting: {}", meeting.meta.title);
    let _ = writeln!(out, "Date: {}", meeting.meta.started_at.strftime("%A, %B %-d, %Y"));
    let notes = notes.trim();
    let _ = writeln!(out, "\n<my_notes>\n{}\n</my_notes>", if notes.is_empty() { "(none taken)" } else { notes });
    let _ = writeln!(out, "\n<transcript>\n{}</transcript>", render_transcript(meeting, transcript));
    out
}

/// The transcript as text: `[12:04] Priya: We ship on Friday.`
pub fn render_transcript(meeting: &Meeting, transcript: &Transcript) -> String {
    let mut out = String::new();
    for segment in &transcript.segments {
        let seconds = segment.start_ms / 1000;
        let _ = writeln!(
            out,
            "[{:02}:{:02}] {}: {}",
            seconds / 60,
            seconds % 60,
            meeting.speaker_name(&segment.speaker),
            segment.text
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Library;
    use crate::stt::Segment;
    use std::sync::mpsc;

    fn meeting_with(notes: &str, segments: Vec<Segment>) -> (tempfile::TempDir, Meeting) {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut meeting = library.create("Launch review", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
        meeting.set_notes(notes).unwrap();
        meeting.set_transcript(&Transcript { engine: "test".into(), segments }).unwrap();
        (tmp, meeting)
    }

    fn segment(speaker: &str, start_ms: u64, text: &str) -> Segment {
        Segment { speaker: speaker.into(), start_ms, end_ms: start_ms + 1000, text: text.into() }
    }

    /// Answers one chat completion request and hands back what it was sent.
    fn provider(
        status: u16,
        reply: serde_json::Value,
    ) -> (String, mpsc::Receiver<(String, String, serde_json::Value)>) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1/", server.server_addr());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut request = server.recv().unwrap();
            let mut body = String::new();
            request.as_reader().read_to_string(&mut body).unwrap();
            let auth =
                request.headers().iter().find(|h| h.field.equiv("Authorization")).map(|h| h.value.to_string()).unwrap();
            tx.send((request.url().to_owned(), auth, serde_json::from_str(&body).unwrap())).unwrap();
            request.respond(tiny_http::Response::from_string(reply.to_string()).with_status_code(status)).unwrap();
        });
        (base, rx)
    }

    #[test]
    fn sends_notes_and_named_transcript_and_returns_the_markdown() {
        let (_tmp, mut meeting) = meeting_with(
            "- pricing??\n- launch date",
            vec![segment("you", 0, "Where did we land on pricing?"), segment("s1", 754_000, "Twelve dollars a seat.")],
        );
        meeting.rename_speaker("s1", "Priya").unwrap();
        let reply = json!({"choices": [{"message": {"role": "assistant", "content": "```markdown\n## Pricing\n- $12 a seat\n```"}}]});
        let (base, sent) = provider(200, reply);

        let notes = Writer::new(base, "key-123", "glm-5.3").enhance(&meeting).unwrap();
        assert_eq!(notes, "## Pricing\n- $12 a seat\n");

        let (url, auth, request) = sent.recv().unwrap();
        assert_eq!(url, "/v1/chat/completions");
        assert_eq!(auth, "Bearer key-123");
        assert_eq!(request["model"], "glm-5.3");
        let user = request["messages"][1]["content"].as_str().unwrap();
        assert!(user.contains("Meeting: Launch review"));
        assert!(user.contains("<my_notes>\n- pricing??\n- launch date\n</my_notes>"));
        assert!(user.contains("[00:00] You: Where did we land on pricing?"));
        assert!(user.contains("[12:34] Priya: Twelve dollars a seat."));
    }

    #[test]
    fn a_rejected_key_says_so() {
        let (_tmp, meeting) = meeting_with("", vec![segment("s1", 0, "Hello.")]);
        let (base, _sent) = provider(401, json!({"error": {"message": "invalid api key"}}));
        let error = Writer::new(base, "bad", "glm-5.3").enhance(&meeting).unwrap_err().to_string();
        assert!(error.contains("rejected the API key"), "{error}");
    }

    #[test]
    fn no_transcript_means_no_request() {
        let tmp = tempfile::tempdir().unwrap();
        let meeting =
            Library::open(tmp.path()).unwrap().create("Empty", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
        let error = Writer::new("http://127.0.0.1:9", "k", "m").enhance(&meeting).unwrap_err().to_string();
        assert!(error.contains("no transcript"), "{error}");
    }

    #[test]
    fn only_a_whole_answer_fence_is_stripped() {
        assert_eq!(strip_fence("```\n## A\n```"), "## A");
        assert_eq!(strip_fence("## A\n```sh\nls\n```"), "## A\n```sh\nls\n```");
        assert_eq!(strip_fence("plain"), "plain");
    }
}
