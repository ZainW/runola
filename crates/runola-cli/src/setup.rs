//! Getting set up: `runola setup` walks through it, `runola doctor` checks it, and `runola keys`
//! takes the API keys without them showing anywhere.

use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand, ValueEnum};
use runola_core::config::{Config, SttEngine};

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
    /// Where meetings go.
    #[arg(long)]
    library: Option<PathBuf>,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Engine {
    Local,
    Soniox,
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

fn env_key(which: Key) -> Option<&'static str> {
    let names: &[&'static str] = match which {
        Key::Soniox => &["SONIOX_API_KEY"],
        Key::Notes => &["RUNOLA_NOTES_API_KEY", "OPENCODE_API_KEY"],
    };
    names.iter().copied().find(|name| std::env::var(name).is_ok_and(|v| !v.trim().is_empty()))
}

fn key_name(which: Key) -> &'static str {
    match which {
        Key::Soniox => "Soniox API key",
        Key::Notes => "notes API key",
    }
}

pub fn keys(command: KeysCommand) -> Result<()> {
    match command {
        KeysCommand::Set { which } => {
            let key = term::secret(&format!("Paste the {} (it won't show)", key_name(which)))?;
            if key.is_empty() {
                bail!("no key given; nothing was changed");
            }
            save_key(which, &key)?;
            println!("Saved the {} in {} (readable only by you).", key_name(which), tilde(&Config::path()?));
            if let Some(name) = env_key(which) {
                println!("{name} is set in the environment, and wins over the saved key.");
            }
            report(&check_key(which, &Config::load()?));
            Ok(())
        }
        KeysCommand::Clear { which } => {
            let mut config = Config::load_file()?;
            match which {
                Key::Soniox => config.stt.soniox.api_key.clear(),
                Key::Notes => config.notes.api_key.clear(),
            }
            config.save()?;
            println!("Forgot the saved {}.", key_name(which));
            Ok(())
        }
        KeysCommand::Status => {
            let file = Config::load_file()?;
            for which in [Key::Soniox, Key::Notes] {
                let saved = match which {
                    Key::Soniox => !file.stt.soniox.api_key.is_empty(),
                    Key::Notes => !file.notes.api_key.is_empty(),
                };
                let source = match (env_key(which), saved) {
                    (Some(name), _) => format!("from {name}"),
                    (None, true) => "saved in the settings".to_string(),
                    (None, false) => "not set".to_string(),
                };
                println!("{:<16} {source}", key_name(which));
            }
            Ok(())
        }
    }
}

fn save_key(which: Key, key: &str) -> Result<()> {
    let mut config = Config::load_file()?;
    match which {
        Key::Soniox => config.stt.soniox.api_key = key.trim().to_string(),
        Key::Notes => config.notes.api_key = key.trim().to_string(),
    }
    config.save()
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

fn report(check: &Check) {
    match check {
        Check::Good(what) => println!("  ok    {what}"),
        Check::Note(what) => println!("  note  {what}"),
        Check::Bad(what, fix) => println!("  fix   {what}\n        {fix}"),
    }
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
        Key::Notes => {
            let notes = &config.notes;
            if notes.api_key.is_empty() && notes.base_url.starts_with("https://opencode.ai") {
                return Check::Bad("the notes model has no API key".into(), "runola keys set notes".into());
            }
            match get(&format!("{}/models", notes.base_url.trim_end_matches('/')), &notes.api_key) {
                Ok((200, body)) => {
                    let listed = serde_json::from_str::<serde_json::Value>(&body).ok().and_then(|v| {
                        v["data"]
                            .as_array()
                            .map(|models| models.iter().any(|m| m["id"].as_str() == Some(notes.model.as_str())))
                    });
                    match listed {
                        Some(true) => Check::Good(format!(
                            "{} is offered at {}; the key is checked on the first write-up",
                            notes.model, notes.base_url
                        )),
                        Some(false) => Check::Bad(
                            format!("{} isn't offered at {}", notes.model, notes.base_url),
                            "change the model in Settings, or `model = …` under [notes] in the settings file".into(),
                        ),
                        None => {
                            Check::Note(format!("{} answers; the key is checked on the first write-up", notes.base_url))
                        }
                    }
                }
                Ok((401 | 403, _)) => {
                    Check::Bad("the notes provider rejected the key".into(), "runola keys set notes".into())
                }
                Ok((code, _)) => Check::Note(format!(
                    "the notes provider answered HTTP {code}; the key is checked on the first write-up"
                )),
                Err(e) => Check::Note(format!("couldn't reach the notes provider: {e:#}")),
            }
        }
    }
}

pub fn doctor() -> Result<()> {
    println!("Settings");
    let config = match Config::load() {
        Ok(config) => {
            report(&Check::Good(format!("{} reads", tilde(&Config::path()?))));
            config
        }
        Err(e) => {
            report(&Check::Bad(format!("{e:#}"), format!("fix or remove {}", tilde(&Config::path()?))));
            return Ok(());
        }
    };
    let library = config.library_dir()?;
    let writable = runola_core::store::Library::open(&library)
        .and_then(|_| tempfile::NamedTempFile::new_in(&library).map_err(Into::into))
        .is_ok();
    report(&match writable {
        true => Check::Good(format!("meetings go in {}", tilde(&library))),
        false => Check::Bad(
            format!("can't write to {}", tilde(&library)),
            "choose another folder with `runola setup`".into(),
        ),
    });

    println!("Recording");
    match runola_core::capture::microphones() {
        Ok(found) => {
            let chosen = config.capture.microphone.as_deref();
            match chosen {
                None if found.is_empty() => report(&Check::Bad(
                    "no microphone is connected".into(),
                    "plug one in; `runola microphones` lists them".into(),
                )),
                None => report(&Check::Good("the system's default microphone".into())),
                Some(id) => match found.iter().find(|m| m.id == id) {
                    Some(m) => report(&Check::Good(format!("microphone: {}", m.name))),
                    None => {
                        report(&Check::Note("the chosen microphone isn't connected, so the default is used".into()))
                    }
                },
            }
        }
        Err(e) => report(&Check::Bad(
            format!("can't list microphones: {e:#}"),
            "is the audio server (PipeWire) running?".into(),
        )),
    }
    report(&Check::Note("system audio is checked by `runola setup`, which records a moment of it".into()));

    println!("Transcription");
    match config.stt.engine {
        SttEngine::Local => {
            let present = local_models_present();
            report(&match present {
                Some(true) => Check::Good("on this machine; the models are downloaded".into()),
                Some(false) => {
                    Check::Note("on this machine; the first meeting downloads about 880 MB of models".into())
                }
                None => Check::Bad(
                    "this build has no on-device engine".into(),
                    "choose Soniox: `runola setup --engine soniox`".into(),
                ),
            });
        }
        SttEngine::Soniox => report(&check_key(Key::Soniox, &config)),
    }

    println!("Notes");
    report(&check_key(Key::Notes, &config));

    println!("Runola");
    match crate::service::status() {
        Some(status) => report(&Check::Good(format!("running (version {})", status.version))),
        None => {
            report(&Check::Note("not running; it starts when you open it, record, or an assistant needs it".into()))
        }
    }
    report(&match system::autostart_enabled() {
        true => Check::Good("starts at login".into()),
        false => Check::Note("doesn't start at login: `runola autostart on`".into()),
    });
    let on_path = std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join("runola").is_file()));
    report(&match on_path {
        true => Check::Good("`runola` is on the PATH".into()),
        false => Check::Note("`runola` isn't on your PATH: `runola cli install`".into()),
    });

    println!("Assistants");
    let connected: Vec<&str> = clients::connected().into_iter().map(|c| c.name()).collect();
    report(&match (config.assistants.enabled, connected.is_empty()) {
        (false, _) => {
            Check::Note("off: `runola assistants connect` to let Claude Code and others read your meetings".into())
        }
        (true, true) => Check::Note("on, but none is connected: `runola assistants connect`".into()),
        (true, false) => Check::Good(format!(
            "{} may {}",
            connected.join(", "),
            config.assistants.access.iter().map(|a| a.name()).collect::<Vec<_>>().join(", ")
        )),
    });
    Ok(())
}

/// Whether the on-device engine's models are on disk, or `None` without that engine.
fn local_models_present() -> Option<bool> {
    #[cfg(feature = "local")]
    {
        use runola_core::stt::local::models;
        Some(models::dir().is_ok_and(|dir| models::present(&dir)))
    }
    #[cfg(not(feature = "local"))]
    None
}

// MARK: Setup

pub fn setup(args: SetupArgs) -> Result<()> {
    let interactive = term::interactive() && !args.yes;
    let mut config = Config::load_file().context("reading the settings")?;
    if !interactive {
        if let Some(library) = args.library {
            config.library = Some(library);
        }
        if let Some(engine) = args.engine {
            config.stt.engine = match engine {
                Engine::Local => SttEngine::Local,
                Engine::Soniox => SttEngine::Soniox,
            };
        }
        config.save()?;
        println!("Saved {}.", tilde(&Config::path()?));
        return doctor();
    }

    println!("Runola keeps each meeting as a plain folder: your notes, the transcript, the finished");
    println!("notes and the audio. Every step here can be changed later in Settings.\n");

    println!("1  Where meetings go");
    let current = config.library_dir()?;
    let chosen = args
        .library
        .map(Ok)
        .unwrap_or_else(|| term::ask("   Folder", &tilde(&current)).map(|answer| expand(&answer)))?;
    if chosen != current {
        config.library = Some(chosen);
    }
    config.save()?;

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
    config.capture.microphone = (picked > 0).then(|| options[picked].1.clone());
    config.save()?;
    if term::confirm("   Record a few seconds to check it? Nothing is kept.", true)? {
        listen(config.capture.microphone.as_deref());
    }

    println!("\n3  Transcription");
    let engines = [
        ("On this machine", "nothing leaves it; downloads about 880 MB once; tells up to four voices apart"),
        ("Soniox", "faster, tells more voices apart; audio is uploaded when a call ends, then deleted"),
    ];
    let current = usize::from(config.stt.engine == SttEngine::Soniox);
    let default = args.engine.map(|e| matches!(e, Engine::Soniox) as usize).unwrap_or(current);
    config.stt.engine = if term::choose("   How should meetings be transcribed?", &engines, default)? == 0 {
        SttEngine::Local
    } else {
        SttEngine::Soniox
    };
    config.save()?;
    if config.stt.engine == SttEngine::Soniox {
        ask_key(Key::Soniox, &mut config)?;
    }

    println!("\n4  Notes");
    println!("   Notes are written by a model you choose, from text only: your notes and the transcript.");
    println!("   Any OpenAI-compatible endpoint works, one on this machine included.");
    config.notes.base_url = term::ask("   Endpoint", &config.notes.base_url)?;
    config.notes.model = term::ask("   Model", &config.notes.model)?;
    config.save()?;
    ask_key(Key::Notes, &mut config)?;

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

    println!("\nAll set. Try:");
    println!("  runola record \"Weekly sync\"   record, Ctrl-C to stop; the notes follow");
    println!("  runola show                   read the latest meeting");
    println!("  runola doctor                 check everything again");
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
                OnOff::On => {
                    println!("Runola will start at login, with no window ({}).", tilde(&system::autostart_file()?))
                }
                OnOff::Off => println!("Runola won't start at login."),
            }
        }
    }
    Ok(())
}
