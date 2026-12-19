//! Runola's command line and its MCP server. `runola <command>` runs this; so does
//! `runola-cli`, the old name, for one more release.

mod assistants;
pub mod clients;
pub mod mcp;
mod meetings;
pub mod service;
mod setup;
pub mod system;
mod term;

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::process::ExitCode;

use anyhow::Result;
use clap::{Args, CommandFactory, Parser, Subcommand};
use runola_core::assistants::Access;

/// Exit codes, so scripts can tell what went wrong.
pub mod exit {
    pub const FAILED: u8 = 1;
    pub const USAGE: u8 = 2;
    /// No such meeting, or more than one matched.
    pub const NOT_FOUND: u8 = 3;
    /// It needs the running Runola, which isn't running and couldn't be started.
    pub const NO_SERVICE: u8 = 4;
    /// Not allowed: an assistant's access, or a meeting that is busy.
    pub const NOT_ALLOWED: u8 = 5;
}

/// An error with the exit code it should end the program with.
#[derive(Debug)]
pub struct Coded {
    pub code: u8,
    pub message: String,
}

impl Coded {
    pub fn new(code: u8, message: impl Into<String>) -> Coded {
        Coded { code, message: message.into() }
    }
}

impl std::fmt::Display for Coded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Coded {}

#[derive(Parser)]
#[command(
    name = "runola",
    version,
    about = "Record meetings, transcribe them and write up the notes.",
    after_help = "Run `runola` with no command to open the window. A meeting is `last`, its id, its folder name, or part of the folder name."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Args, Clone, Copy, Default)]
pub struct Json {
    /// Print JSON instead of text.
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
enum Command {
    /// What Runola is up to: the library, the latest meeting, recording, assistants.
    Status(Json),
    /// Set Runola up in a terminal: where meetings go, the microphone, transcription, notes.
    Setup(setup::SetupArgs),
    /// Check that recording, transcription and notes will work, and say how to fix what won't.
    Doctor(Json),

    /// Record a meeting until Ctrl-C, then write it up.
    Record {
        /// Name for the meeting.
        title: Option<String>,
        /// Stop by itself after this many seconds.
        #[arg(long)]
        seconds: Option<u64>,
        /// Don't wait for the write-up; leave it to Runola.
        #[arg(long)]
        no_wait: bool,
    },
    /// Start recording, or stop if Runola is recording.
    Toggle,
    /// Start recording.
    Start {
        /// Name for the meeting.
        title: Option<String>,
    },
    /// Stop recording, and write the meeting up.
    Stop,

    /// Make a meeting from a recording made elsewhere (a Zoom or Meet download, a voice memo,
    /// a video), then write it up. The file is only read: it stays where it is, unchanged.
    Import {
        /// M4A, MP3, WAV, FLAC, Ogg, Opus, WebM, MP4 or MOV.
        file: std::path::PathBuf,
        /// Name for the meeting, instead of one made from the file's name.
        #[arg(long)]
        title: Option<String>,
        /// The kind of meeting to write the notes for, kept with it (`runola setup` lists them).
        #[arg(long)]
        template: Option<String>,
    },

    /// List meetings, newest first.
    List {
        /// Only meetings since then: 7d, 2w, 24h, or a date such as 2026-11-01.
        #[arg(long)]
        since: Option<String>,
        /// At most this many.
        #[arg(long, default_value_t = 50)]
        limit: usize,
        #[command(flatten)]
        json: Json,
    },
    /// Find words in titles, notes and transcripts.
    Search {
        #[arg(required = true)]
        words: Vec<String>,
        #[arg(long, default_value_t = 30)]
        limit: usize,
        #[command(flatten)]
        json: Json,
    },
    /// Ask the notes model a question about your meetings, or one of them. Only the parts of
    /// meetings that mention the question's words are sent, with their notes.
    Ask {
        #[arg(required = true)]
        question: Vec<String>,
        /// Ask about this meeting alone, rather than all of them.
        #[arg(long)]
        meeting: Option<String>,
        #[command(flatten)]
        json: Json,
    },
    /// List the action items from every meeting's notes: open ones, unless asked otherwise.
    Todo {
        /// Done ones as well as open ones.
        #[arg(long, conflicts_with = "done")]
        all: bool,
        /// Only the ones ticked off.
        #[arg(long)]
        done: bool,
        /// Only yours: for "Me", "You", or your name.
        #[arg(long)]
        mine: bool,
        #[command(flatten)]
        json: Json,
    },
    /// Print a meeting's notes and transcript.
    Show {
        #[arg(default_value = "last")]
        meeting: String,
        /// Only the finished notes.
        #[arg(long, conflicts_with_all = ["mine", "transcript"])]
        notes: bool,
        /// Only what you typed during the meeting.
        #[arg(long, conflicts_with = "transcript")]
        mine: bool,
        /// Only the transcript.
        #[arg(long)]
        transcript: bool,
        #[command(flatten)]
        json: Json,
    },
    /// Write a meeting's notes out as Markdown, text or JSON, with its transcript if asked.
    Export {
        #[arg(default_value = "last")]
        meeting: String,
        #[arg(long, value_enum, default_value_t = meetings::Format::Md)]
        format: meetings::Format,
        /// Include the transcript.
        #[arg(long)]
        transcript: bool,
        /// A clean recap to paste into an email or a chat: plain text without the times that
        /// cite the transcript, the bold or the personal notes, and action items not done.
        #[arg(long, conflicts_with = "transcript")]
        clean: bool,
        /// Write to this file instead of printing.
        #[arg(short, long)]
        output: Option<std::path::PathBuf>,
    },
    /// Do whatever is left: recover a cut-short recording, transcribe, write the notes.
    WriteUp {
        #[arg(default_value = "last")]
        meeting: String,
        /// Start over: a new transcript, then new notes.
        #[arg(long)]
        again: bool,
        /// The kind of meeting to write the notes for, kept with it (`runola setup` lists them);
        /// `default` follows the settings. Notes already written are written again.
        #[arg(long)]
        template: Option<String>,
    },
    /// Write the notes again from the transcript, with speakers as they are named now.
    #[command(alias = "enhance")]
    RewriteNotes {
        #[arg(default_value = "last")]
        meeting: String,
        /// The kind of meeting to write the notes for, kept with it; `default` follows the settings.
        #[arg(long)]
        template: Option<String>,
    },
    /// Transcribe a meeting again, keeping its notes.
    Transcribe {
        #[arg(default_value = "last")]
        meeting: String,
    },
    /// Name a speaker, for example `runola speaker last s1 Priya`. An empty name resets it.
    Speaker { meeting: String, id: String, name: Vec<String> },
    /// Retitle a meeting, which renames its folder.
    Title {
        meeting: String,
        #[arg(required = true)]
        title: Vec<String>,
    },
    /// Keep a meeting from assistants: it leaves every tool, search included.
    Hide { meeting: String },
    /// Let assistants see a meeting again.
    Unhide { meeting: String },
    /// Keep a meeting's recording, whatever the recording retention setting says.
    Keep {
        meeting: String,
        /// Let the recording follow the recording retention setting again.
        #[arg(long)]
        off: bool,
    },
    /// Move a meeting's folder to the trash, where it can still be recovered.
    Trash {
        meeting: String,
        /// Don't ask first.
        #[arg(long, short)]
        yes: bool,
        #[command(flatten)]
        json: Json,
    },
    /// Open a meeting in the window.
    Open {
        #[arg(default_value = "last")]
        meeting: String,
    },
    /// List the microphones that can be recorded from.
    Microphones(Json),
    /// Report apps opening the microphone, and when that looks like a meeting.
    Watch,

    /// Set the API keys for transcription and notes, without them showing anywhere.
    #[command(subcommand)]
    Keys(setup::KeysCommand),
    /// Let assistants (Claude Code, Cursor, Codex…) use Runola, and see what they did.
    #[command(subcommand)]
    Assistants(assistants::AssistantsCommand),
    /// Put `runola` on your PATH, or take it off.
    #[command(subcommand)]
    Cli(setup::CliCommand),
    /// Start Runola, with no window, when you log in.
    Autostart {
        #[arg(value_enum)]
        state: Option<setup::OnOff>,
    },
    /// Update Runola to the latest release.
    Update {
        /// Only say whether there is a newer version.
        #[arg(long)]
        check: bool,
    },
    /// Print shell completions: `runola completions zsh > ~/.zfunc/_runola`.
    Completions { shell: clap_complete::Shell },

    /// The MCP server assistants run. It speaks over stdin and stdout.
    Mcp {
        /// Allow less than Settings does, for this assistant only: `read`, or `read,edit`.
        #[arg(long, value_parser = parse_access)]
        access: Option<BTreeSet<Access>>,
    },
}

fn parse_access(words: &str) -> Result<BTreeSet<Access>, String> {
    Access::parse_list(words).map_err(|e| e.to_string())
}

/// Runs the command line on `args` (without the program name) and says how it went.
pub fn run(args: Vec<OsString>) -> ExitCode {
    quiet_when_the_reader_goes();
    log::set_logger(&StderrLog).ok();
    log::set_max_level(log::LevelFilter::Warn);
    let cli = match Cli::try_parse_from(std::iter::once(OsString::from("runola")).chain(args)) {
        Ok(cli) => cli,
        Err(e) => {
            let _ = e.print();
            return ExitCode::from(if e.use_stderr() { exit::USAGE } else { 0 });
        }
    };
    match dispatch(cli.command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            let busy = e.chain().any(|cause| cause.is::<runola_core::store::Busy>());
            let code = match e.downcast_ref::<Coded>() {
                Some(coded) => coded.code,
                None if busy => exit::NOT_ALLOWED,
                None => exit::FAILED,
            };
            eprintln!("runola: {e:#}");
            ExitCode::from(code)
        }
    }
}

/// Whether `word`, the first argument, is one of the commands here.
pub fn is_command(word: &str) -> bool {
    Cli::command().get_subcommands().any(|c| c.get_name() == word || c.get_all_aliases().any(|a| a == word))
        || matches!(word, "help" | "--help" | "-h" | "--version" | "-V")
}

fn dispatch(command: Command) -> Result<()> {
    match command {
        Command::Status(json) => meetings::status(json.json),
        Command::Setup(args) => setup::setup(args),
        Command::Doctor(json) => setup::doctor(json.json),
        Command::Record { title, seconds, no_wait } => meetings::record(title, seconds, no_wait),
        Command::Toggle => meetings::toggle(),
        Command::Start { title } => meetings::start(title),
        Command::Stop => meetings::stop(),
        Command::Import { file, title, template } => meetings::import(&file, title, template.as_deref()),
        Command::List { since, limit, json } => meetings::list(since.as_deref(), limit, json.json),
        Command::Search { words, limit, json } => meetings::search(&words.join(" "), limit, json.json),
        Command::Ask { question, meeting, json } => meetings::ask(&question.join(" "), meeting.as_deref(), json.json),
        Command::Todo { all, done, mine, json } => meetings::todo(all, done, mine, json.json),
        Command::Show { meeting, notes, mine, transcript, json } => {
            meetings::show(&meeting, meetings::Part::pick(notes, mine, transcript), json.json)
        }
        Command::Export { meeting, format, transcript, clean, output } => {
            meetings::export(&meeting, format, transcript, clean, output.as_deref())
        }
        Command::WriteUp { meeting, again, template } => meetings::write_up(&meeting, again, template.as_deref()),
        Command::RewriteNotes { meeting, template } => meetings::rewrite_notes(&meeting, template.as_deref()),
        Command::Transcribe { meeting } => meetings::transcribe(&meeting),
        Command::Speaker { meeting, id, name } => meetings::speaker(&meeting, &id, &name.join(" ")),
        Command::Title { meeting, title } => meetings::title(&meeting, &title.join(" ")),
        Command::Hide { meeting } => meetings::hide(&meeting, true),
        Command::Unhide { meeting } => meetings::hide(&meeting, false),
        Command::Keep { meeting, off } => meetings::keep(&meeting, !off),
        Command::Trash { meeting, yes, json } => meetings::trash(&meeting, yes, json.json),
        Command::Open { meeting } => meetings::open(&meeting),
        Command::Microphones(json) => meetings::microphones(json.json),
        Command::Watch => meetings::watch(),
        Command::Keys(command) => setup::keys(command),
        Command::Assistants(command) => assistants::run(command),
        Command::Cli(command) => setup::cli(command),
        Command::Autostart { state } => setup::autostart(state),
        Command::Completions { shell } => {
            let mut script = Vec::new();
            clap_complete::generate(shell, &mut Cli::command(), "runola", &mut script);
            use std::io::Write as _;
            match std::io::stdout().lock().write_all(&script) {
                Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(e.into()),
                _ => Ok(()),
            }
        }
        Command::Mcp { access } => {
            start_mcp_log_redaction();
            mcp::serve(access)
        }
        Command::Update { check } => update(check),
    }
}

fn update(check_only: bool) -> Result<()> {
    use runola_core::update;
    if !update::ENABLED {
        return Err(Coded::new(
            exit::FAILED,
            "this Runola was built from source, so it updates from git: pull, then run scripts/install.sh",
        )
        .into());
    }
    let Some(release) = update::check()? else {
        println!("Runola {} is the latest version.", update::VERSION);
        return Ok(());
    };
    if check_only {
        println!("Runola {} is out; this is {}. `runola update` installs it.", release.version, update::VERSION);
        return Ok(());
    }
    eprintln!("Downloading Runola {}…", release.version);
    let staged = update::download(&release)?;
    update::install(&staged)?;
    println!("Updated to Runola {}.", staged.version);
    if runola_core::control::call(&runola_core::control::Request::Ping).is_ok() {
        println!("Runola is running: quit it and open it again to use the new version.");
    }
    Ok(())
}

struct StderrLog;

/// Set while the MCP server runs, whose stderr goes to an assistant that must not be shown
/// where the library or home folder is.
static MCP_LOG_REDACT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static LOG_ROOTS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

fn start_mcp_log_redaction() {
    MCP_LOG_REDACT.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = LOG_ROOTS.set({
        let mut roots = Vec::new();
        if let Some(home) = dirs::home_dir() {
            roots.push(home.display().to_string());
        }
        if let Some(told) = std::env::var_os("RUNOLA_LIBRARY").filter(|dir| !dir.is_empty()) {
            roots.push(std::path::PathBuf::from(told).display().to_string());
        }
        if let Ok(config) = runola_core::config::Config::load()
            && let Ok(dir) = config.library_dir()
        {
            roots.push(dir.display().to_string());
            if let Ok(real) = std::fs::canonicalize(&dir) {
                roots.push(real.display().to_string());
            }
        }
        roots.retain(|root| !root.is_empty());
        roots.sort_by_key(|root| std::cmp::Reverse(root.len()));
        roots.dedup();
        roots
    });
}

fn redact_log_paths(message: &str) -> String {
    let mut out = message.to_string();
    if let Some(roots) = LOG_ROOTS.get() {
        for root in roots {
            out = out.replace(root, "<path>");
        }
    }
    out
}

impl log::Log for StderrLog {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        // What the audio decoders note about a file's layout is for their developers.
        if record.target().starts_with("symphonia") {
            return;
        }
        let message = record.args().to_string();
        let message = if MCP_LOG_REDACT.load(std::sync::atomic::Ordering::Relaxed) {
            redact_log_paths(&message)
        } else {
            message
        };
        eprintln!("{}: {}", record.level().as_str().to_lowercase(), message);
    }

    fn flush(&self) {}
}

/// A reader that stops early, as `runola todo | head` does, closes the pipe under the output,
/// and `println!` then panics. That is not a failure: the command ends there, quietly and
/// successfully, as other command-line tools do. (The signal itself stays ignored, so writes to
/// the running Runola's socket still fail as errors rather than ending the process.)
fn quiet_when_the_reader_goes() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| info.payload().downcast_ref::<&str>().copied());
        if message.is_some_and(stdout_closed) {
            std::process::exit(0);
        }
        before(info);
    }));
}

/// Whether a panic says stdout's reader went away.
fn stdout_closed(message: &str) -> bool {
    message.starts_with("failed printing to stdout") && message.contains(&format!("os error {}", libc::EPIPE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_reader_gone_from_stdout_counts_as_the_end() {
        assert!(stdout_closed("failed printing to stdout: Broken pipe (os error 32)"));
        assert!(!stdout_closed("failed printing to stdout: No space left on device (os error 28)"));
        assert!(!stdout_closed("called `Option::unwrap()` on a `None` value"));
    }

    #[test]
    fn the_command_line_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn commands_are_told_from_the_window_and_its_flags() {
        assert!(is_command("list") && is_command("mcp") && is_command("enhance") && is_command("--help"));
        assert!(!is_command("--toggle") && !is_command("--snap") && !is_command("service"));
    }
}
