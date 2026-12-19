//! Getting set up: `runola setup` walks through it, `runola doctor` checks it, and `runola keys`
//! takes the API keys without them showing anywhere.

use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand, ValueEnum};
use runola_core::config::{Config, LocalModel, NotesProvider, SttEngine, language_choices};
use runola_core::keys::{self, Secret, Source};
use runola_core::notes::local::{self, Preset};
use runola_core::notes::plans::{self, Plan};
use runola_core::notes::{self, Found, templates};
use runola_core::retention::KeepAudio;

use crate::term::{self, tilde};
use crate::{clients, system};

#[derive(Args)]
pub struct SetupArgs {
    /// Don't ask anything: keep what is set and apply the flags. For scripts.
    #[arg(long, short)]
    yes: bool,
    /// How to transcribe: `local` (on this machine) or `soniox`.
    #[arg(long, value_enum)]
    engine: Option<Engine>,
    /// The model for transcribing on this machine: `parakeet` (the default), `cohere-nano` or
    /// `cohere` (Cohere Transcribe 2 and its Nano).
    #[arg(long, value_enum)]
    local_model: Option<LocalModelArg>,
    /// What meetings are spoken in, as an ISO code or `auto`, for Cohere Transcribe (which finds
    /// it by itself, though being told helps with short or mixed recordings).
    #[arg(long)]
    language: Option<String>,
    /// Where meetings go.
    #[arg(long)]
    library: Option<PathBuf>,
    /// Who writes the notes: a plan you pay for (`chatgpt`, `claude`, `cursor` or `copilot`, through
    /// its own app), `opencode` (the one running here), `lm-studio`, `ollama`, `zen` or `go`.
    #[arg(long, value_enum)]
    notes: Option<NotesVia>,
    /// The notes model. For OpenCode, `provider/model`; empty for its default. For a plan, one its
    /// app offers; left out, the one recommended for notes.
    #[arg(long)]
    notes_model: Option<String>,
    /// The kind of meeting notes are written for: general, one-on-one, standup, interview,
    /// customer-call, lecture, or one of yours in ~/.config/runola/templates.
    #[arg(long)]
    template: Option<String>,
    /// How long a written-up meeting keeps its audio: `forever`, `90d`, `30d` or `7d`. After
    /// that the running Runola deletes it, keeping the transcript and notes.
    #[arg(long, value_parser = keep_audio)]
    keep_audio: Option<KeepAudio>,
    /// Whether to offer to record when a meeting app starts using the microphone.
    #[arg(long, value_enum)]
    offer_to_record: Option<OnOff>,
}

fn keep_audio(text: &str) -> Result<KeepAudio, String> {
    KeepAudio::parse(text).ok_or_else(|| format!("\"{text}\" isn't one of forever, 90d, 30d or 7d"))
}

/// Saves how long recordings are kept and whether calls are offered, when asked to, and says
/// how many recordings a shorter time will remove.
fn save_recording_choices(keep_audio: Option<KeepAudio>, offer_to_record: Option<OnOff>) -> Result<()> {
    if keep_audio.is_none() && offer_to_record.is_none() {
        return Ok(());
    }
    let config = Config::update(|config| {
        if let Some(keep) = keep_audio {
            config.capture.keep_audio = keep;
        }
        if let Some(offer) = offer_to_record {
            config.capture.offer_to_record = offer == OnOff::On;
        }
        Ok(())
    })?;
    if let Some(keep) = keep_audio.filter(|k| k.days().is_some())
        && let Some(going) = due_now(&config, keep)
    {
        println!("{}", going_line(keep, &going));
    }
    Ok(())
}

/// The meetings whose audio `keep` would take now, if that can be told: the settings are saved
/// already, so this never fails setup. A folder that isn't there yet holds nothing to count,
/// and isn't made just to count it.
fn due_now(config: &Config, keep: KeepAudio) -> Option<Vec<runola_core::retention::Due>> {
    let dir = config.library_dir().ok().filter(|dir| dir.is_dir())?;
    let library = runola_core::store::Library::open(dir).ok()?;
    Some(runola_core::retention::due(&library.meetings().ok()?, keep, &jiff::ZonedDateTime::now()))
        .filter(|d| !d.is_empty())
}

/// What setup says about the audio a shorter time will delete. A running Runola looks every few
/// hours, so it may not be at once.
fn going_line(keep: KeepAudio, going: &[runola_core::retention::Due]) -> String {
    let bytes = going.iter().map(|d| d.bytes).sum();
    let meetings = if going.len() == 1 { "1 meeting".to_string() } else { format!("{} meetings", going.len()) };
    format!(
        "The audio of {meetings} older than {} ({}) will be deleted within a few hours, or when Runola next starts. Transcripts and notes stay.",
        keep.name(),
        runola_core::retention::size(bytes)
    )
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum NotesVia {
    Chatgpt,
    Claude,
    Cursor,
    Copilot,
    Opencode,
    LmStudio,
    Ollama,
    Zen,
    Go,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Engine {
    Local,
    Soniox,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum LocalModelArg {
    Parakeet,
    CohereNano,
    Cohere,
}

impl NotesVia {
    fn plan(self) -> Option<Plan> {
        match self {
            NotesVia::Chatgpt => Some(Plan::ChatGpt),
            NotesVia::Claude => Some(Plan::Claude),
            NotesVia::Cursor => Some(Plan::Cursor),
            NotesVia::Copilot => Some(Plan::Copilot),
            _ => None,
        }
    }
}

impl From<LocalModelArg> for LocalModel {
    fn from(arg: LocalModelArg) -> Self {
        match arg {
            LocalModelArg::Parakeet => LocalModel::Parakeet,
            LocalModelArg::CohereNano => LocalModel::CohereNano,
            LocalModelArg::Cohere => LocalModel::Cohere,
        }
    }
}

/// A language Cohere Transcribe takes, by code or name, or `auto`.
fn cohere_language(wanted: &str) -> Result<&'static str> {
    language_choices()
        .find(|(code, name)| code.eq_ignore_ascii_case(wanted) || name.eq_ignore_ascii_case(wanted))
        .map(|(code, _)| code)
        .with_context(|| {
            let all: Vec<&str> = language_choices().map(|(code, _)| code).collect();
            format!("Cohere Transcribe doesn't take \"{wanted}\"; it takes {}", all.join(", "))
        })
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OnOff {
    On,
    Off,
}

#[derive(Subcommand)]
pub enum KeysCommand {
    /// Type or pipe in a key: `runola keys set soniox`, or `pass soniox | runola keys set soniox`.
    Set {
        #[arg(value_enum)]
        which: Key,
    },
    /// Forget a key saved in the settings.
    Clear {
        #[arg(value_enum)]
        which: Key,
    },
    /// Which keys are set, and where from. Never the keys themselves.
    Status,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Key {
    /// Soniox, for transcription.
    Soniox,
    /// The notes model.
    Notes,
}

#[derive(Subcommand)]
pub enum CliCommand {
    /// Link `runola` into ~/.local/bin.
    Install,
    /// Take the link away.
    Uninstall,
}

// MARK: Keys

fn secret(which: Key) -> Secret {
    match which {
        Key::Soniox => Secret::Soniox,
        Key::Notes => Secret::Notes,
    }
}

fn env_key(which: Key) -> Option<&'static str> {
    secret(which).from_env()
}

fn key_name(which: Key) -> &'static str {
    match which {
        Key::Soniox => "Soniox API key",
        Key::Notes => "notes API key",
    }
}

/// Where a saved key is, in words.
fn saved_where(which: Key) -> Result<String> {
    let path = Config::path()?;
    Ok(match keys::stored(secret(which), &path, keys::system()) {
        Source::Keyring => "in the system keyring".to_string(),
        Source::File => format!("in {} (this computer has no keyring; only you can read the file)", tilde(&path)),
        Source::Env(_) | Source::None => "nowhere".to_string(),
    })
}

pub fn keys(command: KeysCommand) -> Result<()> {
    match command {
        KeysCommand::Set { which } => {
            let key = term::secret(&format!("Paste the {} (it won't show)", key_name(which)))?;
            if key.is_empty() {
                bail!("no key given; nothing was changed");
            }
            save_key(which, &key)?;
            println!("Saved the {} {}.", key_name(which), saved_where(which)?);
            if let Some(name) = env_key(which) {
                println!("{name} is set in the environment, and wins over the saved key.");
            }
            report(&check_key(which, &Config::load()?));
            Ok(())
        }
        KeysCommand::Clear { which } => {
            Config::clear_key(secret(which))?;
            if keys::system().is_off() {
                println!("Removed the {} from the settings file. The system keyring is disabled.", key_name(which));
            } else {
                println!("Forgot the saved {}.", key_name(which));
            }
            Ok(())
        }
        KeysCommand::Status => {
            let path = Config::path()?;
            for which in [Key::Soniox, Key::Notes] {
                let source = match keys::source(secret(which), &path, keys::system()) {
                    Source::Env(name) => format!("from {name}"),
                    Source::Keyring => "saved in the system keyring".to_string(),
                    Source::File => "saved in the settings file (this computer has no keyring)".to_string(),
                    Source::None => "not set".to_string(),
                };
                println!("{:<16} {source}", key_name(which));
            }
            Ok(())
        }
    }
}

fn save_key(which: Key, key: &str) -> Result<()> {
    Config::update(|config| {
        match which {
            Key::Soniox => config.stt.soniox.api_key = key.trim().to_string(),
            Key::Notes => config.notes.api_key = key.trim().to_string(),
        }
        Ok(())
    })
    .map(drop)
}

// MARK: Checks

/// How a check went.
enum Check {
    Good(String),
    /// Works, with a caveat.
    Note(String),
    /// Won't work, and what fixes it.
    Bad(String, String),
}

/// One check as `runola doctor --json` gives it.
#[derive(serde::Serialize)]
struct DoctorCheck {
    check: &'static str,
    ok: bool,
    detail: String,
    fix: Option<String>,
}

/// A doctor run's checks, printed as they come or kept for `--json`. Buffering the human lines
/// too keeps the output the same whatever makes the checks.
struct DoctorReport {
    json: bool,
    rows: Vec<DoctorCheck>,
    lines: Vec<String>,
}

impl DoctorReport {
    fn new(json: bool) -> Self {
        Self { json, rows: Vec::new(), lines: Vec::new() }
    }

    fn section(&mut self, title: &str) {
        if !self.json {
            self.lines.push(title.to_string());
        }
    }

    fn check(&mut self, name: &'static str, check: &Check) {
        if self.json {
            let (ok, detail, fix) = match check {
                Check::Good(what) => (true, what.clone(), None),
                Check::Note(what) => (true, what.clone(), None),
                Check::Bad(what, fix) => (false, what.clone(), Some(fix.clone())),
            };
            self.rows.push(DoctorCheck { check: name, ok, detail, fix });
        } else {
            self.lines.push(check_line(check));
        }
    }

    fn finish(&self) -> Result<()> {
        if self.json {
            println!("{}", serde_json::to_string_pretty(&self.rows)?);
        } else {
            for line in &self.lines {
                println!("{line}");
            }
        }
        Ok(())
    }
}

fn check_line(check: &Check) -> String {
    match check {
        Check::Good(what) => format!("  ok    {what}"),
        Check::Note(what) => format!("  note  {what}"),
        Check::Bad(what, fix) => format!("  fix   {what}\n        {fix}"),
    }
}

fn report(check: &Check) {
    println!("{}", check_line(check));
}

fn get(url: &str, key: &str) -> Result<(u16, String)> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .user_agent(concat!("runola/", env!("CARGO_PKG_VERSION")))
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let mut request = agent.get(url);
    if !key.is_empty() {
        request = request.header("Authorization", format!("Bearer {key}"));
    }
    let mut response = request.call().with_context(|| format!("reaching {url}"))?;
    let status = response.status().as_u16();
    Ok((status, response.body_mut().read_to_string().unwrap_or_default()))
}

/// Asks the service whether the key works, with a call that costs nothing.
fn check_key(which: Key, config: &Config) -> Check {
    match which {
        Key::Soniox => {
            let soniox = &config.stt.soniox;
            if soniox.api_key.is_empty() {
                return Check::Bad("Soniox has no API key".into(), "runola keys set soniox".into());
            }
            match get(&format!("{}/models", soniox.base_url.trim_end_matches('/')), &soniox.api_key) {
                Ok((200, _)) => Check::Good("Soniox accepts the key".into()),
                Ok((401 | 403, _)) => Check::Bad(
                    "Soniox rejected the key".into(),
                    "runola keys set soniox, with a key from console.soniox.com".into(),
                ),
                Ok((code, _)) => Check::Note(format!("Soniox answered HTTP {code}, so the key couldn't be checked")),
                Err(e) => Check::Note(format!("couldn't reach Soniox to check the key: {e:#}")),
            }
        }
        Key::Notes => check_endpoint(config),
    }
}

/// An endpoint's address as people say it: `localhost:1234`, `opencode.ai`.
fn host(base_url: &str) -> String {
    let rest = base_url.split_once("://").map_or(base_url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.rsplit_once('@').map_or(host, |(_, host)| host).to_string()
}

/// What an endpoint is called: a preset's name, else its host.
fn endpoint_name(base_url: &str) -> String {
    match Preset::of(base_url) {
        Preset::Custom => host(base_url),
        preset => preset.name().to_string(),
    }
}

/// Asks an OpenAI-compatible endpoint whether it offers the model, with a call that costs nothing.
fn check_endpoint(config: &Config) -> Check {
    let notes = &config.notes;
    let name = endpoint_name(&notes.base_url);
    let here = local::is_loopback(&notes.base_url);
    if notes.api_key.is_empty() && !here {
        return Check::Bad(format!("{name} needs an API key for notes"), "runola keys set notes".into());
    }
    match get(&format!("{}/models", notes.base_url.trim_end_matches('/')), &notes.api_key) {
        Ok((200, body)) => {
            let listed = serde_json::from_str::<serde_json::Value>(&body).ok().and_then(|v| {
                v["data"].as_array().map(|models| models.iter().any(|m| m["id"].as_str() == Some(notes.model.as_str())))
            });
            match listed {
                Some(true) if here => {
                    Check::Good(format!("Notes: {name} at {}, model {}", host(&notes.base_url), notes.model))
                }
                Some(true) => Check::Good(format!(
                    "Notes: {name}, model {}; the key is checked on the first write-up",
                    notes.model
                )),
                Some(false) => Check::Bad(
                    format!("{} isn't offered at {}", notes.model, notes.base_url),
                    "choose another model with `runola setup`, or `model = …` under [notes] in the settings file"
                        .into(),
                ),
                None => Check::Note(format!("{} answers; the key is checked on the first write-up", notes.base_url)),
            }
        }
        Ok((401 | 403, _)) if notes.api_key.is_empty() => {
            Check::Bad(format!("{name} wants an API key"), "runola keys set notes".into())
        }
        Ok((401 | 403, _)) => Check::Bad(format!("{name} rejected the notes key"), "runola keys set notes".into()),
        Ok((code, _)) => Check::Note(format!("{name} answered HTTP {code}; the key is checked on the first write-up")),
        Err(e) => Check::Bad(
            format!("couldn't reach {name}: {e:#}"),
            "is it running? Or choose another with `runola setup`".into(),
        ),
    }
}

/// How notes will be written, and what stops them.
fn check_notes(config: &Config, found: &Found) -> Vec<Check> {
    let mut checks = Vec::new();
    let chosen = config.notes.provider.is_some();
    match config.notes_provider() {
        NotesProvider::Plan => checks.push(check_plan(config, found)),
        NotesProvider::Opencode => match &found.opencode {
            Err(why) => checks.push(Check::Bad(
                capitalised(why),
                "open OpenCode, or choose another way to write notes with `runola setup`".into(),
            )),
            Ok((version, catalog)) => {
                let model = config.notes.opencode_model.trim();
                checks.push(if model.is_empty() {
                    let default = catalog.default.as_ref().map(|m| format!(" ({})", m.key())).unwrap_or_default();
                    Check::Good(format!(
                        "Notes: OpenCode on this computer (version {version}), its default model{default}"
                    ))
                } else if catalog.find(model).is_some() {
                    Check::Good(format!("Notes: OpenCode on this computer (version {version}), model {model}"))
                } else {
                    Check::Bad(format!("OpenCode has no model {model}"), "choose one with `runola setup`".into())
                });
                if !chosen {
                    checks.push(Check::Note(
                        "OpenCode writes the notes because it is running and nothing else is set up".into(),
                    ));
                }
            }
        },
        NotesProvider::Endpoint => {
            let preset = Preset::of(&config.notes.base_url);
            let model = &config.notes.model;
            match (preset.is_local(), found.server(preset)) {
                (true, None) => {
                    let start = match preset {
                        Preset::LmStudio => "start its server (`lms server start`, or Developer → Start server)",
                        _ => "start it (`ollama serve`)",
                    };
                    checks.push(Check::Bad(
                        format!("{} isn't running at {}", preset.name(), host(preset.base_url())),
                        format!("{start}, or choose another way with `runola setup`"),
                    ));
                }
                (true, Some(server)) => match server.model(model) {
                    None => checks.push(Check::Bad(
                        format!("{} has no model {model}", preset.name()),
                        match server.models.first() {
                            Some(first) => {
                                format!("choose one of its models with `runola setup`, such as {}", first.id)
                            }
                            None => format!("download a model in {}, then `runola setup`", preset.name()),
                        },
                    )),
                    Some(found) => {
                        checks.push(Check::Good(format!(
                            "Notes: {} at {}, model {model}",
                            preset.name(),
                            host(&server.base_url)
                        )));
                        if let Some(minutes) = found.context.and_then(local::too_small) {
                            checks.push(Check::Note(format!(
                                "{model} reads about {minutes} minutes of talk at once; longer meetings are written in parts, which loses detail. Give it a longer context in {}.",
                                preset.name()
                            )));
                        }
                    }
                },
                (false, _) => {
                    checks.push(check_endpoint(config));
                    if config.notes_unconfigured() {
                        let ready: Vec<&str> =
                            found.plans.iter().filter(|p| p.usable()).map(|p| p.plan.name()).collect();
                        checks.push(Check::Note(if ready.is_empty() {
                            "or write notes on this computer: open OpenCode, LM Studio or Ollama, then `runola setup`"
                                .into()
                        } else {
                            format!("or use your {} plan: `runola setup`", ready.join(" or "))
                        }));
                    }
                }
            }
        }
    }
    let template = &config.notes.template;
    checks.push(match templates::find(template, templates::dir().as_deref()) {
        Some(t) if t.id == templates::GENERAL => {
            Check::Good("notes are written for any kind of meeting (General)".into())
        }
        Some(t) => Check::Good(format!("notes are written for: {}", t.name)),
        None => Check::Bad(
            format!("there is no notes template \"{template}\", so notes are written as General"),
            "choose one with `runola setup --template …`".into(),
        ),
    });
    checks
}

/// How a plan's app will write the notes, and what stops it.
fn check_plan(config: &Config, found: &Found) -> Check {
    let Some(plan) = Plan::from_id(&config.notes.plan) else {
        return Check::Bad(
            format!("\"{}\" isn't a plan Runola knows", config.notes.plan),
            "choose one with `runola setup`".into(),
        );
    };
    let Some(app) = found.plan(plan) else {
        return Check::Bad(
            format!("{} isn't installed, and it's how Runola uses your {} plan", plan.app(), plan.name()),
            format!("install it (`{}`), then `{}`", plan.install(), plan.sign_in()),
        );
    };
    if app.signed_in == Some(false) {
        return Check::Bad(format!("{} isn't signed in", plan.app()), format!("run `{}`", plan.sign_in()));
    }
    let model = config.notes.plan_model.trim();
    let shown = match app.model(model) {
        Some(m) => m.name.clone(),
        None if model.is_empty() => "its default model".into(),
        None => model.to_string(),
    };
    Check::Good(format!("Notes: your {} plan, through {} ({}), {shown}", plan.name(), plan.app(), tilde(&app.program)))
}

pub fn doctor(json: bool) -> Result<()> {
    let mut out = DoctorReport::new(json);
    out.section("Settings");
    let config = match Config::load() {
        Ok(config) => {
            out.check("settings", &Check::Good(format!("{} reads", tilde(&Config::path()?))));
            config
        }
        Err(e) => {
            out.check("settings", &Check::Bad(format!("{e:#}"), format!("fix or remove {}", tilde(&Config::path()?))));
            return out.finish();
        }
    };
    if let Err(why) = keys::available(keys::system()) {
        out.check(
            "keyring",
            &Check::Note(format!(
                "no system keyring ({}), so API keys are kept in the settings file, which only you can read",
                why.0
            )),
        );
    }
    let library = config.library_dir()?;
    let writable = runola_core::store::Library::open(&library)
        .and_then(|_| tempfile::NamedTempFile::new_in(&library).map_err(Into::into))
        .is_ok();
    out.check(
        "library",
        &match writable {
            true => Check::Good(format!("meetings go in {}", tilde(&library))),
            false => Check::Bad(
                format!("can't write to {}", tilde(&library)),
                "choose another folder with `runola setup`".into(),
            ),
        },
    );

    out.section("Recording");
    match runola_core::capture::microphones() {
        Ok(found) => {
            let chosen = config.capture.microphone.as_deref();
            match chosen {
                None if found.is_empty() => out.check(
                    "microphone",
                    &Check::Bad(
                        "no microphone is connected".into(),
                        "plug one in; `runola microphones` lists them".into(),
                    ),
                ),
                None => out.check("microphone", &Check::Good("the system's default microphone".into())),
                Some(id) => match found.iter().find(|m| m.id == id) {
                    Some(m) => out.check("microphone", &Check::Good(format!("microphone: {}", m.name))),
                    None => out.check(
                        "microphone",
                        &Check::Note("the chosen microphone isn't connected, so the default is used".into()),
                    ),
                },
            }
        }
        Err(e) => out.check(
            "microphone",
            &Check::Bad(format!("can't list microphones: {e:#}"), "is the audio server (PipeWire) running?".into()),
        ),
    }
    out.check(
        "system_audio",
        &Check::Note("system audio is checked by `runola setup`, which records a moment of it".into()),
    );

    out.section("Transcription");
    match config.stt_engine() {
        SttEngine::Local => {
            let model = config.stt.local.model;
            let present = local_models_present(model);
            let with = match config.stt.local.language_hint() {
                Some(language) => format!("{} ({})", model.name(), runola_core::config::language_name(language)),
                None => model.name().to_owned(),
            };
            out.check(
                "transcription",
                &match present {
                    Some(true) => Check::Good(format!("on this machine with {with}; the models are downloaded")),
                    Some(false) => Check::Note(format!(
                        "on this machine with {with}; the first meeting downloads about {} of models",
                        model.download_size()
                    )),
                    None => Check::Bad(
                        "this build has no on-device engine".into(),
                        "choose Soniox: `runola setup --engine soniox`".into(),
                    ),
                },
            );
        }
        SttEngine::Soniox => out.check("transcription", &check_key(Key::Soniox, &config)),
    }

    out.section("Notes");
    for check in check_notes(&config, &notes::discover()) {
        out.check("notes", &check);
    }

    out.section("Runola");
    match crate::service::status() {
        Some(status) => out.check("service", &Check::Good(format!("running (version {})", status.version))),
        None => out.check(
            "service",
            &Check::Note("not running; it starts when you open it, record, or an assistant needs it".into()),
        ),
    }
    out.check(
        "autostart",
        &match system::autostart_enabled() {
            true => Check::Good("starts at login".into()),
            false => Check::Note("doesn't start at login: `runola autostart on`".into()),
        },
    );
    let on_path = std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join("runola").is_file()));
    out.check(
        "path",
        &match on_path {
            true => Check::Good("`runola` is on the PATH".into()),
            false => Check::Note("`runola` isn't on your PATH: `runola cli install`".into()),
        },
    );

    out.section("Assistants");
    let connected: Vec<&str> = clients::connected().into_iter().map(|c| c.name()).collect();
    out.check(
        "assistants",
        &match (config.assistants.enabled, connected.is_empty()) {
            (false, _) => {
                Check::Note("off: `runola assistants connect` to let Claude Code and others read your meetings".into())
            }
            (true, true) => Check::Note("on, but none is connected: `runola assistants connect`".into()),
            (true, false) => Check::Good(format!(
                "{} may {}",
                connected.join(", "),
                config.assistants.access.iter().map(|a| a.name()).collect::<Vec<_>>().join(", ")
            )),
        },
    );
    out.finish()
}

/// Whether the on-device engine's models are on disk, or `None` without that engine.
fn local_models_present(model: runola_core::config::LocalModel) -> Option<bool> {
    #[cfg(feature = "local")]
    {
        use runola_core::stt::local::models;
        Some(models::dir().is_ok_and(|dir| models::present(&dir, models::recogniser(model))))
    }
    #[cfg(not(feature = "local"))]
    {
        let _ = model;
        None
    }
}

// MARK: Setup

pub fn setup(args: SetupArgs) -> Result<()> {
    let interactive = term::interactive() && !args.yes;
    let recording = (args.keep_audio, args.offer_to_record);
    // What is shown and asked comes from the settings as read now. Each answer is saved on its
    // own, into the settings as they are on disk then, so a change made elsewhere meanwhile (in
    // the window, or by an assistant) isn't overwritten with what was read here.
    let mut config = Config::load_file().context("reading the settings")?;
    if !interactive {
        let engine = args.engine.map(|engine| match engine {
            Engine::Local => SttEngine::Local,
            Engine::Soniox => SttEngine::Soniox,
        });
        let mut notes = None;
        if let Some(via) = args.notes {
            let model = args.notes_model.clone();
            let mut chosen = NotesChoice::of(&config);
            match via {
                via if via.plan().is_some() => {
                    let plan = via.plan().expect("matched");
                    chosen.provider = Some(NotesProvider::Plan);
                    chosen.plan = plan.id().to_string();
                    chosen.plan_model = match model {
                        Some(model) => model,
                        None => plans::find(plan)
                            .and_then(|found| found.recommended().map(|m| m.id.clone()))
                            .unwrap_or_default(),
                    };
                }
                NotesVia::Opencode => {
                    chosen.provider = Some(NotesProvider::Opencode);
                    chosen.opencode_model = model.unwrap_or_default();
                }
                via => {
                    let preset = match via {
                        NotesVia::LmStudio => Preset::LmStudio,
                        NotesVia::Ollama => Preset::Ollama,
                        NotesVia::Zen => Preset::Zen,
                        _ => Preset::Go,
                    };
                    chosen.provider = Some(NotesProvider::Endpoint);
                    chosen.base_url = preset.base_url().to_string();
                    if let Some(model) = model {
                        chosen.model = model;
                    } else if let Some(first) = local::probe(preset).and_then(|s| s.models.into_iter().next()) {
                        chosen.model = first.id;
                    }
                }
            }
            notes = Some(chosen);
        } else if let Some(model) = args.notes_model {
            let mut chosen = NotesChoice::of(&config);
            match config.notes_provider() {
                NotesProvider::Opencode => chosen.opencode_model = model,
                NotesProvider::Endpoint => chosen.model = model,
                NotesProvider::Plan => chosen.plan_model = model,
            }
            notes = Some(chosen);
        }
        let language = args.language.as_deref().map(cohere_language).transpose()?;
        let template = match args.template {
            Some(template) => Some(
                templates::find(&template, templates::dir().as_deref())
                    .with_context(|| format!("there is no notes template \"{template}\""))?
                    .id,
            ),
            None => None,
        };
        Config::update(|config| {
            if let Some(library) = &args.library {
                config.library = Some(library.clone());
            }
            if let Some(engine) = engine {
                config.stt.engine = engine;
            }
            if let Some(model) = args.local_model {
                config.stt.local.model = model.into();
            }
            if let Some(language) = language {
                config.stt.local.language = language.to_owned();
            }
            config.onboarded = true;
            if let Some(notes) = &notes {
                notes.apply(config);
            }
            if let Some(template) = &template {
                config.notes.template = template.clone();
            }
            Ok(())
        })?;
        save_recording_choices(recording.0, recording.1)?;
        println!("Saved {}.", tilde(&Config::path()?));
        return doctor(false);
    }

    println!("Runola keeps each meeting as a plain folder: your notes, the transcript, the finished");
    println!("notes and the audio. Every step here can be changed later in Settings.\n");

    println!("1  Where meetings go");
    let current = config.library_dir()?;
    let chosen = args
        .library
        .map(Ok)
        .unwrap_or_else(|| term::ask("   Folder", &tilde(&current)).map(|answer| expand(&answer)))?;
    config = Config::update(|config| {
        if chosen != current {
            config.library = Some(chosen);
        }
        Ok(())
    })?;

    println!("\n2  Your microphone");
    let microphones = runola_core::capture::microphones().unwrap_or_default();
    let mut options: Vec<(String, String)> = vec![("System default".into(), String::new())];
    options.extend(microphones.iter().map(|m| (m.name.clone(), m.id.clone())));
    let shown: Vec<(&str, &str)> = options.iter().map(|(name, _)| (name.as_str(), "")).collect();
    let current = config
        .capture
        .microphone
        .as_deref()
        .and_then(|id| options.iter().position(|(_, known)| known == id))
        .unwrap_or(0);
    let picked = term::choose("   Which one is yours?", &shown, current)?;
    let microphone = (picked > 0).then(|| options[picked].1.clone());
    config = Config::update(|config| {
        config.capture.microphone = microphone;
        Ok(())
    })?;
    if term::confirm("   Record a few seconds to check it? Nothing is kept.", true)? {
        listen(config.capture.microphone.as_deref());
    }

    println!("\n3  Transcription");
    let engines = [
        ("On this machine", "nothing leaves it; downloads a model once; tells up to four voices apart"),
        ("Soniox", "faster, tells more voices apart; audio is uploaded when a call ends, then deleted"),
    ];
    let current = usize::from(config.stt.engine == SttEngine::Soniox);
    let default = args.engine.map(|e| matches!(e, Engine::Soniox) as usize).unwrap_or(current);
    let engine = if term::choose("   How should meetings be transcribed?", &engines, default)? == 0 {
        SttEngine::Local
    } else {
        SttEngine::Soniox
    };
    config = Config::update(|config| {
        config.stt.engine = engine;
        Ok(())
    })?;
    if config.stt.engine == SttEngine::Soniox {
        ask_key(Key::Soniox, &mut config)?;
    } else {
        let models: Vec<String> =
            LocalModel::ALL.iter().map(|m| format!("downloads about {}; {}", m.download_size(), m.about())).collect();
        let shown: Vec<(&str, &str)> =
            LocalModel::ALL.iter().zip(&models).map(|(m, about)| (m.name(), about.as_str())).collect();
        let current = LocalModel::ALL.iter().position(|m| *m == config.stt.local.model).unwrap_or(0);
        let default = args
            .local_model
            .and_then(|wanted| LocalModel::ALL.iter().position(|m| *m == LocalModel::from(wanted)))
            .unwrap_or(current);
        let model = LocalModel::ALL[term::choose("   Which model? (Parakeet suits most people.)", &shown, default)?];
        let mut language = None;
        if model.takes_language() {
            let choices: Vec<(&str, &str)> = language_choices().collect();
            let shown: Vec<(&str, &str)> = choices.iter().map(|(code, name)| (*name, *code)).collect();
            let wanted = args.language.as_deref().and_then(|w| cohere_language(w).ok());
            let current = wanted.unwrap_or(config.stt.local.language.as_str());
            let default = choices.iter().position(|(code, _)| *code == current).unwrap_or(0);
            language = Some(choices[term::choose("   What are your meetings spoken in?", &shown, default)?].0);
        }
        config = Config::update(|config| {
            config.stt.local.model = model;
            if let Some(language) = language {
                config.stt.local.language = language.to_owned();
            }
            Ok(())
        })?;
    }

    println!("\n4  Notes");
    println!("   Notes are written by a model you choose, from text only: your notes and the transcript.");
    eprintln!("   Looking for OpenCode, LM Studio and Ollama…");
    let found = notes::discover();
    choose_notes(&mut config, &found, args.notes)?;
    let all = templates::all(templates::dir().as_deref());
    let shown: Vec<(&str, &str)> = all.iter().map(|t| (t.name.as_str(), if t.custom { "yours" } else { "" })).collect();
    let current = all.iter().position(|t| t.id == config.notes.template).unwrap_or(0);
    let default = args
        .template
        .as_deref()
        .and_then(|wanted| {
            all.iter().position(|t| t.id.eq_ignore_ascii_case(wanted) || t.name.eq_ignore_ascii_case(wanted))
        })
        .unwrap_or(current);
    let picked =
        term::choose("   What kind of meetings are they, mostly? (Each meeting can choose its own.)", &shown, default)?;
    let template = all[picked].id.clone();
    Config::update(|config| {
        config.notes.template = template;
        Ok(())
    })?;
    if let Some(dir) = templates::dir() {
        println!("   Add your own kinds as Markdown files in {}.", tilde(&dir));
    }
    for check in check_notes(&Config::load()?, &found) {
        report(&check);
    }

    println!("\n5  Assistants (optional)");
    let found: Vec<&str> = clients::Client::ALL.into_iter().filter(|c| c.installed()).map(|c| c.name()).collect();
    if found.is_empty() {
        println!("   None found. Connect one later with `runola assistants connect`.");
    } else {
        println!("   Found {}. Connected, they can read your meetings when you ask them to,", found.join(", "));
        println!("   but can't change, upload, record or delete anything unless you allow more.");
        if term::confirm("   Connect them?", false)? {
            crate::assistants::run(crate::assistants::AssistantsCommand::Connect {
                clients: vec![],
                access: None,
                yes: false,
                print: false,
            })?;
        }
    }

    println!("\n6  In the background (optional)");
    if !system::autostart_enabled()
        && term::confirm("   Start Runola at login, with no window, so hotkeys and assistants find it?", false)?
    {
        system::set_autostart(true)?;
        println!("   Runola will start at login.");
    }
    if (!system::cli_dir_on_path() || !system::cli_installed()) && term::confirm("   Put `runola` on your PATH?", true)?
    {
        match system::set_cli(true) {
            Ok(()) if system::cli_dir_on_path() => println!("   Done."),
            Ok(()) => {
                println!("   Linked into ~/.local/bin, which isn't on your PATH yet: add it in your shell's profile.")
            }
            Err(e) => println!("   Couldn't: {e:#}"),
        }
    }

    save_recording_choices(recording.0, recording.1)?;
    Config::update(|config| {
        config.onboarded = true;
        Ok(())
    })?;
    println!("\nAll set. Try:");
    println!("  runola record \"Weekly sync\"   record, Ctrl-C to stop; the notes follow");
    println!("  runola show                   read the latest meeting");
    println!("  runola doctor                 check everything again");
    Ok(())
}

/// Who writes the notes, and with which model: the settings `runola setup` changes together,
/// and only these, keys and template aside.
#[derive(Debug, Clone, PartialEq)]
struct NotesChoice {
    provider: Option<NotesProvider>,
    base_url: String,
    model: String,
    opencode_model: String,
    plan: String,
    plan_model: String,
}

impl NotesChoice {
    fn of(config: &Config) -> NotesChoice {
        NotesChoice {
            provider: config.notes.provider,
            base_url: config.notes.base_url.clone(),
            model: config.notes.model.clone(),
            opencode_model: config.notes.opencode_model.clone(),
            plan: config.notes.plan.clone(),
            plan_model: config.notes.plan_model.clone(),
        }
    }

    fn apply(&self, config: &mut Config) {
        config.notes.provider = self.provider;
        config.notes.base_url.clone_from(&self.base_url);
        config.notes.model.clone_from(&self.model);
        config.notes.opencode_model.clone_from(&self.opencode_model);
        config.notes.plan.clone_from(&self.plan);
        config.notes.plan_model.clone_from(&self.plan_model);
    }

    /// Saves this choice into the settings as they are now, and gives them back.
    fn save(&self) -> Result<Config> {
        Config::update(|config| {
            self.apply(config);
            Ok(())
        })
    }
}

/// Asks who writes the notes, and with which model, and saves that.
fn choose_notes(config: &mut Config, found: &Found, wanted: Option<NotesVia>) -> Result<()> {
    ask_notes(config, found, wanted)?;
    *config = NotesChoice::of(config).save()?;
    if config.notes.provider == Some(NotesProvider::Endpoint) && !local::is_loopback(&config.notes.base_url) {
        ask_key(Key::Notes, config)?;
    }
    Ok(())
}

/// Asks who writes the notes, and with which model, into `config` alone.
fn ask_notes(config: &mut Config, found: &Found, wanted: Option<NotesVia>) -> Result<()> {
    let running = |preset: Preset| match found.server(preset) {
        Some(server) => format!("running here with {} models; nothing leaves this computer", server.models.len()),
        None => format!("not running now (it would be at {})", host(preset.base_url())),
    };
    let opencode = match &found.opencode {
        Ok((_, catalog)) => {
            format!("running here with {} models, through the providers it is signed in to", catalog.models.len())
        }
        Err(why) => format!("{why}; open it first"),
    };
    // The plans whose apps are here come first: most people already pay for one.
    let plans: Vec<&plans::Found> = found.plans.iter().collect();
    let mut options: Vec<(String, String)> = plans
        .iter()
        .map(|app| {
            let state = match app.signed_in {
                Some(false) => {
                    format!("{} is installed but not signed in; run `{}` first", app.plan.app(), app.plan.sign_in())
                }
                _ => format!("your plan, through {}", app.plan.app()),
            };
            (format!("{} plan", app.plan.name()), state)
        })
        .collect();
    options.extend([
        ("OpenCode on this computer".into(), opencode),
        ("LM Studio".into(), running(Preset::LmStudio)),
        ("Ollama".into(), running(Preset::Ollama)),
        ("OpenCode Zen".into(), "pay as you go; needs a key".into()),
        ("OpenCode Go".into(), "the subscription; needs a key".into()),
        ("Another endpoint".into(), "any OpenAI-compatible URL".into()),
    ]);
    let n = plans.len();
    let shown: Vec<(&str, &str)> = options.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let plan_at = |plan: Option<Plan>| plans.iter().position(|app| Some(app.plan) == plan);
    let current = match config.notes_provider() {
        NotesProvider::Plan => plan_at(Plan::from_id(&config.notes.plan)).unwrap_or(0),
        // Nothing set up yet: a plan that's ready is the likeliest choice.
        _ if config.notes_unconfigured() && found.opencode.is_err() => {
            plans.iter().position(|app| app.usable()).unwrap_or(n)
        }
        NotesProvider::Opencode => n,
        NotesProvider::Endpoint => match Preset::of(&config.notes.base_url) {
            Preset::LmStudio => n + 1,
            Preset::Ollama => n + 2,
            Preset::Zen => n + 3,
            Preset::Go => n + 4,
            Preset::Custom => n + 5,
        },
    };
    let default = match wanted {
        Some(via) if via.plan().is_some() => plan_at(via.plan()).unwrap_or(current),
        Some(NotesVia::Opencode) => n,
        Some(NotesVia::LmStudio) => n + 1,
        Some(NotesVia::Ollama) => n + 2,
        Some(NotesVia::Zen) => n + 3,
        Some(NotesVia::Go) => n + 4,
        _ => current,
    };
    let picked = term::choose("   Who should write them?", &shown, default)?;
    if picked < n {
        let app = plans[picked];
        config.notes.provider = Some(NotesProvider::Plan);
        config.notes.plan = app.plan.id().to_string();
        let models: Vec<(String, String)> = app
            .models
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let mut about = m.about.clone();
                if i == 0 {
                    about = if about.is_empty() { "recommended".into() } else { format!("recommended. {about}") };
                }
                (m.name.clone(), about)
            })
            .collect();
        let shown: Vec<(&str, &str)> = models.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        let current = app.models.iter().position(|m| m.id == config.notes.plan_model).unwrap_or(0);
        let picked = term::choose("   Which model?", &shown, current)?;
        config.notes.plan_model = app.models[picked].id.clone();
        if app.signed_in == Some(false) {
            println!("   Sign in before your next meeting ends: run `{}` in a terminal.", app.plan.sign_in());
        }
        return Ok(());
    }
    let picked = picked - n;
    if picked == 0 {
        config.notes.provider = Some(NotesProvider::Opencode);
        let Ok((_, catalog)) = &found.opencode else {
            config.notes.opencode_model =
                term::ask("   Model, as provider/model (empty for OpenCode's default)", &config.notes.opencode_model)?;
            return Ok(());
        };
        let default_name = catalog.default.as_ref().map_or_else(String::new, |m| m.key());
        let mut models: Vec<(String, String)> = vec![("OpenCode's default".into(), default_name)];
        models.extend(catalog.models.iter().map(|m| (m.key(), m.name.clone())));
        let shown: Vec<(&str, &str)> = models.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        let current = models.iter().position(|(key, _)| *key == config.notes.opencode_model).unwrap_or(0);
        let picked = term::choose("   Which model?", &shown, current)?;
        config.notes.opencode_model = if picked == 0 { String::new() } else { models[picked].0.clone() };
        return Ok(());
    }
    config.notes.provider = Some(NotesProvider::Endpoint);
    let preset = [Preset::LmStudio, Preset::Ollama, Preset::Zen, Preset::Go, Preset::Custom][picked - 1];
    if preset == Preset::Custom {
        config.notes.base_url = term::ask("   Endpoint", &config.notes.base_url)?;
    } else {
        config.notes.base_url = preset.base_url().to_string();
    }
    match found.server(preset).filter(|server| !server.models.is_empty()) {
        Some(server) => {
            let shown: Vec<(&str, &str)> = server.models.iter().map(|m| (m.id.as_str(), "")).collect();
            let current = server.models.iter().position(|m| m.id == config.notes.model).unwrap_or(0);
            let model = &server.models[term::choose("   Which model?", &shown, current)?];
            config.notes.model = model.id.clone();
            if let Some(minutes) = model.context.and_then(local::too_small) {
                println!(
                    "   {} reads about {minutes} minutes of talk at once. Longer meetings are written in parts,\n   which loses detail: give it a longer context in {} for better notes.",
                    model.id,
                    preset.name()
                );
            }
        }
        None => {
            let current = match preset {
                Preset::Zen | Preset::Go if config.notes.model.is_empty() => notes::DEFAULT_MODEL.to_string(),
                _ => config.notes.model.clone(),
            };
            config.notes.model = term::ask("   Model", &current)?;
        }
    }
    Ok(())
}

/// `~/x` as a path.
fn expand(answer: &str) -> PathBuf {
    match (answer.strip_prefix("~/"), dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ if answer == "~" => dirs::home_dir().unwrap_or_default(),
        _ => PathBuf::from(answer),
    }
}

fn ask_key(which: Key, config: &mut Config) -> Result<()> {
    if let Some(name) = env_key(which) {
        println!("   Using the {} in {name}.", key_name(which));
        report(&check_key(which, &Config::load()?));
        return Ok(());
    }
    let has = match which {
        Key::Soniox => !config.stt.soniox.api_key.is_empty(),
        Key::Notes => !config.notes.api_key.is_empty(),
    };
    let prompt = if has {
        format!("   {} (Enter keeps the saved one)", capitalised(key_name(which)))
    } else {
        format!("   {}", capitalised(key_name(which)))
    };
    let key = term::secret(&prompt)?;
    if !key.is_empty() {
        save_key(which, &key)?;
        *config = Config::load_file()?;
    }
    report(&check_key(which, &Config::load()?));
    Ok(())
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// Records a few seconds into a folder that is thrown away, showing the levels, and says
/// whether it heard you and the computer.
fn listen(microphone: Option<&str>) {
    let Ok(dir) = tempfile::tempdir() else { return };
    let capture = match runola_core::capture::Capture::start(dir.path(), microphone) {
        Ok(capture) => capture,
        Err(e) => return println!("   Couldn't record: {e:#}"),
    };
    println!("   Say something…");
    let (mut mic_peak, mut system_peak) = (0f32, 0f32);
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(4) {
        let levels = capture.levels();
        (mic_peak, system_peak) = (mic_peak.max(levels.mic), system_peak.max(levels.system));
        eprint!("\r   mic {}  system {} ", term::meter(levels.mic), term::meter(levels.system));
        std::io::stderr().flush().ok();
        std::thread::sleep(Duration::from_millis(80));
    }
    eprintln!();
    let problems = capture.problems();
    let _ = capture.stop();
    for problem in problems {
        println!("   {problem}");
    }
    // Below about -50 dBFS there is nothing but noise floor, as the store reckons it.
    if mic_peak > 0.003 {
        println!("   Heard you.");
    } else {
        println!("   Heard nothing from the microphone. Check it isn't muted, or pick another.");
    }
    if system_peak > 0.003 {
        println!("   Heard the computer's audio too, which is how everyone else on a call is recorded.");
    } else {
        println!("   The computer was quiet, which is fine: play something next time to check that side.");
    }
}

// MARK: The system

pub fn cli(command: CliCommand) -> Result<()> {
    let on = matches!(command, CliCommand::Install);
    system::set_cli(on)?;
    let link = system::cli_link()?;
    if !on {
        println!("Took {} away.", tilde(&link));
        return Ok(());
    }
    println!("`runola` is linked at {}.", tilde(&link));
    if !system::cli_dir_on_path() {
        let dir = tilde(link.parent().unwrap_or(&link));
        println!(
            "{dir} isn't on your PATH. Add this to your shell's profile:\n  export PATH=\"$HOME/.local/bin:$PATH\""
        );
    }
    Ok(())
}

pub fn autostart(state: Option<OnOff>) -> Result<()> {
    match state {
        None => println!("Runola {} at login.", if system::autostart_enabled() { "starts" } else { "doesn't start" }),
        Some(state) => {
            system::set_autostart(state == OnOff::On)?;
            match state {
                OnOff::On if system::autostart_needs_approval() => {
                    println!(
                        "Runola is a login item now, but macOS needs you to allow it: turn Runola on in System Settings, General, Login Items."
                    );
                    system::open_login_items();
                }
                OnOff::On if cfg!(target_os = "macos") => {
                    println!("Runola will start at login, with no window (System Settings, General, Login Items).")
                }
                OnOff::On => {
                    println!("Runola will start at login, with no window ({}).", tilde(&system::autostart_file()?))
                }
                OnOff::Off => println!("Runola won't start at login."),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counting_what_a_shorter_time_deletes_never_makes_the_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("not yet");
        let config = Config { library: Some(missing.clone()), ..Config::default() };
        assert!(due_now(&config, KeepAudio::Days30).is_none());
        assert!(!missing.exists(), "not made just to be counted");
        let going = [runola_core::retention::Due { id: "a".into(), bytes: 2_000_000 }];
        let line = going_line(KeepAudio::Days30, &going);
        assert!(
            line.starts_with("The audio of 1 meeting older than 30 days (2 MB) will be deleted within a few hours"),
            "{line}"
        );
    }

    #[test]
    fn doctor_keeps_its_human_lines_and_gives_the_same_checks_as_json() {
        let mut human = DoctorReport::new(false);
        human.section("Settings");
        human.check("settings", &Check::Good("config reads".into()));
        human.section("Recording");
        human.check("microphone", &Check::Note("the system's default microphone".into()));
        human.check(
            "library",
            &Check::Bad("can't write to ~/Documents/Runola".into(), "choose another folder with `runola setup`".into()),
        );
        assert_eq!(
            human.lines,
            [
                "Settings",
                "  ok    config reads",
                "Recording",
                "  note  the system's default microphone",
                "  fix   can't write to ~/Documents/Runola\n        choose another folder with `runola setup`",
            ]
        );

        let mut json = DoctorReport::new(true);
        json.section("Settings");
        json.check("settings", &Check::Good("config reads".into()));
        json.check("library", &Check::Bad("can't write".into(), "do this".into()));
        assert!(json.lines.is_empty(), "nothing human in JSON mode");
        assert_eq!(
            serde_json::to_value(&json.rows).unwrap(),
            serde_json::json!([
                {"check": "settings", "ok": true, "detail": "config reads", "fix": null},
                {"check": "library", "ok": false, "detail": "can't write", "fix": "do this"},
            ])
        );
    }

    #[test]
    fn a_notes_choice_changes_only_who_writes_them() {
        let mut chosen = Config::default();
        chosen.notes.provider = Some(NotesProvider::Endpoint);
        chosen.notes.base_url = Preset::Ollama.base_url().into();
        chosen.notes.model = "qwen3".into();
        let choice = NotesChoice::of(&chosen);
        // The settings on disk changed elsewhere since setup read them.
        let mut now = Config::default();
        now.notes.template = "standup".into();
        now.notes.api_key = "saved meanwhile".into();
        now.stt.engine = SttEngine::Local;
        now.assistants.enabled = true;
        choice.apply(&mut now);
        assert_eq!(NotesChoice::of(&now), choice);
        assert_eq!(now.notes.template, "standup");
        assert_eq!(now.notes.api_key, "saved meanwhile");
        assert_eq!(now.stt.engine, SttEngine::Local);
        assert!(now.assistants.enabled);
    }
}
