//! The commands about meetings: recording, listing, searching, reading, writing up, naming.

use std::collections::HashSet;
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use jiff::ZonedDateTime;
use runola_core::api;
use runola_core::capture::Capture;
use runola_core::config::Config;
use runola_core::control::{Origin, Request};
use runola_core::detect::{MeetingDetector, MicEvent, Watcher};
use runola_core::pipeline::{self, Step};
use runola_core::store::{DEFAULT_TITLE, Library, Meeting, Status};
use runola_core::stt::Progress;
use runola_core::time_left::TimeLeft;
use serde::Serialize;

use crate::term::{self, shell_quote, tilde};
use crate::{Coded, exit, service};

pub fn open_library() -> Result<(Config, Library)> {
    let config = Config::load()?;
    let library = Library::open(config.library_dir()?)?;
    Ok((config, library))
}

/// Finds a meeting, ending with [`exit::NOT_FOUND`] when none or several match.
pub fn find(library: &Library, query: &str) -> Result<Meeting> {
    library.find(query).map_err(|e| Coded::new(exit::NOT_FOUND, format!("{e:#}")).into())
}

fn you() -> Option<Origin> {
    Some(Origin::you("the command line"))
}

/// Ctrl-C presses so far. The first stops a recording; the second stops waiting.
static INTERRUPTS: AtomicUsize = AtomicUsize::new(0);

fn listen_for_ctrl_c() -> Result<()> {
    static SET: std::sync::Once = std::sync::Once::new();
    let mut result = Ok(());
    SET.call_once(|| {
        result = ctrlc::set_handler(|| {
            INTERRUPTS.fetch_add(1, Ordering::Relaxed);
        })
        .context("listening for Ctrl-C");
    });
    result
}

fn when(m: &Meeting) -> String {
    m.meta.started_at.strftime("%a %-d %b %H:%M").to_string()
}

fn length(m: &Meeting) -> String {
    let seconds = m.meta.duration_ms / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn state(m: &Meeting) -> &'static str {
    match m.meta.status {
        Status::Recording => "recording, or cut short",
        Status::Recorded => "not written up",
        Status::Transcribed => "transcribed, no notes",
        Status::Enhanced if m.notes_predate_names() => "notes predate names",
        Status::Enhanced => "notes ready",
    }
}

// MARK: Status

#[derive(Serialize)]
struct StatusJson {
    version: &'static str,
    library: String,
    meetings: usize,
    latest: Option<api::Summary>,
    running: bool,
    service: Option<runola_core::control::Status>,
    assistants: AssistantsJson,
    set_up: bool,
}

#[derive(Serialize)]
struct AssistantsJson {
    enabled: bool,
    access: Vec<&'static str>,
    connected: Vec<String>,
}

pub fn status(json: bool) -> Result<()> {
    let set_up = Config::path().is_ok_and(|path| path.is_file());
    let (config, library) = open_library()?;
    let meetings = library.meetings()?;
    let service = service::status();
    let connected: Vec<String> = crate::clients::connected().into_iter().map(|c| c.name().to_string()).collect();
    let access: Vec<&str> = config.assistants.access.iter().map(|a| a.name()).collect();
    if json {
        let out = StatusJson {
            version: env!("CARGO_PKG_VERSION"),
            library: library.root().display().to_string(),
            meetings: meetings.len(),
            latest: meetings.first().map(api::summary),
            running: service.is_some(),
            service,
            assistants: AssistantsJson { enabled: config.assistants.enabled, access, connected },
            set_up,
        };
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    println!("Runola {}", env!("CARGO_PKG_VERSION"));
    let count = match meetings.len() {
        1 => "1 meeting".to_string(),
        n => format!("{n} meetings"),
    };
    println!("  Library     {} · {count}", tilde(library.root()));
    if let Some(m) = meetings.first() {
        println!("  Latest      {} · {} · {}", m.meta.title, when(m), state(m));
    }
    let running = match &service {
        None => "not running".to_string(),
        Some(status) => match &status.recording {
            Some(r) => format!("recording \"{}\" for {}", r.title, api::clock(r.seconds * 1000)),
            None if status.starting.is_some() => "starting recording…".to_string(),
            None if let Some(failure) = &status.start_failed => failure.message.clone(),
            None if !status.working.is_empty() => format!("writing up {}", status.working.len()),
            None => "running".to_string(),
        },
    };
    println!("  Runola      {running}");
    let assistants = if config.assistants.enabled {
        let who = if connected.is_empty() { "none connected".to_string() } else { connected.join(", ") };
        format!("{} · {who}", access.join(", "))
    } else {
        "off".to_string()
    };
    println!("  Assistants  {assistants}");
    println!();
    if !set_up {
        println!("Runola isn't set up yet: run `runola setup` (a couple of minutes), or open the app.");
    } else if meetings.is_empty() {
        println!("  runola record \"Weekly sync\"   record your first meeting");
    } else {
        println!("  runola record [title]   record a meeting");
        println!("  runola show             read the latest notes");
    }
    println!("  runola help             everything else");
    Ok(())
}

// MARK: Recording

pub fn toggle() -> Result<()> {
    service::ensure()?;
    let reply = service::call(&Request::Toggle { origin: you() })?;
    if reply.pending {
        println!("Recording is starting…");
        return Ok(());
    }
    if reply.cancelled_start {
        println!("Recording start cancelled.");
        return Ok(());
    }
    let recording = service::status().is_some_and(|s| s.recording.is_some());
    let what = reply.meeting.unwrap_or_default();
    println!("{} {what}", if recording { "Recording" } else { "Stopped; writing up" });
    Ok(())
}

pub fn start(title: Option<String>) -> Result<()> {
    service::ensure()?;
    let reply = service::call(&Request::Start { title, origin: you() })?;
    if reply.pending {
        println!("Recording is starting…");
    } else {
        println!("Recording {}", reply.meeting.unwrap_or_default());
    }
    Ok(())
}

pub fn stop() -> Result<()> {
    let reply = service::call(&Request::Stop { origin: you() }).map_err(|e| match e.downcast_ref::<Coded>() {
        Some(coded) if coded.code == exit::NO_SERVICE => {
            Coded::new(exit::NO_SERVICE, "Runola isn't running, so nothing is being recorded").into()
        }
        _ => e,
    })?;
    if reply.cancelled_start {
        println!("Recording start cancelled.");
    } else {
        println!("Stopped {}; Runola is writing it up.", reply.meeting.unwrap_or_default());
    }
    Ok(())
}

pub fn record(title: Option<String>, seconds: Option<u64>, no_wait: bool) -> Result<()> {
    listen_for_ctrl_c()?;
    if let Err(e) = service::ensure() {
        // Without a desktop there is no service; record here, as a plain program would.
        eprintln!("{e:#}");
        eprintln!("Recording here instead.");
        return record_here(title.as_deref().unwrap_or(DEFAULT_TITLE), seconds);
    }
    let reply = service::call(&Request::Start { title, origin: you() })?;
    let mut folder = reply.meeting.context("Runola didn't say which meeting it is recording")?;
    let uid = reply.pending.then(|| folder.clone());
    let mut pending = reply.pending;
    if pending {
        eprintln!("Recording is starting… Press Ctrl-C to cancel.");
    } else {
        eprintln!("Recording \"{folder}\". Press Ctrl-C to stop.");
    }
    let limit = seconds.map(|s| s.saturating_mul(1000));
    let mut missed = 0;
    let mut warnings = HashSet::new();
    loop {
        std::thread::sleep(Duration::from_millis(200));
        // Runola not answering once is not the recording ending.
        let status = match service::status() {
            Some(status) => {
                missed = 0;
                status
            }
            None if missed < 10 => {
                missed += 1;
                continue;
            }
            None => bail!("Runola stopped answering while recording"),
        };
        if pending {
            if let Some(failure) = status.start_failed.filter(|failure| Some(&failure.meeting) == uid.as_ref()) {
                bail!("{}", failure.message);
            }
            if status.starting.as_ref() == uid.as_ref() {
                if INTERRUPTS.load(Ordering::Relaxed) > 0
                    && service::call(&Request::Stop { origin: you() })?.cancelled_start
                {
                    eprintln!("Recording start cancelled.");
                    return Ok(());
                }
                continue;
            }
        }
        let Some(recording) = status.recording.filter(|r| uid.as_ref().is_none_or(|uid| r.uid.as_ref() == Some(uid)))
        else {
            if !pending {
                eprintln!("\nThe recording was stopped in Runola.");
            }
            break;
        };
        folder = recording.meeting.clone();
        if std::mem::take(&mut pending) {
            eprintln!("Recording \"{folder}\". Press Ctrl-C to stop.");
        }
        recording_warnings(&mut warnings, &recording.problems);
        eprint!(
            "\r{}  mic {}  system {} ",
            api::clock(recording.seconds * 1000),
            bar(recording.mic),
            bar(recording.system)
        );
        std::io::stderr().flush().ok();
        if INTERRUPTS.load(Ordering::Relaxed) > 0 || limit.is_some_and(|limit| recording.seconds * 1000 >= limit) {
            eprintln!();
            service::call(&Request::Stop { origin: you() })?;
            break;
        }
    }
    if pending {
        let (_, library) = open_library()?;
        if let Ok(meeting) = library.find_by_uid(&folder, &folder)
            && meeting.meta.status != runola_core::store::Status::Recording
        {
            folder = meeting.id();
        } else {
            // A cancelled connection can still be cleaning up its provisional folder.
            eprintln!("No recording was kept.");
            return Ok(());
        }
    }
    // In particular, a disk failure can end the recording between two status requests.
    if let Ok((_, library)) = open_library()
        && let Ok(meeting) = folder_in(&library, &folder)
    {
        recording_warnings(&mut warnings, &meeting.meta.problems);
    }
    if no_wait {
        println!("{folder}");
        eprintln!("Runola is writing it up. `runola show {}` when it's done.", shell_quote(&folder));
        return Ok(());
    }
    eprintln!("Writing it up. Ctrl-C leaves it to Runola.");
    let interrupts = INTERRUPTS.load(Ordering::Relaxed);
    wait_for(&folder, interrupts)?;
    let (_, library) = open_library()?;
    show(&folder_in(&library, &folder)?.id(), Part::All, false)
}

fn recording_warnings(seen: &mut HashSet<String>, problems: &[String]) {
    for problem in problems {
        let key = problem.split_once(':').map_or(problem.as_str(), |(key, _)| key);
        if seen.insert(key.to_owned()) {
            eprintln!("\nwarning: {problem}");
        }
    }
}

/// A meter position, 0 to 1, as a bar.
fn bar(position: f32) -> String {
    const WIDTH: usize = 12;
    let filled = (position.clamp(0.0, 1.0) * WIDTH as f32).round() as usize;
    format!("[{}{}]", "#".repeat(filled), " ".repeat(WIDTH - filled))
}

/// The meeting in a folder, found again by name (the service may have renamed it).
fn folder_in(library: &Library, folder: &str) -> Result<Meeting> {
    find(library, folder)
}

/// Waits while the service writes a meeting up, showing what it is doing. Ctrl-C (one more
/// than `interrupts`) stops waiting and leaves the work running.
fn wait_for(folder: &str, interrupts: usize) -> Result<()> {
    wait_for_status(folder, interrupts, service::status)
}

fn wait_for_status(
    folder: &str,
    interrupts: usize,
    mut read: impl FnMut() -> Option<runola_core::control::Status>,
) -> Result<()> {
    let mut said = String::new();
    loop {
        if INTERRUPTS.load(Ordering::Relaxed) > interrupts {
            eprintln!("\nStill writing it up in Runola. `runola show {}` when it's done.", shell_quote(folder));
            std::process::exit(0);
        }
        let status = read().context("Runola stopped while writing the meeting up")?;
        if status.stopped.iter().any(|id| id == folder) {
            eprintln!();
            return Err(Coded::new(exit::FAILED, "The write-up was stopped in the Runola window.").into());
        }
        if let Some(problem) = status.problems.iter().find(|p| p.meeting == folder) {
            eprintln!();
            bail!("{} wasn't written up: {}", folder, problem.message);
        }
        match status.working.iter().find(|job| job.meeting == folder) {
            Some(job) => {
                if job.step != said {
                    // A Runola from before steps said where they stand ended them without "…".
                    let line = match job.step.contains('…') {
                        true => runola_core::stt::capitalised(&job.step),
                        false => format!("{}…", runola_core::stt::capitalised(&job.step)),
                    };
                    eprint!("\r{:width$}\r{line}", "", width = said.chars().count() + 1);
                    std::io::stderr().flush().ok();
                    said = job.step.clone();
                }
            }
            None => {
                eprintln!();
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Records in this process, for a machine with no desktop to run Runola on.
fn record_here(title: &str, seconds: Option<u64>) -> Result<()> {
    let (config, library) = open_library()?;
    let mut meeting = library.create(title, ZonedDateTime::now())?;
    let claim = meeting.claim()?;
    let capture = match Capture::start(meeting.dir(), config.capture.microphone.as_deref()) {
        Ok(capture) => capture,
        Err(e) => {
            // Nothing was recorded, so the folder made a moment ago would only be clutter.
            drop(claim);
            let _ = std::fs::remove_dir_all(meeting.dir());
            return Err(e);
        }
    };
    eprintln!("Recording into {}", tilde(meeting.dir()));
    eprintln!("Press Ctrl-C to stop.");
    let limit = seconds.map(Duration::from_secs);
    let mut warnings = HashSet::new();
    while INTERRUPTS.load(Ordering::Relaxed) == 0
        && !capture.failed()
        && limit.is_none_or(|limit| capture.elapsed() < limit)
    {
        let (elapsed, levels) = (capture.elapsed().as_secs(), capture.levels());
        recording_warnings(&mut warnings, &capture.problems());
        eprint!(
            "\r{:02}:{:02}  mic {}  system {} ",
            elapsed / 60,
            elapsed % 60,
            term::meter(levels.mic),
            term::meter(levels.system)
        );
        std::io::stderr().flush().ok();
        std::thread::sleep(Duration::from_millis(100));
    }
    eprintln!();
    let recording = capture.stop()?;
    meeting.modify(|meta| {
        meta.duration_ms = recording.duration.as_millis() as u64;
        meta.mic = recording.mic;
        meta.system = recording.system;
        meta.status = Status::Recorded;
    })?;
    drop(claim);
    recording_warnings(&mut warnings, &recording.problems);
    if !recording.mic.has_audio() && !recording.system.has_audio() {
        eprintln!("warning: both tracks are silent");
    }
    println!("{}", meeting.id());
    eprintln!("Write it up with `runola write-up {}`.", shell_quote(&meeting.id()));
    Ok(())
}

// MARK: Reading

/// When a `--since` starts: `7d`, `2w`, `24h`, or a date.
pub fn since(text: &str, now: &ZonedDateTime) -> Result<jiff::Timestamp> {
    let text = text.trim();
    let number = |suffix: char| text.strip_suffix(suffix).and_then(|n| n.trim().parse::<i64>().ok());
    let span = if let Some(n) = number('h') {
        Some(jiff::Span::new().try_hours(n))
    } else if let Some(n) = number('d') {
        Some(jiff::Span::new().try_days(n))
    } else {
        number('w').map(|n| jiff::Span::new().try_weeks(n))
    };
    if let Some(span) = span {
        let far = || anyhow::anyhow!("\"{text}\" is further back than Runola can count");
        return Ok(now.checked_sub(span.map_err(|_| far())?).map_err(|_| far())?.timestamp());
    }
    let date: jiff::civil::Date =
        text.parse().with_context(|| format!("\"{text}\" isn't a time: use 7d, 2w, 24h or a date like 2026-11-01"))?;
    Ok(date.to_zoned_datetime(now.time_zone().clone())?.timestamp())
}

pub fn list(since_text: Option<&str>, limit: usize, json: bool) -> Result<()> {
    let (_, library) = open_library()?;
    let from = since_text.map(|text| since(text, &ZonedDateTime::now())).transpose()?;
    let meetings: Vec<Meeting> = library
        .meetings()?
        .into_iter()
        .filter(|m| from.is_none_or(|from| m.meta.started_at.timestamp() >= from))
        .take(limit)
        .collect();
    if json {
        let out: Vec<api::Summary> = meetings.iter().map(api::summary_for_person).collect();
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    if meetings.is_empty() {
        match from {
            Some(_) => println!("No meetings since then."),
            None => println!("No meetings in {} yet. Record one with `runola record`.", tilde(library.root())),
        }
    }
    for m in &meetings {
        println!("{}  {:>6}  {:<22}  {}", when(m), length(m), state(m), m.meta.title);
    }
    Ok(())
}

pub fn search(query: &str, limit: usize, json: bool) -> Result<()> {
    let (_, library) = open_library()?;
    let meetings = library.meetings()?;
    let hits: Vec<(Meeting, runola_core::search::Hit)> =
        runola_core::search::find_in_all(&meetings, query, limit, limit)?
            .into_iter()
            .map(|(at, hit)| (meetings[at].clone(), hit))
            .collect();
    if json {
        let out: Vec<api::SearchHit> = hits.into_iter().map(|(m, hit)| api::search_hit(&m, hit)).collect();
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    if hits.is_empty() {
        println!("Nothing matches \"{}\".", query.trim());
        return Ok(());
    }
    let mut last = String::new();
    for (m, hit) in hits {
        if m.id() != last {
            if !last.is_empty() {
                println!();
            }
            println!("{} · {}", m.meta.title, when(&m));
            last = m.id();
        }
        let at = hit.at_ms.map(|ms| format!("[{}] ", api::clock(ms))).unwrap_or_default();
        let place = match hit.place {
            runola_core::search::Place::Title => "title",
            runola_core::search::Place::MyNotes => "your notes",
            runola_core::search::Place::Notes => "notes",
            runola_core::search::Place::Transcript => "said",
        };
        match hit.snippet {
            Some(snippet) => println!("  {place:<10} {at}{}", snippet.text),
            None => println!("  {place:<10} {}", m.meta.title),
        }
    }
    Ok(())
}

/// Asks the notes model about one meeting or all of them, printing the answer as it arrives
/// with each citation written out, then the meetings it cites.
pub fn ask(question: &str, meeting: Option<&str>, json: bool) -> Result<()> {
    use runola_core::notes::ask::{self, Event, Scope};
    let (config, library) = open_library()?;
    let writer = config.notes_writer()?;
    let (one, all);
    let scope = match meeting {
        Some(query) => {
            one = find(&library, query)?;
            Scope::Meeting(&one)
        }
        None => {
            all = library.meetings()?;
            Scope::All(&all)
        }
    };
    let mut printed = String::new();
    let mut sources = Vec::new();
    let mut out = std::io::stdout();
    let answer = writer.ask(scope, question, &mut |event| match event {
        Event::Sources(found) => {
            sources = found.to_vec();
            if !json {
                let what = match found {
                    [one] => format!("Reading {}…", one.title),
                    many => format!("Reading {} meetings…", many.len()),
                };
                eprintln!("{what}");
            }
        }
        Event::Text(text) if !json => {
            let shown = ask::plain(ask::settled(text), &sources);
            match shown.strip_prefix(printed.as_str()) {
                Some(more) => {
                    let _ = write!(out, "{more}");
                }
                // Started over, after the model said it was too long.
                None => {
                    let _ = write!(out, "\n{shown}");
                }
            }
            let _ = out.flush();
            printed = shown;
        }
        Event::Text(_) => {}
    })?;
    if json {
        #[derive(Serialize)]
        struct Asked<'a> {
            question: &'a str,
            answer: &'a str,
            plain: String,
            sources: &'a [ask::Source],
        }
        let plain = ask::plain(&answer.text, &answer.sources);
        let asked = Asked { question: question.trim(), answer: &answer.text, plain, sources: &answer.sources };
        println!("{}", serde_json::to_string_pretty(&asked)?);
        return Ok(());
    }
    let whole = ask::plain(&answer.text, &answer.sources);
    if let Some(rest) = whole.strip_prefix(printed.as_str()) {
        println!("{rest}");
    } else {
        println!("\n{whole}");
    }
    let cited: Vec<&ask::Source> = answer
        .sources
        .iter()
        .filter(|s| {
            ask::pieces(&answer.text, answer.sources.len())
                .iter()
                .any(|p| matches!(p, ask::Piece::Cite(c) if c.iter().any(|c| c.source == s.n)))
        })
        .collect();
    if !cited.is_empty() {
        println!();
        for source in cited {
            println!("  {} · {} · runola show {}", source.title, source.date, source.uid);
        }
    }
    Ok(())
}

// MARK: Action items

#[derive(Serialize)]
struct TodoJson {
    meeting: String,
    title: String,
    started_at: String,
    owner: Option<String>,
    text: String,
    done: bool,
    mine: bool,
}

pub fn todo(all: bool, done: bool, mine: bool, json: bool) -> Result<()> {
    use runola_core::overview::{Overview, Show};
    let (_, library) = open_library()?;
    let overview = Overview::scan(library.root(), None)?;
    let show = match (all, done) {
        (true, _) => Show::All,
        (_, true) => Show::Done,
        _ => Show::Open,
    };
    let mut found = overview.items(show, mine);
    if json {
        let out: Vec<TodoJson> = found
            .iter()
            .map(|at| {
                let entry = &overview.entries[at.entry];
                let item = &entry.items[at.item];
                TodoJson {
                    meeting: entry.id.clone(),
                    title: entry.title.clone(),
                    started_at: entry.started_at.timestamp().to_string(),
                    owner: item.owner.clone(),
                    text: item.text.clone(),
                    done: entry.done[at.item],
                    mine: overview.is_yours(item),
                }
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    if found.is_empty() {
        let what = match show {
            Show::Open if mine => "Nothing open is yours.",
            Show::Open => "No open action items.",
            Show::Done => "Nothing has been ticked off yet.",
            Show::All => "No action items in any meeting's notes yet.",
        };
        println!("{what}");
        return Ok(());
    }
    // Done and open together are listed meeting by meeting.
    if show == Show::All {
        found.sort_by_key(|at| (at.entry, at.item));
    }
    let mut last = None;
    for at in &found {
        let entry = &overview.entries[at.entry];
        if last != Some(at.entry) {
            if last.is_some() {
                println!();
            }
            println!("{} · {}", entry.title, entry.started_at.strftime("%a %-d %b %H:%M"));
            last = Some(at.entry);
        }
        let tick = if entry.done[at.item] { "[x]" } else { "[ ]" };
        println!("  {tick} {}", entry.items[at.item].line());
    }
    Ok(())
}

/// What `show` prints.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Part {
    All,
    Notes,
    Mine,
    Transcript,
}

impl Part {
    pub fn pick(notes: bool, mine: bool, transcript: bool) -> Part {
        match (notes, mine, transcript) {
            (true, _, _) => Part::Notes,
            (_, true, _) => Part::Mine,
            (_, _, true) => Part::Transcript,
            _ => Part::All,
        }
    }
}

#[derive(Serialize)]
struct ShowJson {
    #[serde(flatten)]
    detail: api::Detail,
    transcript: Vec<Line>,
}

#[derive(Serialize)]
struct Line {
    at: String,
    at_ms: u64,
    speaker: String,
    name: String,
    text: String,
}

pub fn show(query: &str, part: Part, json: bool) -> Result<()> {
    let (_, library) = open_library()?;
    let meeting = find(&library, query)?;
    let transcript = meeting.transcript()?;
    if json {
        let lines = transcript.iter().flat_map(|t| &t.segments).map(|s| Line {
            at: api::clock(s.start_ms),
            at_ms: s.start_ms,
            speaker: s.speaker.clone(),
            name: meeting.speaker_name(&s.speaker),
            text: s.text.clone(),
        });
        let out = ShowJson { detail: api::detail_for_person(&meeting)?, transcript: lines.collect() };
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    let id = shell_quote(&meeting.id());
    if part == Part::All {
        println!("# {}\n", meeting.meta.title);
    }
    if matches!(part, Part::All | Part::Notes) {
        match meeting.enhanced()? {
            Some(notes) => println!("{}\n", notes.trim_end()),
            None if part == Part::Notes => println!("No notes yet. Write them with `runola write-up {id}`."),
            None => {}
        }
    }
    if part == Part::Mine {
        let mine = meeting.notes()?;
        println!("{}", if mine.trim().is_empty() { "You took no notes." } else { mine.trim_end() });
    }
    if matches!(part, Part::All | Part::Transcript) {
        match &transcript {
            Some(transcript) => print!("{}", runola_core::notes::render_transcript(&meeting, transcript)),
            None => println!("Not transcribed yet. Run `runola write-up {id}`."),
        }
    }
    if part == Part::All
        && let Some(transcript) = &transcript
    {
        // Who the unnamed voices might be, with the command that names them.
        let guesses = runola_core::speakers::guess_names(&transcript.segments, &meeting.meta.speakers);
        if !guesses.is_empty() {
            println!();
        }
        for (speaker, guess) in guesses {
            println!(
                "{} might be {}: {} said \"{}\"\n  runola speaker {id} {speaker} {}",
                meeting.speaker_name(&speaker),
                guess.name,
                meeting.speaker_name(&guess.said_by),
                guess.line,
                shell_quote(&guess.name)
            );
        }
        if meeting.notes_predate_names() {
            println!("\nThe notes were written before the speakers were named: `runola rewrite-notes {id}`.");
        }
    }
    Ok(())
}

/// The formats `export` writes.
#[derive(Clone, Copy, PartialEq, Eq, Debug, clap::ValueEnum)]
pub enum Format {
    Md,
    Txt,
    Json,
}

#[derive(Serialize)]
struct ExportJson {
    #[serde(flatten)]
    detail: api::Detail,
    #[serde(skip_serializing_if = "Option::is_none")]
    transcript: Option<Vec<Line>>,
}

/// A meeting's notes, and its transcript if asked, in `format`: printed, or written to `output`.
pub fn export(
    query: &str,
    format: Format,
    transcript: bool,
    clean: bool,
    output: Option<&std::path::Path>,
) -> Result<()> {
    if clean && format == Format::Json {
        bail!("--clean writes plain text, so it can't be combined with --format json");
    }
    if clean && transcript {
        bail!("--clean leaves the transcript out, so it can't be combined with --transcript");
    }
    let (_, library) = open_library()?;
    let meeting = find(&library, query)?;
    let out = if clean { recap(&meeting)? } else { exported(&meeting, format, transcript)? };
    match output {
        Some(path) => {
            std::fs::write(path, out).with_context(|| format!("writing {}", path.display()))?;
            eprintln!("Wrote {}", tilde(path));
        }
        // A reader that stops early, such as `head`, is not a failure.
        None => match std::io::stdout().lock().write_all(out.as_bytes()) {
            Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => return Err(e.into()),
            _ => {}
        },
    }
    Ok(())
}

/// The finished notes as a recap to paste: see [`runola_core::export::Export::recap`].
fn recap(meeting: &Meeting) -> Result<String> {
    let export = runola_core::export::Export::of(meeting, false)?;
    let items = meeting.action_items()?;
    let done = runola_core::action_items::done(&items, &meeting.action_marks()?);
    let length = Some(meeting.meta.duration_ms).filter(|ms| *ms > 0);
    export
        .recap(length, &meeting.named(), Some(&done))
        .with_context(|| format!("“{}” has no finished notes yet. `runola write-up` writes them.", meeting.meta.title))
}

fn exported(meeting: &Meeting, format: Format, transcript: bool) -> Result<String> {
    if format == Format::Json {
        let lines = match transcript {
            true => Some(
                meeting
                    .transcript()?
                    .iter()
                    .flat_map(|t| &t.segments)
                    .map(|s| Line {
                        at: api::clock(s.start_ms),
                        at_ms: s.start_ms,
                        speaker: s.speaker.clone(),
                        name: meeting.speaker_name(&s.speaker),
                        text: s.text.clone(),
                    })
                    .collect(),
            ),
            false => None,
        };
        let out = ExportJson { detail: api::detail(meeting)?, transcript: lines };
        return Ok(format!("{}\n", serde_json::to_string_pretty(&out)?));
    }
    let export = runola_core::export::Export::of(meeting, transcript)?;
    Ok(if format == Format::Md { export.markdown() } else { export.text() })
}

// MARK: Importing

/// Makes a meeting from a recording made elsewhere, then writes it up: in the running Runola,
/// so the window shows it, or here. Ctrl-C while the file is read stops, leaving nothing.
pub fn import(file: &std::path::Path, title: Option<String>, template: Option<&str>) -> Result<()> {
    use runola_core::import::{self, Options};
    // A template that doesn't exist is said before the file is read, not after.
    let template = template.map(template_id).transpose()?.flatten();
    let (_, library) = open_library()?;
    listen_for_ctrl_c()?;
    let cancel = runola_core::jobs::Cancel::default();
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut said = None;
    let imported = import::import(
        &library,
        file,
        &Options { title, template },
        &mut |done| {
            if INTERRUPTS.load(Ordering::Relaxed) > 0 {
                cancel.cancel();
            }
            let percent = (done * 100.0) as u8;
            if said != Some(percent) {
                said = Some(percent);
                eprint!("\rReading {name}… {percent}% ");
                std::io::stderr().flush().ok();
            }
        },
        &cancel,
    );
    if said.is_some() {
        eprintln!();
    }
    let meeting = match imported {
        Err(e) if e.is::<runola_core::jobs::Cancelled>() => bail!("stopped; nothing was imported"),
        outcome => outcome?,
    };
    for problem in &meeting.meta.problems {
        eprintln!("warning: {problem}");
    }
    let folder = meeting.id();
    eprintln!("Imported as \"{folder}\".");
    service::changed(&folder);
    // Ctrl-C after the last look at it, as the file was finishing: the meeting is in, and
    // that is where it stops.
    if INTERRUPTS.load(Ordering::Relaxed) > 0 {
        bail!("stopped before writing it up; `runola write-up {}` does that", shell_quote(&folder));
    }
    in_service_or_here(&folder, |meeting, uid| Request::WriteUp { meeting, uid, again: false }, write_up_until_ctrl_c)
}

/// Writes a meeting up here, stopping on Ctrl-C. Ctrl-C is counted rather than left to end
/// the program once [`listen_for_ctrl_c`] is listening. The first interrupt gives the write-up
/// time to stop safely, including finding out what Soniox accepted and deleting it.
fn write_up_until_ctrl_c(config: &Config, meeting: &mut Meeting) -> Result<()> {
    use runola_core::jobs::{Cancel, Cancelled};
    let cancel = Cancel::default();
    let pressed = INTERRUPTS.load(Ordering::Relaxed);
    let finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let carry_on =
        format!("Stopped. What was done is kept: `runola write-up {}` carries on.", shell_quote(&meeting.id()));
    let (stop, done, said) = (cancel.clone(), finished.clone(), carry_on.clone());
    std::thread::spawn(move || {
        while INTERRUPTS.load(Ordering::Relaxed) == pressed {
            if done.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        stop.cancel();
        while INTERRUPTS.load(Ordering::Relaxed) <= pressed + 1 {
            if done.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        eprintln!("\n{said}");
        std::process::exit(130);
    });
    let outcome = {
        let mut shown = Shown::new();
        pipeline::write_up_with(config, meeting, &mut |step| shown.step(step), &cancel)
    };
    finished.store(true, Ordering::Relaxed);
    match outcome {
        Err(e) if e.is::<Cancelled>() => Err(Coded::new(exit::FAILED, carry_on).into()),
        outcome => outcome,
    }
}

// MARK: Writing up

/// Shows how a write-up done here is going: each kind of step on a line of its own, rewritten
/// in place as it moves on.
struct Shown {
    started: Instant,
    left: TimeLeft,
    /// The line as it stands, and which kind of step it is for.
    said: String,
    kind: Option<std::mem::Discriminant<Step>>,
}

impl Shown {
    fn new() -> Self {
        Self { started: Instant::now(), left: TimeLeft::default(), said: String::new(), kind: None }
    }

    fn step(&mut self, step: Step) {
        let now = self.started.elapsed().as_secs_f64();
        if let Step::Transcribing(Progress::Done(done)) = step {
            self.left.observe(now, done.into());
        }
        let line = step.sentence(self.left.left(now));
        if line == self.said {
            return;
        }
        let kind = Some(std::mem::discriminant(&step));
        if self.kind.is_some() && self.kind != kind {
            eprintln!();
        } else {
            eprint!("\r{:width$}\r", "", width = self.said.chars().count());
        }
        eprint!("{line}");
        std::io::stderr().flush().ok();
        (self.said, self.kind) = (line, kind);
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        if self.kind.is_some() {
            eprintln!();
        }
    }
}

/// Asks the running Runola to do it, so the window shows it, and waits; with no Runola
/// running, does it here.
fn in_service_or_here(
    query: &str,
    request: impl FnOnce(String, String) -> Request,
    here: impl FnOnce(&Config, &mut Meeting) -> Result<()>,
) -> Result<()> {
    let (config, library) = open_library()?;
    let mut meeting = find(&library, query)?;
    if crate::service::status().is_some() {
        listen_for_ctrl_c()?;
        let folder = meeting.id();
        let uid = meeting.uid();
        if service::call(&request(folder.clone(), uid))?.started {
            eprintln!("Runola is on it. Ctrl-C stops waiting.");
            wait_for(&folder, INTERRUPTS.load(Ordering::Relaxed))?;
        }
        return show(&folder, Part::All, false);
    }
    here(&config, &mut meeting)?;
    show(&meeting.id(), Part::All, false)
}

/// The template `--template` names, by id: `None` for `default`, which follows the settings.
fn template_id(wanted: &str) -> Result<Option<String>> {
    use runola_core::notes::templates;
    if wanted == "default" {
        return Ok(None);
    }
    let found = templates::find(wanted, templates::dir().as_deref()).with_context(|| {
        let known: Vec<String> = templates::all(templates::dir().as_deref()).into_iter().map(|t| t.id).collect();
        format!("there is no notes template \"{wanted}\"; there are {}", known.join(", "))
    })?;
    Ok(Some(found.id))
}

/// Keeps `--template` with the meeting. Says whether it has notes already.
fn choose_template(query: &str, template: Option<&str>) -> Result<bool> {
    let (_, library) = open_library()?;
    let mut meeting = find(&library, query)?;
    if let Some(wanted) = template {
        let id = template_id(wanted)?;
        let _claim = meeting.claim()?;
        meeting.reload()?;
        meeting.set_template(id.as_deref())?;
    }
    Ok(meeting.enhanced()?.is_some())
}

pub fn write_up(query: &str, again: bool, template: Option<&str>) -> Result<()> {
    if choose_template(query, template)? && template.is_some() && !again {
        return rewrite_notes(query, None);
    }
    in_service_or_here(
        query,
        |meeting, uid| Request::WriteUp { meeting, uid, again },
        |config, meeting| {
            let mut shown = Shown::new();
            let mut progress = |step| shown.step(step);
            match again {
                // Held from clearing it to the end, so no one else starts on it in between.
                true => pipeline::write_up_again(config, meeting, &mut progress, &runola_core::jobs::Cancel::never()),
                false => pipeline::write_up(config, meeting, &mut progress),
            }
        },
    )
}

pub fn rewrite_notes(query: &str, template: Option<&str>) -> Result<()> {
    choose_template(query, template)?;
    in_service_or_here(
        query,
        |meeting, uid| Request::RewriteNotes { meeting, uid },
        |config, meeting| {
            let mut shown = Shown::new();
            pipeline::write_notes(config, meeting, &mut |step| shown.step(step))
        },
    )
}

pub fn transcribe(query: &str) -> Result<()> {
    let (config, library) = open_library()?;
    let mut meeting = find(&library, query)?;
    let started = Instant::now();
    let mut shown = Shown::new();
    pipeline::transcribe_and_save(&config, &mut meeting, &mut |step| shown.step(step))?;
    drop(shown);
    service::changed(&meeting.id());
    let transcript = meeting
        .transcript()?
        .unwrap_or_else(|| runola_core::stt::Transcript { engine: String::new(), segments: vec![] });
    eprintln!("{} lines in {:.0}s", transcript.segments.len(), started.elapsed().as_secs_f32());
    print!("{}", runola_core::notes::render_transcript(&meeting, &transcript));
    Ok(())
}

// MARK: Changing

pub fn speaker(query: &str, id: &str, name: &str) -> Result<()> {
    let (_, library) = open_library()?;
    let mut meeting = find(&library, query)?;
    let (uid, folder) = (meeting.uid(), meeting.id());
    let known = meeting.transcript()?.is_some_and(|t| t.segments.iter().any(|s| s.speaker == id));
    if !known {
        bail!(
            "{} has no speaker \"{id}\"; `runola show {}` lists them",
            meeting.meta.title,
            shell_quote(&meeting.id())
        );
    }
    if meeting.reload().is_err() || meeting.id() != folder || meeting.uid() != uid {
        bail!("the meeting changed while you were deciding; nothing was changed");
    }
    meeting.rename_speaker(id, name)?;
    service::changed(&meeting.id());
    println!("{id} is now {}", meeting.speaker_name(id));
    if meeting.notes_predate_names() {
        println!("The notes still use the old name: `runola rewrite-notes {}`.", shell_quote(&meeting.id()));
    }
    Ok(())
}

pub fn title(query: &str, title: &str) -> Result<()> {
    let (_, library) = open_library()?;
    let mut meeting = find(&library, query)?;
    if service::status().is_some() {
        let (folder, uid) = (meeting.id(), meeting.uid());
        let reply = service::call(&Request::SetTitle { meeting: folder, uid, title: title.to_string() })?;
        println!("{}", reply.meeting.unwrap_or_default());
        return Ok(());
    }
    let uid = meeting.uid();
    let folder = meeting.id();
    let claim = meeting.claim()?;
    if meeting.reload().is_err() || meeting.id() != folder || meeting.uid() != uid {
        bail!("the meeting changed while you were deciding; nothing was changed");
    }
    meeting.retitle_claimed(title, &claim)?;
    println!("{}", meeting.id());
    Ok(())
}

pub fn hide(query: &str, keep: bool) -> Result<()> {
    let (_, library) = open_library()?;
    let mut meeting = find(&library, query)?;
    let (uid, folder) = (meeting.uid(), meeting.id());
    if meeting.reload().is_err() || meeting.id() != folder || meeting.uid() != uid {
        bail!("the meeting changed while you were deciding; nothing was changed");
    }
    meeting.set_keep_from_assistants(keep)?;
    service::changed(&meeting.id());
    println!(
        "{} {}",
        meeting.meta.title,
        if keep { "is kept from assistants" } else { "can be seen by assistants again" }
    );
    Ok(())
}

pub fn keep(query: &str, keep: bool) -> Result<()> {
    let (_, library) = open_library()?;
    let mut meeting = find(&library, query)?;
    let (uid, folder) = (meeting.uid(), meeting.id());
    let claim = meeting.claim().with_context(|| {
        format!(
            "\"{}\" is being recorded or written up, so its recording can't be kept differently yet",
            meeting.meta.title
        )
    })?;
    meeting.reload()?;
    if meeting.id() != folder || meeting.uid() != uid {
        bail!("the meeting changed while you were deciding; nothing was changed");
    }
    if keep && meeting.meta.audio_removed.is_some() {
        bail!("the recording of \"{}\" is already gone, so it can't be kept", meeting.meta.title);
    }
    meeting.set_keep_audio(keep, &claim)?;
    drop(claim);
    service::changed(&meeting.id());
    println!(
        "{} {}",
        meeting.meta.title,
        if keep { "keeps its recording" } else { "lets its recording follow the recording setting again" }
    );
    Ok(())
}

#[derive(Serialize)]
struct TrashJson {
    moved: bool,
    id: String,
    folder: String,
    title: String,
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    in_trash: Option<String>,
}

/// What the control socket told us about a running Runola.
enum RunningService {
    /// The socket doesn't exist, or connecting to it was refused.
    NotRunning,
    /// A Runola answered its status.
    Running,
    /// Something answered, but not in a way this version understands.
    Unclear(String),
}

/// Whether anything is running on the control socket. Only a connection that isn't there or is
/// refused means nothing is running; a timeout, an error or an unrecognised answer is not safe to
/// act alone on.
fn running_service() -> RunningService {
    use runola_core::control::CallError;
    match runola_core::control::call(&Request::Status) {
        Err(CallError::NotRunning) => RunningService::NotRunning,
        // A Runola that couldn't bind its socket keeps its window, and may have this meeting
        // open with notes not yet saved. With no way to ask, moving it is not safe.
        Err(CallError::NoEndpoint) => RunningService::Unclear(
            "Runola can't be asked whether this meeting is in use, because the path to its control socket is too long; nothing was moved".into(),
        ),
        Err(CallError::Failed(e)) => {
            RunningService::Unclear(format!("Runola is running but didn't answer ({e}); nothing was moved"))
        }
        Ok(reply) if !reply.ok => RunningService::Unclear(format!(
            "Runola is running but didn't answer ({}); nothing was moved",
            reply.error.unwrap_or_else(|| "it refused the status check".into())
        )),
        Ok(reply) => match reply.status {
            Some(_) => RunningService::Running,
            None => RunningService::Unclear("Runola is running but didn't answer clearly; nothing was moved".into()),
        },
    }
}

fn print_moved(
    id: String,
    folder: String,
    title: String,
    dir: &std::path::Path,
    in_trash: Option<String>,
    json: bool,
) -> Result<()> {
    if json {
        let out = TrashJson { moved: true, id, folder, title, path: dir.display().to_string(), in_trash };
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!("Moved \"{title}\" to the trash.");
    }
    Ok(())
}

pub fn trash(query: &str, yes: bool, json: bool) -> Result<()> {
    let (_, library) = open_library()?;
    let mut meeting = find(&library, query)?;
    let (id, folder, title) = (meeting.uid(), meeting.id(), meeting.meta.title.clone());
    if std::fs::symlink_metadata(meeting.dir()).is_ok_and(|meta| meta.file_type().is_symlink()) {
        bail!("\"{title}\" is a link, not a folder in the library, so it wasn't moved");
    }
    if !yes {
        if !term::interactive() {
            bail!("nothing was moved: add --yes to move \"{title}\" to the trash without being asked");
        }
        let question = format!("Move \"{title}\" to the trash? You can still put it back from the Trash.");
        if !term::confirm(&question, false)? {
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "moved": false,
                        "message": "Nothing was moved.",
                    }))?
                );
            } else {
                println!("Nothing was moved.");
            }
            return Ok(());
        }
    }

    // If any Runola is answering on the control socket (with or without a window), it owns the
    // move: it knows what is being edited, recorded, played, written up or left unsaved, and it
    // holds the meeting under its claim while the folder moves.
    match running_service() {
        RunningService::Unclear(why) => return Err(runola_core::store::Busy(why).into()),
        RunningService::Running => {
            use runola_core::control::CallError;
            let reply = match runola_core::control::call(&Request::Trash { meeting: folder.clone(), uid: id.clone() }) {
                Ok(reply) => reply,
                // The request may have arrived and been carried out before the answer was lost.
                Err(CallError::Failed(_)) => {
                    return Err(runola_core::store::Busy(
                        "Runola didn't answer in time; check whether the meeting was moved".into(),
                    )
                    .into());
                }
                Err(CallError::NotRunning | CallError::NoEndpoint) => {
                    return Err(runola_core::store::Busy(
                        "Runola is running but didn't answer; nothing was moved".into(),
                    )
                    .into());
                }
            };
            if !reply.ok {
                let why = reply.error.unwrap_or_else(|| "Runola refused".into());
                if why == runola_core::control::NO_ANSWER {
                    return Err(runola_core::store::Busy(
                        "Runola didn't answer in time; check whether the meeting was moved".into(),
                    )
                    .into());
                }
                return Err(runola_core::store::Busy(format!("\"{title}\" can't be moved to the trash: {why}")).into());
            }
            if reply.meeting.as_deref() != Some(folder.as_str()) {
                return Err(runola_core::store::Busy(format!(
                    "Runola didn't answer clearly about \"{title}\"; check whether the meeting was moved"
                ))
                .into());
            }
            let dir = std::fs::canonicalize(meeting.dir()).unwrap_or_else(|_| meeting.dir().to_path_buf());
            return print_moved(id, folder, title, &dir, None, json);
        }
        RunningService::NotRunning => {}
    }

    let claim = meeting
        .claim()
        .with_context(|| format!("\"{title}\" is being recorded or written up, so it can't be moved to the trash"))?;
    if !claim.is_cross_process() {
        bail!(
            "Runola can't lock \"{title}\" against other Runolas (its runtime lock folder isn't usable), so it wasn't moved to the trash"
        );
    }
    if meeting.reload().is_err() || meeting.id() != folder || meeting.uid() != id {
        bail!("the meeting changed while you were deciding; nothing was moved");
    }
    if std::fs::symlink_metadata(meeting.dir()).is_ok_and(|meta| meta.file_type().is_symlink()) {
        bail!("\"{title}\" is a link, not a folder in the library, so it wasn't moved");
    }
    let dir = std::fs::canonicalize(meeting.dir()).context("finding the meeting's folder")?;
    let moved = runola_core::trash::to_trash(&dir).context("moving the meeting to the trash");
    drop(claim);
    let in_trash = moved?;
    crate::service::changed(&folder);
    print_moved(id, folder, title, &dir, in_trash.map(|path| path.display().to_string()), json)
}

pub fn open(query: &str) -> Result<()> {
    let (_, library) = open_library()?;
    let meeting = find(&library, query)?;
    service::ensure()?;
    service::call(&Request::Show { meeting: Some(meeting.id()) })?;
    Ok(())
}

// MARK: Devices

#[derive(Serialize)]
struct MicrophoneJson {
    id: Option<String>,
    name: String,
    chosen: bool,
}

pub fn microphones(json: bool) -> Result<()> {
    let config = Config::load()?;
    let chosen = config.capture.microphone.as_deref();
    let mut all = vec![MicrophoneJson { id: None, name: "System default".into(), chosen: chosen.is_none() }];
    for microphone in runola_core::capture::microphones()? {
        all.push(MicrophoneJson {
            chosen: chosen == Some(microphone.id.as_str()),
            id: Some(microphone.id),
            name: microphone.name,
        });
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&all)?);
        return Ok(());
    }
    for m in all {
        println!("{} {}    {}", if m.chosen { "*" } else { " " }, m.name, m.id.unwrap_or_default());
    }
    Ok(())
}

pub fn watch() -> Result<()> {
    listen_for_ctrl_c()?;
    let (tx, rx) = mpsc::channel();
    let watcher = Watcher::start(move |event| {
        let _ = tx.send(event);
    })?;
    eprintln!("Watching for apps using the microphone. Press Ctrl-C to stop.");
    let mut detector = MeetingDetector::default();
    while INTERRUPTS.load(Ordering::Relaxed) == 0 {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_up_stopped_in_the_window_returns_a_nonzero_exit_code() {
        let outcome = wait_for_status("meeting", usize::MAX, || {
            Some(runola_core::control::Status { stopped: vec!["meeting".into()], ..Default::default() })
        });
        let error = outcome.unwrap_err().downcast::<Coded>().unwrap();
        assert_eq!(error.code, exit::FAILED);
        assert!(error.message.contains("stopped in the Runola window"));
    }

    #[test]
    fn a_meeting_exports_in_each_format() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut m = library.create("Pricing call", "2026-11-10T14:00:00[UTC]".parse().unwrap()).unwrap();
        m.set_enhanced("## Pricing\n- **$12** a seat", "model").unwrap();
        let said = runola_core::stt::Segment {
            speaker: "s1".into(),
            start_ms: 42_000,
            end_ms: 43_000,
            text: "Twelve.".into(),
        };
        m.set_transcript(&runola_core::stt::Transcript { engine: "test".into(), segments: vec![said] }).unwrap();
        m.rename_speaker("s1", "Priya").unwrap();

        let md = exported(&m, Format::Md, false).unwrap();
        assert!(md.starts_with("# Pricing call\n\nTue 10 Nov 2026 · 14:00\n\n## Pricing\n- **$12** a seat"), "{md}");
        assert!(!md.contains("Transcript"));
        assert!(exported(&m, Format::Md, true).unwrap().ends_with("**[00:42] Priya:** Twelve.\n"));
        let txt = exported(&m, Format::Txt, true).unwrap();
        assert!(txt.contains("- $12 a seat") && txt.ends_with("[00:42] Priya: Twelve.\n"), "{txt}");
        let json: serde_json::Value = serde_json::from_str(&exported(&m, Format::Json, true).unwrap()).unwrap();
        assert_eq!(json["title"], "Pricing call");
        assert_eq!(json["transcript"][0]["name"], "Priya");
        let json: serde_json::Value = serde_json::from_str(&exported(&m, Format::Json, false).unwrap()).unwrap();
        assert!(json.get("transcript").is_none());
    }

    #[test]
    fn since_takes_spans_and_dates() {
        let now: ZonedDateTime = "2026-11-12T12:00:00[UTC]".parse().unwrap();
        assert_eq!(since("7d", &now).unwrap(), "2026-11-05T12:00:00Z".parse().unwrap());
        assert_eq!(since("2w", &now).unwrap(), "2026-10-29T12:00:00Z".parse().unwrap());
        assert_eq!(since("24h", &now).unwrap(), "2026-11-11T12:00:00Z".parse().unwrap());
        assert_eq!(since("2026-11-01", &now).unwrap(), "2026-11-01T00:00:00Z".parse().unwrap());
        assert!(since("last tuesday", &now).is_err());
        assert!(since("99999999d", &now).is_err(), "too far back is an error, not a crash");
    }
}
