//! Turning rough notes plus a transcript into finished notes, through the OpenCode running on
//! this computer or any provider that speaks the OpenAI chat completions protocol (a model
//! server here, such as Ollama or LM Studio, included).
//!
//! Only text is sent: the notes, the transcript and the speaker names.

mod acp;
pub mod ask;
mod claude;
pub mod local;
pub mod opencode;
pub mod plans;
pub mod templates;

use std::fmt::Write as _;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Value, json};
use ureq::Agent;

use crate::jobs::Cancel;
use crate::store::Meeting;
use crate::stt::Transcript;
use templates::Template;

/// OpenCode Zen, pay as you go.
pub const ZEN_BASE_URL: &str = "https://opencode.ai/inference/openai/v1";
/// OpenCode Go, the subscription. Its docs describe it as meant for coding agents.
pub const GO_BASE_URL: &str = "https://opencode.ai/inference/go/openai/v1";
/// Served over chat completions by both Zen and Go.
pub const DEFAULT_MODEL: &str = "glm-5.3";
/// Kept free of the transcript in a model's context: the instructions and the answer.
pub const RESERVED_TOKENS: u64 = 3000;
/// The context assumed for a model that said the transcript was too long without saying
/// how long it may be.
const FALLBACK_CONTEXT: u64 = 16_000;
/// The least room for transcript in a part worth sending. Below it, the notes and instructions
/// leave too little of the model's context for the parts to make progress.
const LEAST_ROOM: u64 = 400;
/// How many times smaller parts are tried after a model says a part was too long: token
/// counts here are estimates, and a model's tokenizer can count more.
const SHRINK_TRIES: u32 = 3;
/// The longest line an answer's stream may send, and the longest answer: far past any notes,
/// so only a server gone wrong reaches them.
const MAX_STREAM_LINE: usize = 1 << 20;
const MAX_ANSWER: usize = 4 << 20;

const SYSTEM_PROMPT: &str = "\
You turn a person's rough meeting notes and the meeting transcript into the notes they wish they had written.

Rules:
- The person's own notes are the backbone. Keep every point they wrote, in their order and their wording where it is clear, and build on it. What they chose to write down is what mattered to them.
- Fill in from the transcript: the detail behind each point, decisions, numbers, names, dates, and anything important they missed.
- A time in square brackets at the start of one of the person's lines, like `[13:32] `, is when they wrote that line, on the transcript's clock. Look at the transcript around that time for what the line is about, and write that. Never copy a bare time marker into the notes as a point.
- Use only what the notes and the transcript say. If something is unclear or cut off, leave it out instead of guessing.
- Attribute by name only when the transcript names the speaker. \"Speaker 2\" is not a name; write around it. \"Me\" is the person whose notes these are.
- Write plain Markdown: a few `##` sections with short bullet points under each. No title heading, no preamble, no closing remarks.
- Put the words that come from the person's own notes in **bold**, tidied up but still theirs, and leave everything you added from the transcript plain. Bold nothing else. If they took no notes, use no bold at all.
- End each bullet with the transcript times it comes from, in square brackets, exactly as the transcript writes them: `[12:04]`, or `[12:04, 31:40]` for more than one. Use only times that appear in the transcript, at most three, after any bold. A point the transcript never mentions gets no time.
- If anything was agreed or assigned, end with a `## Action items` section, one bullet each, owner first when there is one.
- Match the language of the notes and transcript. Be brief: a reader should finish in under two minutes.";

/// For naming a meeting nobody named, from its finished notes.
const TITLE_PROMPT: &str = "\
You name meetings. From a meeting's notes, give it a title of two to six words that says what it was about, as a person would write it in a calendar: \"Q3 pricing review\", \"Onboarding sync with Priya\", \"Hiring plan for design\".

Rules:
- Reply with the title alone: no quotes, no full stop, no date, no \"Meeting about\".
- Use a name only when the notes give it.
- Match the language of the notes.";

/// The longest title kept from a model.
const MAX_TITLE: usize = 80;

/// For one part of a transcript too long to send whole.
const PART_PROMPT: &str = "\
You take notes on one part of a long meeting transcript. The notes from every part are put together afterwards into the finished meeting notes, so keep everything that matters.

Rules:
- Write plain bullet points in the order things were said, each starting with the time it was said, as in `- [12:04] …`.
- Keep decisions, numbers, names, dates, commitments, open questions, and anything agreed or assigned, with who it was assigned to.
- The person's own notes are given only to show what mattered to them: keep the detail behind them. Don't copy them in.
- Use only what the transcript says. Attribute by name only when the transcript names the speaker.
- No headings, no bold, no preamble.";

/// For notes on parts that are still too long together.
const CONDENSE_PROMPT: &str = "\
You merge notes taken on consecutive parts of one meeting into a single, shorter set of notes.

Rules:
- Keep plain bullet points in time order, each starting with its time, as in `- [12:04] …`. A bullet made from several keeps their times: `- [12:04, 15:30] …`.
- Keep every decision, number, name, date, commitment and open question; drop repetition and small talk.
- No headings, no bold, no preamble.";

/// What can write notes on this computer right now.
#[derive(Debug, Clone)]
pub struct Found {
    /// The running OpenCode's version and models, or why there is none.
    pub opencode: Result<(String, opencode::Catalog), String>,
    /// The model servers running here.
    pub servers: Vec<local::Server>,
    /// The apps of plans you may pay for, installed here.
    pub plans: Vec<plans::Found>,
}

impl Found {
    pub fn server(&self, preset: local::Preset) -> Option<&local::Server> {
        self.servers.iter().find(|s| s.preset == preset)
    }

    pub fn plan(&self, plan: plans::Plan) -> Option<&plans::Found> {
        self.plans.iter().find(|p| p.plan == plan)
    }
}

/// Looks for OpenCode, LM Studio, Ollama and the apps of plans you may pay for, all at once.
/// Takes a few seconds at most.
pub fn discover() -> Found {
    let opencode = std::thread::spawn(|| {
        let service = opencode::find().map_err(|missing| missing.message().to_owned())?;
        let catalog = service.catalog().map_err(|e| format!("{e:#}"))?;
        Ok((service.version, catalog))
    });
    let servers: Vec<_> =
        local::Preset::LOCAL.into_iter().map(|preset| std::thread::spawn(move || local::probe(preset))).collect();
    let plans = std::thread::spawn(plans::discover);
    Found {
        plans: plans.join().unwrap_or_default(),
        opencode: opencode.join().unwrap_or_else(|_| Err("looking for OpenCode failed".into())),
        servers: servers.into_iter().filter_map(|probe| probe.join().ok().flatten()).collect(),
    }
}

/// The notes model couldn't be reached, or stayed busy, for every try. Unlike a refused key
/// or a missing model, this may well pass by itself.
#[derive(Debug)]
pub struct Unavailable(String);

impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unavailable {}

/// What a request asks the model for, as its errors name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Output {
    Notes,
    Answer,
}

impl Output {
    fn noun(self) -> &'static str {
        match self {
            Output::Notes => "the notes",
            Output::Answer => "the answer",
        }
    }

    /// "were finished", "was finished".
    fn finished(self) -> &'static str {
        match self {
            Output::Notes => "were finished",
            Output::Answer => "was finished",
        }
    }

    /// What became of it, after an answer that stopped short.
    fn lost(self) -> &'static str {
        match self {
            Output::Notes => ", so they weren't saved",
            Output::Answer => "",
        }
    }

    /// What was sent, when it was too long.
    fn sent(self) -> &'static str {
        match self {
            Output::Notes => "the transcript",
            Output::Answer => "the excerpts",
        }
    }
}

/// What went wrong with one request, and whether it is worth another.
#[derive(Debug)]
pub(crate) enum Failure {
    /// Rate limited, a server error, or the network: try again, after `wait` when the
    /// provider said how long.
    Retry {
        why: String,
        wait: Option<Duration>,
    },
    /// The prompt is longer than the model reads.
    TooLong(String),
    Fatal(anyhow::Error),
}

/// Whether a provider's error says the prompt didn't fit.
pub(crate) fn context_overflow(message: &str) -> bool {
    let m = message.to_lowercase();
    (m.contains("context")
        && ["length", "window", "exceed", "too long", "maximum", "overflow"].iter().any(|w| m.contains(w)))
        || m.contains("too many tokens")
        || m.contains("prompt is too long")
}

enum Backend {
    /// An OpenAI-compatible endpoint.
    Chat { agent: Agent, base_url: String, api_key: String, model: String },
    /// The OpenCode running on this computer. `model` is `(provider, id)`, or `None` for its
    /// own default.
    OpenCode { service: opencode::Service, model: Option<(String, String)> },
    /// A plan you pay for, through its own app. `model` is `None` for the app's default.
    Plan { plan: plans::Plan, program: PathBuf, model: Option<String> },
}

/// How often to try, and how long to wait between tries.
#[derive(Debug, Clone, Copy)]
struct Retry {
    attempts: u32,
    /// The first wait; each next one is three times as long.
    backoff: Duration,
    /// Asked to wait longer than this, it gives up and says so.
    longest: Duration,
}

/// How long a streamed answer may go quiet: before its first word, while a slow model reads the
/// prompt, and after.
#[derive(Debug, Clone, Copy)]
struct Idle {
    first: Duration,
    between: Duration,
}

/// Which part of writing the notes is under way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writing {
    /// The notes, from the whole transcript at once.
    Whole,
    /// Notes on part `part` of a transcript too long to send whole, out of `parts`.
    Part { part: usize, parts: usize },
    /// The parts' notes being put together into the finished notes.
    Joining,
}

pub struct Writer {
    backend: Backend,
    /// The model as notes record it.
    label: String,
    /// Tokens the model reads at most, when known.
    context: Option<u64>,
    /// The template meetings use unless they choose their own.
    template: String,
    templates_dir: Option<PathBuf>,
    retry: Retry,
    idle: Idle,
    cancel: Cancel,
}

impl Writer {
    /// Any OpenAI-compatible endpoint. An empty key sends none, as a server on this computer
    /// expects.
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>, model: impl Into<String>) -> Self {
        let agent = Agent::config_builder()
            .http_status_as_error(false)
            // OpenCode asks clients to identify themselves instead of sending an SDK default.
            .user_agent(concat!("runola/", env!("CARGO_PKG_VERSION")))
            .timeout_connect(Some(Duration::from_secs(15)))
            // Answers stream in; `Idle` decides when one has stalled. This only bounds the worst case.
            .timeout_global(Some(Duration::from_secs(60 * 60)))
            .build()
            .into();
        let model = model.into();
        Self::with(
            Backend::Chat {
                agent,
                base_url: base_url.into().trim_end_matches('/').to_owned(),
                api_key: api_key.into(),
                model: model.clone(),
            },
            model,
        )
    }

    /// The OpenCode running on this computer, with `model`, or its own default when `None`.
    /// `default` is that default as its catalog names it, for the record and its context.
    pub fn opencode(
        service: opencode::Service,
        model: Option<&opencode::Model>,
        default: Option<&opencode::Model>,
    ) -> Self {
        let named = model.or(default);
        let label = named.map_or_else(|| "OpenCode's default model".to_owned(), opencode::Model::key);
        let context = named.and_then(|m| m.context);
        let model = model.map(|m| (m.provider.clone(), m.id.clone()));
        Self::with(Backend::OpenCode { service, model }, label).context(context)
    }

    /// A plan you pay for, through its app found on this computer, with `model` or the app's
    /// own default when `None`.
    pub fn plan(found: &plans::Found, model: Option<&str>) -> Self {
        let model = model.map(str::trim).filter(|m| !m.is_empty()).map(str::to_owned);
        let named = model.as_deref().and_then(|id| found.model(id));
        let label = match (&model, named) {
            (_, Some(named)) => format!("{} · {}", found.plan.name(), named.name),
            (Some(id), None) => format!("{} · {id}", found.plan.name()),
            (None, None) => format!("{}’s default model", found.plan.app()),
        };
        let context = named.and_then(|m| m.context);
        Self::with(Backend::Plan { plan: found.plan, program: found.program.clone(), model }, label).context(context)
    }

    fn with(backend: Backend, label: String) -> Self {
        Self {
            backend,
            label,
            context: None,
            template: templates::GENERAL.to_owned(),
            templates_dir: templates::dir(),
            retry: Retry { attempts: 4, backoff: Duration::from_secs(2), longest: Duration::from_secs(120) },
            idle: Idle { first: Duration::from_secs(10 * 60), between: Duration::from_secs(2 * 60) },
            cancel: Cancel::never(),
        }
    }

    /// Stops between requests, and while waiting for an answer, once `cancel` is set.
    pub fn cancel(mut self, cancel: Cancel) -> Self {
        self.cancel = cancel;
        self
    }

    /// Whether the model runs on this computer, taking its memory and cores: a server here
    /// such as Ollama or LM Studio. OpenCode is counted as elsewhere: it passes the work on to
    /// whichever provider its model is from.
    pub fn runs_here(&self) -> bool {
        matches!(&self.backend, Backend::Chat { base_url, .. } if local::is_loopback(base_url))
    }

    /// Tokens the model reads at most. A transcript longer than that is written up in parts.
    pub fn context(mut self, tokens: Option<u64>) -> Self {
        self.context = tokens;
        self
    }

    /// The template for meetings that don't choose one.
    pub fn template(mut self, id: &str) -> Self {
        self.template = id.to_owned();
        self
    }

    pub fn templates_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.templates_dir = dir;
        self
    }

    pub fn model(&self) -> &str {
        &self.label
    }

    /// The template a meeting's notes are written for: its own choice, else the default, else
    /// General when that one has gone.
    pub fn template_for(&self, meeting: &Meeting) -> Template {
        let dir = self.templates_dir.as_deref();
        let wanted = meeting.meta.template.as_deref().unwrap_or(&self.template);
        templates::find(wanted, dir).unwrap_or_else(|| {
            log::warn!("No notes template \"{wanted}\"; writing general notes");
            templates::find(templates::GENERAL, None).expect("General is built in")
        })
    }

    /// Writes finished notes for a meeting. Works without a transcript's worth
    /// of notes, and without notes, but not without a transcript.
    pub fn enhance(&self, meeting: &Meeting) -> Result<String> {
        self.enhance_reporting(meeting, &mut |_| {})
    }

    /// [`Self::enhance`], saying through `report` which part of the work it is on.
    pub fn enhance_reporting(&self, meeting: &Meeting, report: &mut dyn FnMut(Writing)) -> Result<String> {
        let transcript = meeting.transcript()?.context("this meeting has no transcript yet")?;
        if transcript.segments.is_empty() {
            bail!("the transcript is empty, so there is nothing to write notes from");
        }
        let system = templates::system_prompt(SYSTEM_PROMPT, &self.template_for(meeting));
        let header = header(meeting, &meeting.notes()?);
        let lines = render_transcript(meeting, &transcript);
        let whole = || format!("{header}\n<transcript>\n{lines}</transcript>\n");
        let checkpoint = meeting.dir().join(crate::store::NOTES_PARTS);
        let kept = Checkpoints::open(
            checkpoint,
            meeting.read_inside_bytes(crate::store::NOTES_PARTS, "part notes").ok().flatten(),
        );
        let text = match self.context {
            Some(context) if tokens(&system) + tokens(&whole()) > budget(context) => {
                self.shrinking(context, &system, &header, &lines, &kept, report)?
            }
            known => {
                report(Writing::Whole);
                match self.complete(&system, &whole()) {
                    Err(Failure::TooLong(why)) => {
                        // The estimate said it fits, or there was none: the model's own count wins.
                        let context = known.map_or(FALLBACK_CONTEXT, |c| c * 2 / 3);
                        log::warn!("{why}; writing the notes in parts, for about {context} tokens");
                        self.shrinking(context, &system, &header, &lines, &kept, report)?
                    }
                    other => other.map_err(|f| self.failed(f))?,
                }
            }
        };
        Ok(format!("{text}\n"))
    }

    /// A short title for a meeting, from its finished notes.
    pub fn title(&self, notes: &str) -> Result<String> {
        let answer = self.complete(TITLE_PROMPT, &format!("<notes>\n{}\n</notes>\n", notes.trim()));
        let title = clean_title(&answer.map_err(|f| self.failed(f))?);
        if title.is_empty() {
            bail!("{} gave no title", self.label);
        }
        Ok(title)
    }

    /// [`Self::in_parts`], with smaller parts each time the model says one was still too long.
    fn shrinking(
        &self,
        context: u64,
        system: &str,
        header: &str,
        lines: &str,
        kept: &Checkpoints,
        report: &mut dyn FnMut(Writing),
    ) -> Result<String> {
        let mut context = context;
        let mut tries = 0;
        loop {
            match self.in_parts(context, system, header, lines, kept, report) {
                Err(Failure::TooLong(why)) if tries < SHRINK_TRIES => {
                    tries += 1;
                    context = context * 2 / 3;
                    log::warn!("{why}; trying smaller parts, for about {context} tokens");
                }
                other => return other.map_err(|f| self.failed(f)),
            }
        }
    }

    /// Notes from a transcript too long to send whole: notes on each part, merged until they
    /// fit, then the finished notes from those, by the same rules. Each answer is kept in the
    /// meeting's folder as it arrives, so a failure part-way doesn't cost the parts already done.
    ///
    /// Token counts are estimates (see [`tokens`]); a model that counts more says so, and
    /// [`Self::shrinking`] tries again smaller.
    fn in_parts(
        &self,
        context: u64,
        system: &str,
        header: &str,
        lines: &str,
        kept: &Checkpoints,
        report: &mut dyn FnMut(Writing),
    ) -> Result<String, Failure> {
        let budget = budget(context);
        let part = |i: usize, count: usize, chunk: &str| {
            format!("{header}\nPart {i} of {count} of the transcript:\n<transcript_part>\n{chunk}</transcript_part>\n")
        };
        // Everything sent with each part but the part itself, the longest numbers included.
        let around = tokens(PART_PROMPT) + tokens(&part(usize::MAX, usize::MAX, ""));
        if around + LEAST_ROOM > budget {
            return Err(Failure::Fatal(anyhow!(
                "{} reads about {context} tokens, and your own notes with the instructions take about {around} of them, which leaves too little for the transcript, even in parts. Shorten your notes, or choose a model that reads more.",
                self.label
            )));
        }
        let chunks = split(lines, budget - around);
        let count = chunks.len();
        let mut parts = Vec::with_capacity(count);
        for (i, chunk) in chunks.iter().enumerate() {
            report(Writing::Part { part: i + 1, parts: count });
            parts.push(self.complete_kept(kept, PART_PROMPT, &part(i + 1, count, chunk))?);
        }
        report(Writing::Joining);
        let whole = |parts: &[String]| {
            format!(
                "{header}\n<transcript_notes>\nThe transcript was too long to send whole, so these are notes taken from it part by part, in order, with the time each thing was said. Treat them as the transcript.\n\n{}\n</transcript_notes>\n",
                parts.join("\n\n")
            )
        };
        let condense = |group: &str| format!("<part_notes>\n{group}</part_notes>\n");
        let room = budget.saturating_sub(tokens(CONDENSE_PROMPT) + tokens(&condense("")));
        while tokens(system) + tokens(&whole(&parts)) > budget {
            let groups = split(&parts.join("\n\n"), room.max(1));
            if room < LEAST_ROOM || groups.len() >= parts.len() {
                return Err(Failure::Fatal(anyhow!(
                    "the transcript is too long for {}, even in parts; choose a model that reads more",
                    self.label
                )));
            }
            parts = groups
                .iter()
                .map(|group| self.complete_kept(kept, CONDENSE_PROMPT, &condense(group)))
                .collect::<Result<_, Failure>>()?;
        }
        self.complete(system, &whole(&parts))
    }

    /// [`Self::complete`], keeping the answer in `kept`, and taking it from there if this
    /// exact request was answered before.
    fn complete_kept(&self, kept: &Checkpoints, system: &str, user: &str) -> Result<String, Failure> {
        let key = crate::fsx::digest(
            "runola notes part v2",
            &[self.identity().as_bytes(), system.as_bytes(), user.as_bytes()],
        );
        if let Some(answer) = kept.get(&key) {
            return Ok(answer);
        }
        let answer = self.complete(system, user)?;
        kept.put(&key, &answer);
        Ok(answer)
    }

    /// Who answers, for telling apart answers kept for a retry: the endpoint and the model
    /// there, or OpenCode and the model it was asked for. Never the key. OpenCode is found
    /// afresh on each start, at another port, so its address isn't part of it.
    fn identity(&self) -> String {
        match &self.backend {
            Backend::Chat { base_url, model, .. } => format!("chat {base_url} {model}"),
            Backend::OpenCode { model: Some((provider, id)), .. } => format!("opencode {provider}/{id}"),
            Backend::OpenCode { model: None, .. } => format!("opencode default {}", self.label),
            Backend::Plan { plan, model, .. } => {
                format!("plan {} {}", plan.id(), model.as_deref().unwrap_or("default"))
            }
        }
    }

    fn failed(&self, failure: Failure) -> anyhow::Error {
        match failure {
            Failure::Retry { why, .. } => {
                anyhow::Error::new(Unavailable(format!("{why} (tried {} times)", self.retry.attempts)))
            }
            Failure::TooLong(why) => anyhow!("{why}"),
            Failure::Fatal(e) => e,
        }
    }

    /// One answer, tried again on rate limits, server errors and dropped connections.
    fn complete(&self, system: &str, user: &str) -> Result<String, Failure> {
        self.complete_streaming(system, user, Output::Notes, &mut |_| {})
    }

    /// [`Self::complete`], telling `on_text` the answer so far each time more of it arrives,
    /// where the provider streams. A try that starts over starts the text over too.
    fn complete_streaming(
        &self,
        system: &str,
        user: &str,
        output: Output,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<String, Failure> {
        let mut attempt = 1;
        loop {
            self.cancel.check().map_err(Failure::Fatal)?;
            let result = match &self.backend {
                Backend::Chat { agent, base_url, api_key, model } => {
                    self.chat(agent, base_url, api_key, model, system, user, output, on_text)
                }
                // The generate route takes one prompt and no system role, so the instructions lead.
                Backend::OpenCode { service, model } => service.generate(
                    &format!("{system}\n\n---\n\n{user}"),
                    model.as_ref().map(|(provider, id)| (provider.as_str(), id.as_str())),
                    &self.cancel,
                ),
                Backend::Plan { plan, program, model } => {
                    plans::generate(*plan, program, model.as_deref(), system, user, &self.cancel)
                }
            };
            self.cancel.check().map_err(Failure::Fatal)?;
            match result {
                Ok(text) => {
                    let text = strip_fence(text.trim());
                    if text.is_empty() {
                        let what = if output == Output::Notes { "no notes" } else { "no answer" };
                        return Err(Failure::Fatal(anyhow!("{} returned {what}", self.label)));
                    }
                    on_text(text);
                    return Ok(text.to_owned());
                }
                Err(Failure::Retry { why, wait }) if attempt < self.retry.attempts => {
                    let wait = wait.unwrap_or(self.retry.backoff * 3u32.pow(attempt - 1));
                    if wait > self.retry.longest {
                        return Err(Failure::Fatal(anyhow!(
                            "{why}; it asked to wait {} seconds, so try again later",
                            wait.as_secs()
                        )));
                    }
                    log::warn!("{why}; trying again in {:.0}s", wait.as_secs_f32());
                    self.cancel.sleep(wait).map_err(Failure::Fatal)?;
                    attempt += 1;
                }
                Err(failure) => return Err(failure),
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn chat(
        &self,
        agent: &Agent,
        base_url: &str,
        api_key: &str,
        model: &str,
        system: &str,
        user: &str,
        output: Output,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<String, Failure> {
        let abort = agent.clone();
        let _interrupt = self.cancel.on_cancel(move || abort.shutdown()).map_err(Failure::Fatal)?;
        let request = json!({
            "model": model,
            "stream": true,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user},
            ],
        });
        // A read that waits longer than an answer may go quiet ends, so a stalled connection
        // can't hold a thread for ever.
        let mut post = agent
            .post(format!("{base_url}/chat/completions"))
            .config()
            .timeout_per_read(Some(self.idle.first.max(self.idle.between)))
            .build();
        if !api_key.is_empty() {
            post = post.header("Authorization", format!("Bearer {api_key}"));
        }
        let mut response = match post.send_json(&request) {
            Ok(response) => response,
            Err(e) => {
                return Err(Failure::Retry { why: format!("asking {model} for {}: {e}", output.noun()), wait: None });
            }
        };
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            let wait = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok())
                .map(Duration::from_secs);
            let detail: String = response.body_mut().read_to_string().unwrap_or_default().chars().take(400).collect();
            return Err(match status {
                401 | 403 if api_key.is_empty() => Failure::Fatal(anyhow!(
                    "the notes model needs an API key: {base_url} answered HTTP {status} without one {detail}"
                )),
                401 | 403 => {
                    Failure::Fatal(anyhow!("the notes provider rejected the API key (HTTP {status}) {detail}"))
                }
                404 => Failure::Fatal(anyhow!("the notes provider has no model \"{model}\" at {base_url} {detail}")),
                429 => Failure::Retry { why: format!("the notes provider is rate limiting (HTTP 429) {detail}"), wait },
                500.. => Failure::Retry { why: format!("the notes provider answered HTTP {status} {detail}"), wait },
                _ if context_overflow(&detail) => {
                    Failure::TooLong(format!("{} is longer than {model} reads: {detail}", output.sent()))
                }
                _ => Failure::Fatal(anyhow!("the notes provider answered HTTP {status} {detail}")),
            });
        }
        let streamed = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("text/event-stream"));
        let (text, finish) = if streamed {
            self.read_stream(response.into_body().into_reader(), model, output, on_text)?
        } else {
            // A server that ignores `stream` answers all at once.
            let completion: Completion = response
                .body_mut()
                .with_config()
                .limit(16 << 20)
                .read_json()
                .map_err(|e| Failure::Retry { why: format!("reading {model}'s answer: {e}"), wait: None })?;
            let choice = completion.choices.into_iter().next();
            let finish = choice.as_ref().and_then(|c| c.finish_reason.clone());
            (choice.and_then(|c| c.message.content).unwrap_or_default(), finish)
        };
        if finish.as_deref() == Some("length") {
            return Err(Failure::Fatal(anyhow!(
                "{model} ran out of room before {} {}{}. Choose a model that reads more, or give it a longer context.",
                output.noun(),
                output.finished(),
                output.lost()
            )));
        }
        Ok(text)
    }

    /// Reads a server-sent event stream of chat completion chunks to the end, giving up when it
    /// goes quiet for too long, when a line or the answer grows past any real one, or when
    /// cancelled. Returns the text and why it finished.
    fn read_stream(
        &self,
        body: impl std::io::Read + Send + 'static,
        model: &str,
        output: Output,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<(String, Option<String>), Failure> {
        // A few lines in hand at most: a reader that gets ahead waits for this side.
        let (tx, rx) = mpsc::sync_channel(16);
        // Cancelling closes the connection underneath this reader, even if it is waiting for data.
        std::thread::spawn(move || {
            let mut body = BufReader::new(body);
            loop {
                let line = read_line(&mut body, MAX_STREAM_LINE);
                let stop = !matches!(line, Ok(Some(_)));
                if tx.send(line).is_err() || stop {
                    return;
                }
            }
        });
        let (mut text, mut finish, mut heard) = (String::new(), None, false);
        loop {
            let wait = if heard { self.idle.between } else { self.idle.first };
            let line = match self.receive(&rx, wait)? {
                Some(Ok(Some(line))) => line,
                Some(Ok(None)) if finish.is_some() => break,
                Some(Ok(None)) => {
                    return Err(Failure::Retry {
                        why: format!("{model} closed the connection before {} {}", output.noun(), output.finished()),
                        wait: None,
                    });
                }
                Some(Err(e)) if e.kind() == std::io::ErrorKind::InvalidData => {
                    return Err(Failure::Fatal(anyhow!("{model}'s answer went wrong: {e}")));
                }
                Some(Err(e)) => {
                    return Err(Failure::Retry { why: format!("the connection to {model} broke: {e}"), wait: None });
                }
                None => {
                    return Err(Failure::Fatal(anyhow!(
                        "{model} stopped answering for {} seconds{}",
                        wait.as_secs(),
                        if output == Output::Notes { ", so the notes weren't saved" } else { "" }
                    )));
                }
            };
            let Some(data) = line.strip_prefix("data:").map(str::trim) else { continue };
            heard = true;
            if data == "[DONE]" {
                break;
            }
            let Ok(chunk) = serde_json::from_str::<Value>(data) else { continue };
            if let Some(error) = chunk.get("error") {
                let message = error["message"].as_str().map_or_else(|| error.to_string(), str::to_owned);
                return Err(if context_overflow(&message) {
                    Failure::TooLong(format!("{} is longer than {model} reads: {message}", output.sent()))
                } else {
                    Failure::Fatal(anyhow!("{model} failed: {message}"))
                });
            }
            let choice = &chunk["choices"][0];
            if let Some(piece) = choice["delta"]["content"].as_str().filter(|piece| !piece.is_empty()) {
                text.push_str(piece);
                on_text(&text);
                if text.len() > MAX_ANSWER {
                    return Err(Failure::Fatal(anyhow!(
                        "{model}'s answer ran past {} MB, so it was stopped",
                        MAX_ANSWER >> 20
                    )));
                }
            }
            if let Some(reason) = choice["finish_reason"].as_str() {
                finish = Some(reason.to_owned());
            }
        }
        Ok((text, finish))
    }

    /// The next line from the reader, `None` once `wait` passes without one. Looks at `cancel`
    /// meanwhile.
    fn receive<T>(&self, rx: &mpsc::Receiver<T>, wait: Duration) -> Result<Option<T>, Failure> {
        let until = std::time::Instant::now() + wait;
        loop {
            self.cancel.check().map_err(Failure::Fatal)?;
            let left = until.saturating_duration_since(std::time::Instant::now());
            match rx.recv_timeout(left.min(Duration::from_millis(200))) {
                Ok(line) => return Ok(Some(line)),
                Err(mpsc::RecvTimeoutError::Timeout) if left > Duration::from_millis(200) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => return Ok(None),
                // The reader only ends after sending why.
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(None),
            }
        }
    }
}

/// One line, without its line end, of at most `limit` bytes; `None` at the end. A longer line
/// is an `InvalidData` error, read no further than the limit.
fn read_line(input: &mut impl BufRead, limit: usize) -> std::io::Result<Option<String>> {
    let mut line = Vec::new();
    loop {
        let available = match input.fill_buf() {
            Ok(available) => available,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if available.is_empty() {
            if line.is_empty() {
                return Ok(None);
            }
            break;
        }
        let (take, done) = match memchr::memchr(b'\n', available) {
            Some(at) => (at + 1, true),
            None => (available.len(), false),
        };
        if line.len() + take > limit + 1 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("a line ran past {} KB", limit >> 10),
            ));
        }
        line.extend_from_slice(&available[..take]);
        input.consume(take);
        if done {
            break;
        }
    }
    while matches!(line.last(), Some(b'\n' | b'\r')) {
        line.pop();
    }
    String::from_utf8(line).map(Some).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// Answers kept from a long transcript's parts, in the meeting's folder, keyed by exactly what
/// was asked, so a retry pays only for what is left. Unreadable means none kept: they are only
/// a saving.
struct Checkpoints {
    path: PathBuf,
    answers: std::sync::Mutex<std::collections::BTreeMap<String, String>>,
}

impl Checkpoints {
    fn open(path: PathBuf, kept: Option<Vec<u8>>) -> Checkpoints {
        let answers = kept.and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        Checkpoints { path, answers: std::sync::Mutex::new(answers) }
    }

    fn get(&self, key: &str) -> Option<String> {
        self.answers.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(key).cloned()
    }

    fn put(&self, key: &str, answer: &str) {
        let mut answers = self.answers.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        answers.insert(key.to_owned(), answer.to_owned());
        let saved = serde_json::to_vec(&*answers)
            .map_err(anyhow::Error::from)
            .and_then(|bytes| crate::fsx::write_atomic(&self.path, &bytes, false));
        if let Err(e) = saved {
            log::warn!("couldn't keep a part's notes for a retry: {e:#}");
        }
    }
}

#[cfg(test)]
mod checkpoint_tests {
    use super::*;
    use crate::store::Library;
    use crate::stt::{Segment, Transcript};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn a_linked_part_notes_checkpoint_is_absent_to_an_assistant() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut meeting = library.create("Long", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
        meeting.set_notes("- mine").unwrap();
        let said = "We talked through the rollout plan for the new pricing page and who owns each step of it.";
        let segments: Vec<Segment> = (0..120)
            .map(|i| Segment {
                speaker: "s1".into(),
                start_ms: i * 10_000,
                end_ms: i * 10_000 + 1000,
                text: format!("{said} ({i})"),
            })
            .collect();
        meeting.set_transcript(&Transcript { engine: "test".into(), segments }).unwrap();

        let part_requests = Arc::new(AtomicUsize::new(0));
        let seen = part_requests.clone();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", server.server_addr());
        std::thread::spawn(move || {
            for mut request in server.incoming_requests() {
                let mut body = String::new();
                let _ = request.as_reader().read_to_string(&mut body);
                let value: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
                let user = value["messages"][1]["content"].as_str().unwrap_or_default();
                let content = if user.contains("<transcript_notes>") {
                    "## Done"
                } else {
                    if user.contains("Part 1 of") {
                        seen.fetch_add(1, Ordering::SeqCst);
                    }
                    "- part"
                };
                let reply = serde_json::json!({
                    "choices": [{"message": {"role": "assistant", "content": content}, "finish_reason": "stop"}]
                });
                let _ = request.respond(tiny_http::Response::from_string(reply.to_string()));
            }
        });
        let writer = Writer::new(&base, "k", "m").context(Some(2400));
        assert_eq!(
            writer.enhance(&meeting).unwrap(),
            "## Done
"
        );
        assert_eq!(part_requests.load(Ordering::SeqCst), 1, "the first run asked for part 1");

        let checkpoint = meeting.dir().join(crate::store::NOTES_PARTS);
        assert!(checkpoint.is_file(), "the parts' answers were kept");
        let outside = tmp.path().join("outside-parts.json");
        std::fs::rename(&checkpoint, &outside).unwrap();
        std::os::unix::fs::symlink(&outside, &checkpoint).unwrap();

        let assistant = Library::open(tmp.path()).unwrap().load_exact_for_assistants(&meeting.id()).unwrap().unwrap();
        part_requests.store(0, Ordering::SeqCst);
        assert_eq!(
            writer.enhance(&assistant).unwrap(),
            "## Done
"
        );
        assert_eq!(
            part_requests.load(Ordering::SeqCst),
            1,
            "an assistant doesn't take answers from a linked checkpoint; it asks for the part again"
        );
    }
}

#[derive(Deserialize)]
struct Completion {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: Message,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct Message {
    content: Option<String>,
}

/// Roughly how many tokens a text takes. Errs high, so a part never overflows.
fn tokens(text: &str) -> u64 {
    tokens_for_len(text.len())
}

fn tokens_for_len(bytes: usize) -> u64 {
    bytes as u64 / 3 + 1
}

/// The tokens left for the prompt once the answer has room.
fn budget(context: u64) -> u64 {
    context.saturating_sub((context / 4).min(8192))
}

/// Splits text at line ends into pieces of at most `room` tokens. A line longer than that is
/// cut at a character boundary.
fn split(text: &str, room: u64) -> Vec<String> {
    let max = (room * 3) as usize;
    let mut pieces = vec![String::new()];
    for line in text.split_inclusive('\n') {
        let mut line = line;
        while !line.is_empty() {
            let last = pieces.last_mut().expect("never empty");
            if last.len() + line.len() <= max {
                last.push_str(line);
                break;
            }
            if last.is_empty() {
                let mut cut = max.min(line.len());
                while !line.is_char_boundary(cut) {
                    cut -= 1;
                }
                last.push_str(&line[..cut]);
                line = &line[cut..];
            }
            pieces.push(String::new());
        }
    }
    pieces.retain(|p| !p.is_empty());
    pieces
}

/// Some models wrap the whole answer in a Markdown code fence.
/// The title in a model's answer: its first line, without the quotes, heading marks or full
/// stop models like to add, and not too long for a folder name.
fn clean_title(answer: &str) -> String {
    let line = answer.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    let line = line.strip_prefix("Title:").unwrap_or(line);
    let trimmed = line.trim_matches(|c: char| c.is_whitespace() || "#*_\"'`“”‘’.".contains(c));
    let mut title: String = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.len() > MAX_TITLE {
        let mut end = MAX_TITLE;
        while !title.is_char_boundary(end) {
            end -= 1;
        }
        // Cut at a word, not inside one.
        let cut = title[..end].rfind(' ').unwrap_or(end);
        title.truncate(cut);
    }
    title
}

fn strip_fence(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("```") else { return text };
    let Some(body) = rest.strip_suffix("```") else { return text };
    match body.split_once('\n') {
        Some((language, inner)) if !language.contains(' ') => inner.trim(),
        _ => text,
    }
}

/// The meeting, its date and the person's own notes.
fn header(meeting: &Meeting, notes: &str) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Meeting: {}", meeting.meta.title);
    let _ = writeln!(out, "Date: {}", meeting.meta.started_at.strftime("%A, %B %-d, %Y"));
    let notes = notes.trim();
    let _ = writeln!(out, "\n<my_notes>\n{}\n</my_notes>", if notes.is_empty() { "(none taken)" } else { notes });
    out
}

/// The transcript as text: `[12:04] Priya: We ship on Friday.`
pub fn render_transcript(meeting: &Meeting, transcript: &Transcript) -> String {
    let mut out = String::new();
    for segment in &transcript.segments {
        let at = crate::api::clock(segment.start_ms);
        let _ = writeln!(out, "[{at}] {}: {}", meeting.speaker_name(&segment.speaker), segment.text);
    }
    out
}

#[cfg(test)]
mod tests;
