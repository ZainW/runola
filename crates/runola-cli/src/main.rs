//! Drives runola-core from a terminal: everything the app does, without the app.

use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use runola_core::capture::Capture;
use runola_core::config::Config;
use runola_core::detect::{MeetingDetector, MicEvent, Watcher};
use runola_core::notes::render_transcript;
use runola_core::pipeline::{self, Step};
use runola_core::store::{DEFAULT_TITLE, Library, Meeting, Status};

#[derive(Parser)]
#[command(name = "runola-cli", version, about = "Record meetings, transcribe them and write up the notes.")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Record the microphone and system audio until Ctrl-C.
    Record {
        /// Name for the meeting.
        #[arg(default_value = DEFAULT_TITLE)]
        title: String,
        /// Stop by itself after this many seconds.
        #[arg(long)]
        seconds: Option<u64>,
    },
    /// List the microphones that can be recorded from.
    Microphones,
    /// List meetings, newest first.
    List,
    /// Transcribe a recorded meeting.
    Transcribe { meeting: String },
    /// Write finished notes from a meeting's notes and transcript.
    Enhance { meeting: String },
    /// Do whatever is left: recover an interrupted recording, transcribe, write the notes.
    WriteUp { meeting: String },
    /// Print a meeting's transcript, and its notes if it has any.
    Show { meeting: String },
    /// Rename a speaker, for example `s1 Priya`. An empty name resets it.
    Speaker { meeting: String, id: String, name: String },
    /// Report apps opening the microphone, and when that looks like a meeting.
    Watch,
}

fn main() -> Result<()> {
    log::set_logger(&StderrLog).expect("no logger is set yet");
    log::set_max_level(log::LevelFilter::Warn);

    let cli = Cli::parse();
    let config = Config::load()?;
    let library = Library::open(config.library_dir()?)?;
    match cli.command {
        Command::Record { title, seconds } => record(&config, &library, &title, seconds),
        Command::Microphones => microphones(&config),
        Command::List => list(&library),
        Command::Transcribe { meeting } => transcribe(&config, library.find(&meeting)?),
        Command::Enhance { meeting } => enhance(&config, library.find(&meeting)?),
        Command::WriteUp { meeting } => write_up(&config, library.find(&meeting)?),
        Command::Show { meeting } => show(&library.find(&meeting)?),
        Command::Speaker { meeting, id, name } => {
            let mut meeting = library.find(&meeting)?;
            meeting.rename_speaker(&id, &name)?;
            println!("{id} is now {}", meeting.speaker_name(&id));
            Ok(())
        }
        Command::Watch => watch(),
    }
}

struct StderrLog;

impl log::Log for StderrLog {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        eprintln!("{}: {}", record.level().as_str().to_lowercase(), record.args());
    }

    fn flush(&self) {}
}

fn stop_flag() -> Result<Arc<AtomicBool>> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    ctrlc::set_handler(move || flag.store(true, Ordering::Relaxed)).context("listening for Ctrl-C")?;
    Ok(stop)
}

fn record(config: &Config, library: &Library, title: &str, seconds: Option<u64>) -> Result<()> {
    let stop = stop_flag()?;
    let mut meeting = library.create(title, jiff::Zoned::now())?;
    let capture = Capture::start(meeting.dir(), config.capture.microphone.as_deref())?;
    eprintln!("Recording into {}", meeting.dir().display());
    eprintln!("Press Ctrl-C to stop.");

    let limit = seconds.map(Duration::from_secs);
    while !stop.load(Ordering::Relaxed) && limit.is_none_or(|limit| capture.elapsed() < limit) {
        let (elapsed, levels) = (capture.elapsed().as_secs(), capture.levels());
        eprint!(
            "\r{:02}:{:02}  mic {}  system {} ",
            elapsed / 60,
            elapsed % 60,
            meter(levels.mic),
            meter(levels.system)
        );
        std::io::stderr().flush().ok();
        std::thread::sleep(Duration::from_millis(100));
    }
    eprintln!();

    let recording = capture.stop()?;
    meeting.meta.duration_ms = recording.duration.as_millis() as u64;
    meeting.meta.mic = recording.mic;
    meeting.meta.system = recording.system;
    meeting.meta.status = Status::Recorded;
    meeting.save()?;

    for problem in &recording.problems {
        eprintln!("warning: {problem}");
    }
    if !recording.mic.has_audio() && !recording.system.has_audio() {
        eprintln!("warning: both tracks are silent");
    }
    println!("{}", meeting.id());
    Ok(())
}

fn microphones(config: &Config) -> Result<()> {
    let chosen = config.capture.microphone.as_deref();
    println!("{} System default", if chosen.is_none() { "*" } else { " " });
    for microphone in runola_core::capture::microphones()? {
        println!(
            "{} {}    {}",
            if chosen == Some(microphone.id.as_str()) { "*" } else { " " },
            microphone.name,
            microphone.id
        );
    }
    Ok(())
}

fn meter(level: f32) -> String {
    const WIDTH: usize = 12;
    // -48 dB to 0 dB across the bar.
    let db = 20.0 * level.max(1e-6).log10();
    let filled = (((db + 48.0) / 48.0).clamp(0.0, 1.0) * WIDTH as f32).round() as usize;
    format!("[{}{}]", "#".repeat(filled), " ".repeat(WIDTH - filled))
}

fn list(library: &Library) -> Result<()> {
    let meetings = library.meetings()?;
    if meetings.is_empty() {
        println!("No meetings in {} yet. Start one with `runola-cli record`.", library.root().display());
    }
    for meeting in meetings {
        let seconds = meeting.meta.duration_ms / 1000;
        let status = match meeting.meta.status {
            Status::Recording => "recording (or interrupted)",
            Status::Recorded => "recorded",
            Status::Transcribed => "transcribed",
            Status::Enhanced => "enhanced",
        };
        println!("{}  {:>3}:{:02}  {status}", meeting.id(), seconds / 60, seconds % 60);
    }
    Ok(())
}

fn transcribe(config: &Config, mut meeting: Meeting) -> Result<()> {
    if meeting.meta.status == Status::Recording {
        bail!("{} is still recording, or its recording was interrupted", meeting.id());
    }
    eprintln!("Transcribing {}…", meeting.id());
    let started = Instant::now();
    let transcript = pipeline::transcribe(config, &meeting, &mut |step| {
        if let Step::Downloading(percent) = step {
            eprint!("\rDownloading the transcription models… {percent}% ");
        }
    })?;
    meeting.set_transcript(&transcript)?;
    eprintln!("{} segments in {:.0}s", transcript.segments.len(), started.elapsed().as_secs_f32());
    print!("{}", render_transcript(&meeting, &transcript));
    Ok(())
}

fn enhance(config: &Config, mut meeting: Meeting) -> Result<()> {
    pipeline::write_notes(config, &mut meeting, &mut |_| eprintln!("Writing notes…"))?;
    print!("{}", meeting.enhanced()?.unwrap_or_default());
    Ok(())
}

fn write_up(config: &Config, mut meeting: Meeting) -> Result<()> {
    pipeline::write_up(config, &mut meeting, &mut |step| match step {
        Step::Downloading(percent) => eprint!("\rDownloading the transcription models… {percent}% "),
        Step::Transcribing => eprintln!("\nTranscribing…"),
        Step::Writing => eprintln!("Writing notes…"),
    })?;
    show(&meeting)
}

fn show(meeting: &Meeting) -> Result<()> {
    println!("# {}\n", meeting.meta.title);
    if let Some(enhanced) = meeting.enhanced()? {
        println!("{}", enhanced.trim_end());
        println!();
    }
    match meeting.transcript()? {
        Some(transcript) => {
            print!("{}", render_transcript(meeting, &transcript));
            // Who the unnamed voices might be, with the command that names them.
            let guesses = runola_core::speakers::guess_names(&transcript.segments, &meeting.meta.speakers);
            if !guesses.is_empty() {
                println!();
            }
            for (id, guess) in guesses {
                println!(
                    "{} might be {}: {} said \"{}\"\n  runola-cli speaker {} {id} {}",
                    meeting.speaker_name(&id),
                    guess.name,
                    meeting.speaker_name(&guess.said_by),
                    guess.line,
                    shell_quote(&meeting.id()),
                    shell_quote(&guess.name)
                );
            }
        }
        None => println!("Not transcribed yet. Run `runola-cli transcribe \"{}\"`.", meeting.id()),
    }
    Ok(())
}

/// Quotes a word for a POSIX shell, so a title with quotes or `$` in it pastes as one argument.
fn shell_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

fn watch() -> Result<()> {
    let stop = stop_flag()?;
    let (tx, rx) = mpsc::channel();
    let watcher = Watcher::start(move |event| {
        let _ = tx.send(event);
    })?;
    eprintln!("Watching for apps using the microphone. Press Ctrl-C to stop.");

    let mut detector = MeetingDetector::default();
    while !stop.load(Ordering::Relaxed) {
        if let Ok(event) = rx.recv_timeout(Duration::from_millis(250)) {
            match &event {
                MicEvent::Opened(user) => println!("opened  {}", user.app),
                MicEvent::Closed(user) => println!("closed  {}", user.app),
            }
            let was_in_meeting = detector.in_meeting();
            detector.handle(event, Instant::now());
            if was_in_meeting && !detector.in_meeting() {
                println!("meeting over");
            }
        }
        if let Some(user) = detector.poll(Instant::now()) {
            println!("meeting detected in {}", user.app);
        }
    }
    watcher.stop();
    Ok(())
}
