//! The window's state: the meetings, which one is open, and what is being recorded.
//!
//! With an [`Engine`] the meetings are the real library and recording is real. Without one
//! (headless scenes) the same state runs on made-up meetings and a stand-in for the engines.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use rune::TextEdit;

use crate::doc::Doc;
use runola_core::pipeline::Step;
use runola_core::speakers::{self, Guess};
use runola_core::stt::{Progress, Segment, YOU};
use runola_core::time_left::TimeLeft;

use crate::engine::{Engine, Update};
use crate::search::{self, Pending, Results, Surface, Worker};
use crate::ui::theme::{CARD_MIN_WIDTH, GUTTER};
use crate::unsaved::{self, Unsaved};
pub use runola_core::search::Snippet;
use runola_core::search::{Needle, Place};
use runola_core::store::{NotesChange, NotesFile, NotesMeetingGone, NotesPublished, NotesWritten};

/// Who said a line: you (the microphone), or one of the voices on the call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Voice {
    You,
    Other(usize),
}

impl Voice {
    /// The voice a transcript speaker id stands for: `s1` is the first voice besides you.
    pub fn of(speaker: &str) -> Voice {
        match speaker.strip_prefix('s').and_then(|n| n.parse::<usize>().ok()) {
            Some(n) if n > 0 => Voice::Other(n - 1),
            _ => Voice::You,
        }
    }

    /// The speaker id the transcript and `meeting.json` use for this voice.
    pub fn id(self) -> String {
        match self {
            Voice::You => YOU.to_string(),
            Voice::Other(i) => format!("s{}", i + 1),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Turn {
    /// Seconds into the meeting.
    pub at: u32,
    pub voice: Voice,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Recording,
    /// Audio is being turned into a transcript.
    Transcribing,
    /// The transcript is being turned into notes.
    Writing,
    Done,
    /// There is audio but no notes yet, and nothing is working on it: the recording was cut
    /// short, or writing it up failed.
    Unfinished,
}

#[derive(Clone, Debug)]
pub struct Meeting {
    /// The meeting's folder name, which changes when it is renamed, and its id, which doesn't.
    pub id: String,
    pub uid: String,
    pub title: String,
    /// The sidebar section it falls under: "Today", "Yesterday", …
    pub day: &'static str,
    /// When it started, as the sidebar shows it: "14:00", "Thu".
    pub when: String,
    /// The full date for the card, in [`DATE_FORMAT`]: "Tue 10 Nov · 14:00".
    pub date: String,
    pub minutes: u32,
    /// How long the recording runs, for the player.
    pub seconds: u32,
    pub stage: Stage,
    /// The recording stopped without being told to.
    pub interrupted: bool,
    /// The voices on the call besides you, in the order they first spoke. Empty until named.
    pub others: Vec<String>,
    /// Whether the microphone track is its own speaker, as on a call.
    pub has_you: bool,
    /// The transcript as it was saved, with when each line ends, for guessing names from.
    pub said: Vec<Segment>,
    /// Who the transcript suggests each unnamed voice in `others` is, by the same index.
    pub guesses: Vec<Option<Guess>>,
    /// Speakers were named after the finished notes were written, so the notes don't use the names.
    pub names_changed: bool,
    /// The finished notes are being written again. They stay on screen meanwhile.
    pub rewriting: bool,
    pub notes: String,
    /// The finished notes, and the Markdown they were read from.
    pub doc: Doc,
    pub markdown: String,
    pub transcript: Vec<Turn>,
    /// What transcribed it and wrote the notes, for the provenance chips.
    pub heard_by: Option<String>,
    pub written_by: Option<String>,
    /// The finished notes haven't been opened yet.
    pub unread: bool,
    /// Why writing it up last failed.
    pub problem: Option<String>,
    pub write_up_stopped: bool,
    pub replacing_write_up: bool,
    pub stopping_write_up: bool,
    /// It has a transcript on disk, so a failed write-up failed at the notes.
    pub transcribed: bool,
    /// This write-up transcribes on this computer, whatever Settings choose.
    pub here_once: bool,
    /// What went wrong while it was recorded, such as a track that couldn't be read back.
    pub recording_problems: Vec<String>,
    /// How far the local engine's models have downloaded, in percent, while they are being fetched.
    pub downloading: Option<u8>,
    /// What writing it up is doing now, as the pipeline last said, while it is under way.
    pub step: Option<Step>,
    /// How long transcribing has left, from how fast it has gone.
    pub time_left: TimeLeft,
    /// Where it lives on disk. `None` for made-up meetings.
    pub dir: Option<PathBuf>,
    /// Whether notes and transcript have been read from disk yet.
    pub loaded: bool,
    /// Kept from assistants: they can't see it at all.
    pub kept: bool,
    /// Its recording is kept however long Settings says recordings stay.
    pub keep_audio: bool,
    /// The kind of meeting its notes are written for, by template id; `None` follows Settings.
    pub template: Option<String>,
    /// The finished notes were changed by hand since they were written.
    pub edited: bool,
    /// The name of the file it was imported from, for one not recorded here.
    pub imported: Option<String>,
    /// The recording was deleted, after this many days, keeping the transcript and notes.
    pub audio_removed: Option<u32>,
    /// The names given to its voices, by speaker id, as `meeting.json` has them: your own voice
    /// too, which the notes may name as an owner.
    pub speakers: std::collections::BTreeMap<String, String>,
}

/// "PR" for Priya Raman: the first letters of the first and last words.
pub fn initials(name: &str) -> String {
    let mut words = name.split_whitespace();
    let first = words.next().and_then(|w| w.chars().next());
    let last = words.last().and_then(|w| w.chars().next());
    first.into_iter().chain(last).flat_map(char::to_uppercase).collect()
}

impl Meeting {
    /// Whether there is a recording to play.
    pub fn playable(&self) -> bool {
        self.seconds > 0 && self.audio_removed.is_none()
    }

    pub fn voice_name(&self, voice: Voice) -> String {
        match voice {
            Voice::You => "Me".to_string(),
            Voice::Other(i) => match self.others.get(i) {
                Some(name) if !name.is_empty() => name.clone(),
                _ => format!("Speaker {}", i + 1),
            },
        }
    }

    /// "PR" for Priya Raman, "S3" for a voice nobody has named yet.
    pub fn voice_initials(&self, voice: Voice) -> String {
        match voice {
            Voice::You => "M".to_string(),
            Voice::Other(i) => match self.others.get(i) {
                Some(name) if !name.is_empty() => initials(name),
                _ => format!("S{}", i + 1),
            },
        }
    }

    /// The name the transcript suggests for a voice nobody has named yet.
    pub fn guess(&self, voice: Voice) -> Option<&Guess> {
        let Voice::Other(i) = voice else { return None };
        self.guesses.get(i)?.as_ref().filter(|_| !self.is_named(voice))
    }

    /// Works out the guesses afresh, leaving out the voices and the names already given.
    pub fn guess_names(&mut self) {
        let named = (0..self.others.len())
            .filter(|i| !self.others[*i].is_empty())
            .map(|i| (Voice::Other(i).id(), self.others[i].clone()))
            .collect();
        let mut found = speakers::guess_names(&self.said, &named);
        self.guesses = (0..self.others.len()).map(|i| found.remove(&Voice::Other(i).id())).collect();
    }

    /// Who said the line a guess came from, as the window names them.
    pub fn said_by(&self, guess: &Guess) -> String {
        self.voice_name(Voice::of(&guess.said_by))
    }

    pub fn is_named(&self, voice: Voice) -> bool {
        match voice {
            Voice::You => true,
            Voice::Other(i) => self.others.get(i).is_some_and(|name| !name.is_empty()),
        }
    }

    /// Everyone who spoke, you first.
    pub fn voices(&self) -> Vec<Voice> {
        self.has_you.then_some(Voice::You).into_iter().chain((0..self.others.len()).map(Voice::Other)).collect()
    }

    /// Reads the finished notes from their Markdown, keeping only the times inside the meeting.
    pub fn read_doc(&mut self) {
        self.doc = crate::doc::parse(&self.markdown, self.length_ms());
    }

    /// How long the meeting is, in milliseconds, as far as the times its notes cite can go;
    /// `None` when that isn't known.
    pub fn length_ms(&self) -> Option<u64> {
        let end = self.transcript.last().map_or(0, |t| t.at).max(self.seconds);
        (end > 0).then_some(end as u64 * 1000)
    }

    /// The line of the transcript said at `ms` into the meeting: the last one started by then,
    /// or the first, before anyone has spoken. `None` only without a transcript.
    pub fn turn_at(&self, ms: u64) -> Option<usize> {
        if self.transcript.is_empty() {
            return None;
        }
        Some(self.transcript.partition_point(|t| t.at as u64 * 1000 <= ms).saturating_sub(1))
    }

    pub fn working(&self) -> bool {
        self.rewriting || matches!(self.stage, Stage::Transcribing | Stage::Writing)
    }

    /// The meeting as a document to copy or save, with what was said if `transcript`.
    pub fn export(&self, transcript: bool) -> runola_core::export::Export {
        let line = |t: &Turn| runola_core::export::Line {
            at_ms: t.at as u64 * 1000,
            name: self.voice_name(t.voice),
            text: t.text.clone(),
        };
        runola_core::export::Export {
            title: self.title.clone(),
            date: self.date.clone(),
            minutes: self.minutes as u64,
            notes: self.markdown.clone(),
            mine: self.notes.clone(),
            transcript: transcript.then(|| self.transcript.iter().map(line).collect()),
        }
    }
}

/// Why a meeting has no notes when another Runola got to it first.
pub const WRITTEN_ELSEWHERE: &str = "Another Runola (the command line, or an assistant) is writing it up.";
/// Why a meeting has no notes when neither track heard anything.
pub const SILENT: &str = "Nothing was recorded: the microphone and the system audio were both silent.";

/// How the meeting page writes a meeting's date, wherever it comes from.
pub const DATE_FORMAT: &str = "%a %-d %b · %H:%M";

/// A panel beside the card, which a narrow window can squeeze out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Sidebar,
    Transcript,
}

/// A meeting just moved to the trash, kept until the toast offering to undo that goes.
pub struct InTrash {
    pub meeting: Meeting,
    /// Where it was in the list, and whether it was open.
    pub at: usize,
    pub open: bool,
    /// Where the engine put it. `None` for made-up meetings.
    pub trashed: Option<crate::engine::Trashed>,
}

/// Waits for a pause in typing before searching again.
#[derive(Default)]
pub struct Typing(Option<(String, f64)>);

impl Typing {
    /// How long typing has to pause, in seconds.
    const PAUSE: f64 = 0.1;

    /// Whether to search for `text` now, at `clock`, having last searched for `before`, or else
    /// when to look again. A first search and clearing are at once; typing waits for a pause.
    pub fn due(&mut self, text: &str, before: Option<&str>, clock: f64) -> Result<(), f64> {
        let typing = before.is_some_and(|before| before != text) && !text.is_empty();
        if !typing {
            self.0 = None;
            return Ok(());
        }
        let since = match &self.0 {
            Some((seen, since)) if seen == text => *since,
            _ => {
                self.0 = Some((text.to_owned(), clock));
                clock
            }
        };
        let due = since + Self::PAUSE;
        if clock >= due { Ok(()) } else { Err(due) }
    }
}

/// Where a search matched in a meeting, and the words around it.
#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub place: Place,
    /// None for the title, which is shown whole.
    pub snippet: Option<Snippet>,
    /// The transcript line, by position, for a match in what was said.
    pub line: Option<usize>,
    pub at_seconds: Option<u32>,
    pub people: Option<String>,
}

pub fn people_label(has_you: bool, others: usize, first: Option<&str>) -> String {
    if has_you
        && others == 1
        && let Some(name) = first.filter(|name| !name.is_empty())
    {
        return name.to_string();
    }
    match others + usize::from(has_you) {
        0 | 1 => String::new(),
        n => format!("{n} people"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum NotesTab {
    #[default]
    Notes,
    Mine,
}

/// A voice being named, and where: in the row of people, or on one line of the transcript.
pub struct Renaming {
    pub voice: usize,
    pub edit: TextEdit,
    /// Which transcript line, by position, the name was clicked on, or `None` for the row of people.
    pub line: Option<usize>,
}

impl Renaming {
    /// Starts naming a voice, filled in with its name, or with what the transcript suggests.
    pub fn start(m: &Meeting, voice: usize, line: Option<usize>) -> Renaming {
        let current = m.others.get(voice).cloned().unwrap_or_default();
        let filled = match m.guess(Voice::Other(voice)) {
            Some(guess) if current.is_empty() => guess.name.clone(),
            _ => current,
        };
        let mut edit = TextEdit::new(filled);
        edit.focused = true;
        Renaming { voice, edit, line }
    }
}

/// The finished notes of a meeting being edited, as Markdown.
pub struct NotesEdit {
    pub id: String,
    pub edit: TextEdit,
    /// The text last saved, and the notes as they were before editing began.
    pub saved: String,
    pub before: String,
    pub was_edited: bool,
}

/// A recording in progress.
pub struct Live {
    /// The meeting being recorded.
    pub id: String,
    /// Seconds already recorded when the clock was last read, and the frame clock then.
    pub base: f64,
    pub since: f64,
    /// Input levels, 0 to 1: your microphone, and everyone else.
    pub mic: f32,
    pub system: f32,
    /// What each side has sounded like for the last minute.
    pub heard: crate::heard::Heard,
    /// The app whose call this is, when detection found one.
    pub source: Option<String>,
    /// Things going wrong while it records, such as a microphone that isn't there.
    pub problems: Vec<String>,
    pub alerts: crate::recording_alerts::RecordingAlerts,
    /// The call this recording was started for has ended: offer to stop.
    pub call_ended: bool,
    /// An assistant that started it, which the window says.
    pub started_by: Option<String>,
    /// The rough transcript, when it is turned on in Settings.
    pub rough: Option<Rough>,
    /// While the rough transcript is scrolled up from its bottom: how many lines it had then, so
    /// newer ones can be pointed out.
    pub rough_away: Option<usize>,
}

/// A rough transcript heard while the call is on. It lives only here, in memory, and goes when
/// the recording stops: the full transcript made after the call replaces it, and the notes are
/// written from that one, never from this.
#[derive(Debug, Clone, PartialEq)]
pub struct Rough {
    pub state: RoughState,
    /// In the order they were said.
    pub lines: Vec<RoughLine>,
    /// Changes whenever the rest does, so it is only copied again when it has.
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq)]
// A build without the on-device engine only shows these in scenes.
#[cfg_attr(not(feature = "local"), allow(dead_code))]
pub enum RoughState {
    /// The models are being downloaded: how far, in percent, once known.
    GettingModels(Option<u8>),
    Starting,
    Listening,
    /// It stopped; the recording goes on.
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RoughKind {
    /// Said into your microphone.
    Me,
    /// Heard from the computer.
    Others,
    /// Audio skipped to keep up.
    Skipped,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RoughLine {
    /// Stays the line's while others are put in around it.
    pub id: u64,
    pub kind: RoughKind,
    /// Seconds into the recording that it starts and ends.
    pub at: u32,
    pub until: u32,
    pub text: String,
}

/// Downloading the models the rough transcript needs, from Settings.
#[derive(Debug, Clone, Default, PartialEq)]
// A build without the on-device engine never downloads them.
#[cfg_attr(not(feature = "local"), allow(dead_code))]
pub enum ModelFetch {
    #[default]
    Idle,
    /// How far, in percent, once known.
    Fetching(Option<u8>),
    Done,
    Failed(String),
}

/// The speeds a recording can be played at, in the order the speed button goes through them.
pub const SPEEDS: [f64; 4] = [1.0, 1.25, 1.5, 2.0];

/// The one of [`SPEEDS`] closest to `speed`, as read from settings that may say anything.
pub fn nearest_speed(speed: f64) -> f64 {
    SPEEDS.into_iter().min_by(|a, b| (a - speed).abs().total_cmp(&(b - speed).abs())).unwrap_or(1.0)
}

pub fn next_speed(speed: f64) -> f64 {
    let at = SPEEDS.iter().position(|s| *s == nearest_speed(speed)).unwrap_or(0);
    SPEEDS[(at + 1) % SPEEDS.len()]
}

/// "1×", "1.25×".
pub fn speed_label(speed: f64) -> String {
    format!("{}×", (speed * 100.0).round() / 100.0)
}

/// Where a skip of `by` seconds from `position` lands, inside a recording `length` long.
pub fn skip_to(position: f64, by: f64, length: f64) -> f64 {
    (position + by).clamp(0.0, length.max(0.0))
}

/// Within this long of a turn's start, going back goes to the turn before, as a music player's
/// back button does.
const BACK_TO_PREVIOUS: f64 = 1.5;

/// Where the next turn starts, or the one being played (or the one before it, just after it
/// starts), given where turns start in whole seconds, in order. Turns that start in the same
/// second count as one, or going back would stay where it is.
pub fn turn_start(starts: &[u32], position: f64, forward: bool) -> Option<f64> {
    let current = starts.partition_point(|at| *at as f64 <= position);
    if forward {
        return starts.get(current).map(|at| *at as f64);
    }
    let this = starts[current.checked_sub(1)?];
    if position - this as f64 > BACK_TO_PREVIOUS {
        return Some(this as f64);
    }
    let before = starts.iter().rev().find(|at| **at < this).unwrap_or(&this);
    Some(*before as f64)
}

/// How the transcript goes to the line being played: gliding there when you ask with the
/// mouse, jumping there when you move with the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reveal {
    Glide,
    Jump,
}

/// A recording being played back.
pub struct Playback {
    /// The meeting being played.
    pub id: String,
    /// Seconds in.
    pub position: f64,
    pub playing: bool,
}

/// A moment a point of the notes, a search or an answer was followed to: its line of the
/// transcript is lit until `until`, then fades.
pub struct Cited {
    pub id: String,
    /// The line, by its place in the transcript.
    pub line: usize,
    /// On the frame clock.
    pub until: f64,
    pub fading: bool,
}

/// What the card shows: a meeting (or nothing), or one of the pages across the library.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Meetings,
    ActionItems,
    People,
    /// One person's page, by [`runola_core::people::Person::key`].
    Person(String),
    /// Notes that couldn't be saved and whose meeting isn't in the library, by uid.
    Unsaved(String),
}

/// The pages of the settings sheet, down its sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Recording,
    Transcription,
    Notes,
    Assistants,
    CommandLine,
    Updates,
    Experimental,
}

impl Page {
    pub const ALL: [Page; 7] = [
        Page::Recording,
        Page::Transcription,
        Page::Notes,
        Page::Assistants,
        Page::CommandLine,
        Page::Updates,
        Page::Experimental,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Page::Recording => "Recording",
            Page::Transcription => "Transcription",
            Page::Notes => "Notes",
            Page::Assistants => "Assistants",
            Page::CommandLine => "Command line",
            Page::Updates => "Updates",
            Page::Experimental => "Experimental",
        }
    }
}

/// Where Runola stands with one assistant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    Off,
    /// Being connected, or disconnected, right now.
    Working {
        connecting: bool,
    },
    On,
    /// Set up by hand, outside Runola, which therefore leaves it alone.
    ByHandDone,
    /// Its settings file wouldn't be edited safely, so this is to be pasted in by hand.
    ByHand {
        file: String,
        snippet: String,
        why: String,
    },
    Failed(String),
}

/// An assistant on this computer, or one Runola connected that has since gone.
#[derive(Clone, Debug)]
pub struct ClientRow {
    pub client: runola_cli::clients::Client,
    pub found: bool,
    pub link: Link,
}

/// The settings sheet's fields. Recording, transcription and notes are kept as typed and saved
/// on Done; the assistants and command line pages act as you click, as their buttons say.
pub struct SettingsDraft {
    pub page: Page,
    /// Whether assistants may use Runola, and what they may do.
    pub assistants: bool,
    pub access: std::collections::BTreeSet<runola_core::assistants::Access>,
    pub clients: Vec<ClientRow>,
    /// Whether the setup for an assistant Runola doesn't know is showing.
    pub other: bool,
    /// The last few things assistants did, as (what, when).
    pub activity: Vec<(String, String)>,
    /// Start at login with no window.
    pub autostart: bool,
    /// `runola` on the PATH, when Runola can be the one to put it there; `None` when something
    /// else (the installer) already did.
    pub cli: Option<bool>,
    pub soniox_key: TextEdit,
    pub notes_url: TextEdit,
    pub notes_model: TextEdit,
    pub notes_key: TextEdit,
    pub notes: NotesDraft,
    /// Transcribe on this machine instead of with Soniox.
    pub local: bool,
    /// The model that transcribes on this machine, and the language it is told if it must be.
    pub local_model: runola_core::config::LocalModel,
    pub language: String,
    /// The folder meetings are kept in, and the one they were in when the sheet opened.
    pub library: std::path::PathBuf,
    pub library_was: std::path::PathBuf,
    /// The microphone to record from, by id. `None` is the system's default.
    pub microphone: Option<String>,
    /// The microphones connected when the sheet opened, as (id, name).
    pub microphones: Vec<(String, String)>,
    /// Calls, keeping recordings, and what the meetings folder takes.
    pub recording: RecordingDraft,
    /// Show a rough transcript during the call.
    pub live: bool,
    /// How much the rough transcript still has to download before it can start, in bytes, as
    /// of when the sheet opened; and how downloading it is going.
    pub live_download: u64,
    pub live_fetch: ModelFetch,
    /// How much the chosen model still has to download, in bytes, and downloading it now
    /// rather than with the next meeting.
    pub model_download: u64,
    pub model_fetch: ModelFetch,
    /// What removing models nothing uses any more freed when the sheet opened, in bytes.
    pub freed: u64,
    /// Why saving failed, if it did.
    pub problem: Option<String>,
}

/// The Recording page, besides the microphone and the folder. Each choice here is saved as it
/// is made.
pub struct RecordingDraft {
    /// Offer to record when a meeting app starts using the microphone.
    pub offer_to_record: bool,
    pub keep_audio: runola_core::retention::KeepAudio,
    /// Another time to keep recordings for, being counted or waiting to be confirmed.
    pub asked: Option<KeepAsked>,
    /// What the meetings folder takes, or why it couldn't be measured, once known; and the
    /// measuring under way.
    pub footprint: Option<Result<runola_core::retention::Footprint, String>>,
    pub measuring: Option<std::sync::mpsc::Receiver<Result<runola_core::retention::Footprint, String>>>,
}

impl RecordingDraft {
    pub fn of(capture: &runola_core::config::CaptureConfig) -> Self {
        RecordingDraft {
            offer_to_record: capture.offer_to_record,
            keep_audio: capture.keep_audio,
            asked: None,
            footprint: None,
            measuring: None,
        }
    }
}

impl Default for RecordingDraft {
    fn default() -> Self {
        RecordingDraft::of(&runola_core::config::CaptureConfig::default())
    }
}

/// A time to keep recordings for that would delete some now. Confirming deletes exactly the
/// ones counted, which is what was shown.
pub struct KeepAsked {
    pub keep: runola_core::retention::KeepAudio,
    /// The meetings it would take audio from now, once counted.
    pub due: Option<Vec<runola_core::retention::Due>>,
    pub counting: Option<std::sync::mpsc::Receiver<Result<Vec<runola_core::retention::Due>, String>>>,
}

/// Who writes the notes, as the Notes page offers it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NotesVia {
    /// The OpenCode running on this computer.
    #[default]
    OpenCode,
    /// An OpenAI-compatible endpoint: a model server here, a cloud preset, or your own.
    Endpoint(runola_core::notes::local::Preset),
    /// A plan you pay for, through its own app.
    Plan(runola_core::notes::plans::Plan),
}

/// The Notes page, besides its text fields.
#[derive(Default)]
pub struct NotesDraft {
    pub via: NotesVia,
    /// The settings choose no one, so who writes follows what is running here. Saving keeps it
    /// that way unless you pick.
    pub auto: bool,
    /// You picked who writes, or a model, since the sheet opened.
    pub picked: bool,
    /// The OpenCode model as `provider/model`; empty for its own default.
    pub opencode_model: String,
    /// The model a plan's app is told to use; empty for its own default.
    pub plan_model: String,
    /// What is running here; `None` while still looking.
    pub found: Option<runola_core::notes::Found>,
    pub looking: Option<std::sync::mpsc::Receiver<runola_core::notes::Found>>,
    /// The kind of meeting notes are written for, by id, and every kind as (id, name).
    pub template: String,
    pub templates: Vec<(String, String)>,
    /// There is no keyring, so keys are saved in the settings file.
    pub no_keyring: bool,
}

/// The steps of the first-run walkthrough.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WalkStep {
    Welcome,
    /// The folder meetings are kept in.
    Folder,
    /// On this computer, or with Soniox.
    Where,
    /// The model and language, or the Soniox key.
    Details,
    /// Who writes the notes: a plan you already pay for, something here, or later.
    Notes,
    Ready,
}

impl WalkStep {
    pub const ALL: [WalkStep; 6] =
        [WalkStep::Welcome, WalkStep::Folder, WalkStep::Where, WalkStep::Details, WalkStep::Notes, WalkStep::Ready];

    pub fn index(self) -> usize {
        WalkStep::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }
}

/// The first-run walkthrough, as chosen so far. Nothing is saved until it finishes.
pub struct Onboarding {
    pub step: WalkStep,
    /// The folder meetings are kept in, and the one they were in when the walkthrough opened:
    /// the settings only name a folder once you choose a different one.
    pub library: std::path::PathBuf,
    pub library_was: std::path::PathBuf,
    /// The default folder, offered back once you choose another.
    pub default_library: Option<std::path::PathBuf>,
    /// Transcribe on this computer rather than with Soniox.
    pub local: bool,
    pub model: runola_core::config::LocalModel,
    pub language: String,
    pub soniox_key: TextEdit,
    pub loading_key: bool,
    /// Who writes the notes, and with which model.
    pub notes: WalkNotes,
    /// Why saving failed, if it did.
    pub problem: Option<String>,
}

/// Who writes the notes, as the walkthrough offers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotesPick {
    Plan(runola_core::notes::plans::Plan),
    OpenCode,
    /// A model server running here.
    Server(runola_core::notes::local::Preset),
    /// Leave the settings as they are, to choose in Settings → Notes.
    Later,
}

/// What trying a plan came to: it answered, or why not.
pub type Trial = Result<(), String>;

/// The walkthrough's notes step.
pub struct WalkNotes {
    pub pick: NotesPick,
    /// The model for a plan or a model server; empty for the app's own default.
    pub model: String,
    /// You chose, so what is found later doesn't choose for you.
    pub picked: bool,
    /// What can write notes here; `None` while still looking.
    pub found: Option<runola_core::notes::Found>,
    pub looking: Option<std::sync::mpsc::Receiver<runola_core::notes::Found>>,
    /// How asking the chosen plan for a word went, for which pick and model; and the asking
    /// under way.
    pub trial: Option<(NotesPick, String, Trial)>,
    /// What is being tried, and its answer to come.
    pub trying: Option<(NotesPick, String, std::sync::mpsc::Receiver<Trial>)>,
}

impl WalkNotes {
    fn from(config: &runola_core::config::Config) -> Self {
        use runola_core::config::NotesProvider;
        let notes = &config.notes;
        let (pick, model) = match config.notes.provider {
            Some(NotesProvider::Plan) => match runola_core::notes::plans::Plan::from_id(&notes.plan) {
                Some(plan) => (NotesPick::Plan(plan), notes.plan_model.clone()),
                None => (NotesPick::Later, String::new()),
            },
            Some(NotesProvider::Opencode) => (NotesPick::OpenCode, String::new()),
            Some(NotesProvider::Endpoint) => {
                let preset = runola_core::notes::local::Preset::of(&notes.base_url);
                if preset.is_local() {
                    (NotesPick::Server(preset), notes.model.clone())
                } else {
                    (NotesPick::Later, String::new())
                }
            }
            None => (NotesPick::Later, String::new()),
        };
        WalkNotes {
            pick,
            model,
            // Something already chosen stays chosen; a first run follows what is found.
            picked: config.notes.provider.is_some() || !config.notes_unconfigured(),
            found: None,
            looking: None,
            trial: None,
            trying: None,
        }
    }

    /// What was found has landed: unless you chose, the best of it is chosen for you, a plan
    /// that's signed in first.
    pub fn land(&mut self, found: runola_core::notes::Found) {
        if !self.picked {
            let plan = found
                .plans
                .iter()
                .find(|p| p.signed_in == Some(true))
                .or_else(|| found.plans.iter().find(|p| p.usable()));
            if let Some(plan) = plan {
                self.pick = NotesPick::Plan(plan.plan);
                self.model = plan.recommended().map(|m| m.id.clone()).unwrap_or_default();
            } else if found.opencode.is_ok() {
                self.pick = NotesPick::OpenCode;
            } else if let Some(server) = found.servers.iter().find(|s| !s.models.is_empty()) {
                self.pick = NotesPick::Server(server.preset);
                self.model = server.models[0].id.clone();
            }
        }
        self.found = Some(found);
        self.looking = None;
    }
}

impl Onboarding {
    pub fn from(config: &runola_core::config::Config) -> Self {
        Onboarding {
            step: WalkStep::Welcome,
            library: library_or_default(config),
            library_was: library_or_default(config),
            default_library: runola_core::config::default_library_dir().ok(),
            local: config.stt.engine == runola_core::config::SttEngine::Local,
            model: config.stt.local.model,
            language: config.stt.local.language.clone(),
            soniox_key: TextEdit::new(config.stt.soniox.api_key.clone()),
            loading_key: false,
            notes: WalkNotes::from(config),
            problem: None,
        }
    }

    /// A slow keyring mustn't replace what was typed while it answered.
    pub fn finish_loading(&mut self, saved: Option<runola_core::config::Config>) {
        self.loading_key = false;
        if let Some(config) = saved {
            self.notes.picked |= !config.notes_unconfigured();
            if self.soniox_key.text.is_empty() {
                self.soniox_key = TextEdit::new(config.stt.soniox.api_key);
            }
        }
    }

    /// Starts looking for what can write notes here, which lands through the walkthrough's poll.
    pub fn looking(mut self) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(runola_core::notes::discover());
        });
        self.notes.looking = Some(rx);
        self
    }

    /// The walkthrough as opened with meetings in `dir`.
    pub fn kept_in(mut self, dir: &std::path::Path) -> Self {
        (self.library, self.library_was) = (dir.to_path_buf(), dir.to_path_buf());
        self
    }
}

/// The folder the settings name for meetings, or the default. Without a home folder there is
/// no engine either, so the made-up one is only ever shown, never used.
pub fn library_or_default(config: &runola_core::config::Config) -> std::path::PathBuf {
    config.library_dir().unwrap_or_else(|_| std::path::PathBuf::from("~/Documents/Runola"))
}

/// A recording made elsewhere, being made into a meeting.
#[derive(Clone, Debug)]
pub struct Import {
    /// The file's name.
    pub name: String,
    /// What the meeting will be called, from the file's name.
    pub title: String,
    /// How much of it has been read, 0 to 1.
    pub progress: f32,
    /// Asked to stop, and waiting for the engine to say it has.
    pub stopping: bool,
    /// Why it couldn't be imported. Nothing was added to the library.
    pub failed: Option<String>,
}

impl Import {
    /// A file just chosen, about to be read.
    pub fn of(file: &std::path::Path) -> Import {
        Import {
            name: file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            title: runola_core::import::title_from(file),
            progress: 0.0,
            stopping: false,
            failed: None,
        }
    }

    /// Being read, rather than stopped or failed.
    pub fn running(&self) -> bool {
        self.failed.is_none()
    }
}

pub struct App {
    pub engine: Option<Engine>,
    pub opening: Option<std::thread::JoinHandle<crate::Opening>>,
    pub startup: Option<crate::Startup>,
    /// Why there is no engine although this is not a headless run: the settings or the library
    /// couldn't be opened. Recording is then refused, never pretended.
    pub unavailable: Option<String>,
    /// Whether meetings are transcribed on this machine, as last read from the settings.
    pub transcribes_here: bool,
    /// Whether the local engine's models are on disk, so transcribing here downloads nothing.
    pub models_here: bool,
    /// The write-up banner as last shown: the meeting, its stage, and its title.
    pub banner: Option<(String, String, String)>,
    pub meetings: Vec<Meeting>,
    pub selected: Option<String>,
    pub window_focused: bool,
    pub window_memory: crate::window_state::WindowMemory,
    /// What the card shows when no meeting is open.
    pub view: View,
    /// Whether the window is on screen, said by a test, which has no window to ask. `None`
    /// asks the desktop.
    pub window_stand_in: Option<bool>,
    /// Every meeting's action items and people, as last read on the indexer's thread.
    pub overview: runola_core::overview::Overview,
    pub people: Vec<runola_core::people::Person>,
    pub indexer: Option<crate::overview::Indexer>,
    /// The library has been read at least once.
    pub indexed: bool,
    /// On the frame clock, when the library was last asked to be read.
    pub scanned_at: f64,
    /// Which action items the page shows, and whether only yours.
    pub show: runola_core::overview::Show,
    pub mine: bool,
    pub person_rename: Option<crate::overview::PersonRename>,
    /// Asked of the indexer so far, and the first answer that knows of the last change made here.
    pub scan_seq: u64,
    pub fresh_from: u64,
    /// Why the library couldn't be read for the pages, if it couldn't.
    pub overview_problem: Option<String>,
    /// Items ticked or unticked on a page since it opened, by meeting and words, which stay
    /// where they were until the page changes, so the next click lands where it was aimed.
    pub lingering: Vec<(String, String)>,
    /// What the toast's Undo button undoes, while the toast shows.
    pub undo: Option<crate::overview::Undo>,
    /// The page a meeting was opened from, and the row to come back to.
    pub came_from: Option<(View, String)>,
    pub live: Option<Live>,
    pub starting: Option<crate::engine::RecordingStart>,
    pub start_failed: Option<runola_core::control::Problem>,
    pub playback: Option<Playback>,
    /// The recording being imported, or the one that just failed to, until dismissed. Its card
    /// shows while no meeting is open.
    pub import: Option<Import>,
    /// Files are being dragged over the window, and it would take them.
    pub dropping: bool,
    /// Without an engine: when the current stage of writing up ends, on the frame clock.
    pub stage_ends: Option<f64>,
    pub tab: NotesTab,
    pub sidebar_visible: bool,
    pub sidebar_width: f32,
    pub transcript_visible: bool,
    pub transcript_width: f32,
    /// The window's width, as the view last read it from layout; 0 before the first layout.
    /// The view fills it in ([`App::laid_out_at`]), so the actions that show and hide panels
    /// see what it saw.
    pub window_width: std::cell::Cell<f32>,
    /// How many times that width has changed.
    pub resizes: std::cell::Cell<u32>,
    /// A panel called up in a window too narrow to keep it beside the card, and
    /// [`App::resizes`] then. It floats over the card until it is dismissed or the window is
    /// resized.
    pub peek: Option<(Panel, u32)>,
    /// The width when a resize drag started.
    pub drag_from: f32,
    pub filter: TextEdit,
    /// What the filter found, by meeting, and the filter text it was found for.
    pub hits: std::collections::HashMap<String, Option<Snippet>>,
    /// The transcript line the filter found in a meeting, where that is what matched.
    pub hit_lines: std::collections::HashMap<String, usize>,
    pub hit_people: std::collections::HashMap<String, String>,
    pub filtered_for: Option<String>,
    pub filter_rows_for: String,
    /// A search waits for a pause in typing.
    pub typed: Typing,
    /// The meeting the filter opened by itself, which it replaces with a better match as the
    /// words grow. Opening a meeting by hand clears this.
    pub auto_opened: Option<String>,
    /// The filter text for which auto-open completed. A refresh cancels only the pending load.
    pub auto_opened_for: Option<String>,
    pub search_worker: Option<Worker>,
    pub search_entries: Option<Arc<[search::Entry]>>,
    pub pending_filter: Option<Pending>,
    pub filter_failed_for: Option<String>,
    pub pending_search_open: Option<(String, Pending<Option<Meeting>>)>,
    pub meetings_changed: bool,
    pub find: TextEdit,
    /// The transcript line last scrolled to while the recording played.
    pub followed: Option<usize>,
    /// The point of the open meeting's notes the pointer is over, by its place in the notes:
    /// its times show.
    pub note_hover: Option<(String, usize)>,
    /// The line of the transcript a point's time was last followed to, lit for a moment.
    pub cited: Option<Cited>,
    /// The transcript keeps the line being played in view. Scrolling it by hand stops that
    /// until you ask for it back, or play from a line.
    pub following: bool,
    /// The transcript should go to the line being played once, playing or paused.
    pub reveal: Option<Reveal>,
    /// How fast recordings play, 1.0 being as recorded: one of [`SPEEDS`].
    pub speed: f64,
    /// The notepad of the meeting being recorded, and the text last saved from it.
    pub pad: TextEdit,
    pub pad_saved: String,
    /// Notes you typed that the disk wouldn't take, by the meeting's uid: kept here, apart from
    /// the meeting's page, until they are saved or you discard them.
    pub unsaved: BTreeMap<String, Unsaved>,
    pub unreadable_recovery: usize,
    pub pad_owner: Option<unsaved::Owner>,
    pub editor_owner: Option<unsaved::Owner>,
    pub note_revisions: BTreeMap<String, unsaved::Revision>,
    /// A question over the window that has to be answered first.
    pub confirm: Option<crate::ui::confirm::Confirm>,
    /// The question about changing the meetings folder was answered yes.
    pub library_move_confirmed: bool,
    /// Where recovery files go; none in a preview.
    pub state_dir: Option<PathBuf>,
    pub editing: Option<NotesEdit>,
    /// The open meeting's title, as being edited.
    pub title: TextEdit,
    pub renaming: Option<Renaming>,
    /// An app that has just started a call, which Runola is offering to record.
    pub offer: Option<String>,
    pub offer_number: u64,
    /// Whether a meeting app held the microphone when detection was last asked.
    pub on_call: bool,
    /// A passing message, and when it goes away on the frame clock.
    pub toast: Option<(String, f64)>,
    /// The pointer is on the toast, so it stays until the pointer leaves.
    pub toast_held: bool,
    /// A meeting being taken back out of the trash, which comes back when the engine says so.
    pub restoring: Option<InTrash>,
    pub settings: Option<SettingsDraft>,
    /// The first-run walkthrough, while it shows.
    pub onboarding: Option<Onboarding>,
    /// What's new in this release, while it shows.
    pub whats_new: bool,
    /// The keyboard shortcuts sheet, while it shows.
    pub shortcuts: bool,
    /// The ⌘K palette, while it is open.
    pub palette: Option<crate::palette::Palette>,
    /// A pop-up menu drawn in the window, where the system has none to show.
    pub menu: Option<crate::ui::menu::Open>,
    /// The line to scroll to once the transcript is on screen, after a search jumped to it
    /// (which lights it as `cited`).
    pub scroll_to_line: Option<usize>,
    /// `Some` once you pick an appearance; otherwise the system's.
    pub dark: Option<bool>,
    pub now: f64,
    /// Without an engine: the frame clock when pretend playback last moved.
    pub played_at: f64,
    /// Looking for, downloading and holding a new version.
    pub updater: crate::updates::Updater,
    /// What is turned on in Settings, under Experimental: action items ticked off in the
    /// notes and gathered on their page, and the People pages.
    pub experimental: runola_core::config::Experimental,
    /// How long Settings says recordings stay, as last read.
    pub keep_audio: runola_core::retention::KeepAudio,
    /// When, on the frame clock, to next delete recordings older than Settings keeps them.
    pub sweep_at: Option<f64>,
    /// Today's date as Home shows it, kept right past midnight.
    pub day: crate::ui::home::Day,
    /// The tray icon, where the desktop has a tray. It remembers what it last showed.
    #[cfg(target_os = "linux")]
    pub tray: crate::desktop::TrayRegistration,
}

impl Default for App {
    fn default() -> Self {
        App {
            engine: None,
            opening: None,
            startup: None,
            unavailable: None,
            transcribes_here: false,
            models_here: false,
            banner: None,
            meetings: Vec::new(),
            selected: None,
            window_focused: false,
            window_memory: Default::default(),
            view: View::Meetings,
            window_stand_in: None,
            overview: Default::default(),
            people: Vec::new(),
            indexer: None,
            indexed: false,
            scanned_at: 0.0,
            show: Default::default(),
            mine: false,
            person_rename: None,
            scan_seq: 0,
            fresh_from: 0,
            overview_problem: None,
            lingering: Vec::new(),
            undo: None,
            came_from: None,
            live: None,
            starting: None,
            start_failed: None,
            playback: None,
            import: None,
            dropping: false,
            stage_ends: None,
            tab: NotesTab::default(),
            sidebar_visible: true,
            sidebar_width: runola_core::paths::DEFAULT_SIDEBAR_WIDTH,
            transcript_visible: true,
            transcript_width: 380.0,
            window_width: Default::default(),
            resizes: Default::default(),
            peek: None,
            drag_from: 0.0,
            filter: TextEdit::new(""),
            hits: Default::default(),
            hit_lines: Default::default(),
            hit_people: Default::default(),
            filtered_for: None,
            filter_rows_for: String::new(),
            typed: Typing::default(),
            auto_opened: None,
            auto_opened_for: None,
            search_worker: None,
            search_entries: None,
            pending_filter: None,
            filter_failed_for: None,
            pending_search_open: None,
            meetings_changed: true,
            find: TextEdit::new(""),
            followed: None,
            note_hover: None,
            cited: None,
            following: true,
            reveal: None,
            speed: 1.0,
            pad: TextEdit::new(""),
            pad_saved: String::new(),
            unsaved: BTreeMap::new(),
            unreadable_recovery: 0,
            pad_owner: None,
            editor_owner: None,
            note_revisions: BTreeMap::new(),
            state_dir: None,
            confirm: None,
            library_move_confirmed: false,
            editing: None,
            title: TextEdit::new(""),
            renaming: None,
            offer: None,
            offer_number: 0,
            on_call: false,
            toast: None,
            toast_held: false,
            restoring: None,
            settings: None,
            onboarding: None,
            whats_new: false,
            shortcuts: false,
            palette: None,
            menu: None,
            scroll_to_line: None,
            dark: None,
            now: 0.0,
            played_at: 0.0,
            updater: Default::default(),
            experimental: Default::default(),
            keep_audio: Default::default(),
            sweep_at: None,
            day: Default::default(),
            #[cfg(target_os = "linux")]
            tray: crate::desktop::TrayRegistration::Absent,
        }
    }
}

impl App {
    pub fn meeting(&self, id: &str) -> Option<&Meeting> {
        self.meetings.iter().find(|m| m.id == id)
    }

    pub fn meeting_mut(&mut self, id: &str) -> Option<&mut Meeting> {
        self.meetings.iter_mut().find(|m| m.id == id)
    }

    /// Whether anything is drawn over the meeting page: a sheet, the palette or a menu. What
    /// asks "is the user looking at this?" asks here, so a new sheet is added in one place.
    pub fn covered(&self) -> bool {
        self.settings.is_some()
            || self.onboarding.is_some()
            || self.whats_new
            || self.shortcuts
            || self.palette.is_some()
            || self.confirm.is_some()
            || self.person_rename.as_ref().is_some_and(|r| r.confirming)
            || crate::ui::menu::is_open(self)
    }

    /// Whether there is a window on screen to read anything in. Runola also runs with none:
    /// started at login, or closed to the tray while a write-up finishes. Headless renders
    /// and tests have no desktop to ask, and count as showing unless a test says otherwise.
    fn window_on_screen(&self) -> bool {
        self.window_stand_in.unwrap_or_else(|| {
            cfg!(test) || crate::HEADLESS.load(std::sync::atomic::Ordering::Relaxed) || crate::desktop::window_showing()
        })
    }

    /// Whether meeting `id`'s page is in front of the person: it is the one open, the window is
    /// showing meetings, and the window is on screen. Being selected is not enough: a recording
    /// started with no window is selected all the same.
    pub fn in_sight(&self, id: &str) -> bool {
        self.selected.as_deref() == Some(id) && self.view == View::Meetings && self.window_on_screen()
    }

    /// Notes are read when they are shown. Whatever opened the meeting while the window was
    /// away left them unread; this, asked whenever the app is awake, reads them once the page
    /// is really there, in memory and on disk together. True when something changed.
    pub fn read_what_is_in_sight(&mut self) -> bool {
        let Some(id) = self.selected.clone().filter(|id| self.in_sight(id)) else { return false };
        let Some(m) = self.meetings.iter_mut().find(|m| m.id == id) else { return false };
        if !(m.unread && m.stage == Stage::Done) {
            return false;
        }
        m.unread = false;
        if let Some(engine) = &self.engine {
            let _ = engine.mark_notes_read(&id);
        }
        true
    }

    pub fn open(&self) -> Option<&Meeting> {
        self.selected.as_deref().and_then(|id| self.meeting(id))
    }

    pub fn select(&mut self, id: &str) {
        self.select_with_details(id, None);
    }

    /// The library owns the saved pages. Keep only the one on screen and those still in use.
    pub(crate) fn release_pages(&mut self, keep: Option<&str>) {
        if self.engine.is_none() {
            return;
        }
        for m in &mut self.meetings {
            if !m.loaded
                || m.dir.is_none()
                || Some(m.id.as_str()) == keep
                || m.working()
                || m.stage == Stage::Recording
                || self.unsaved.contains_key(&m.uid)
                || self.editing.as_ref().is_some_and(|e| e.id == m.id)
                || self.playback.as_ref().is_some_and(|p| p.id == m.id)
            {
                continue;
            }
            m.loaded = false;
            (m.notes, m.markdown, m.doc) = Default::default();
            (m.transcript, m.said, m.guesses) = Default::default();
        }
    }

    pub fn select_with_details(&mut self, id: &str, prepared: Option<Meeting>) {
        self.commit_title();
        if self.editing.as_ref().is_some_and(|e| e.id != id) && self.finish_editing_notes().is_err() {
            // What was typed can't be saved, and leaving would drop it from view: stay.
            return;
        }
        if self.selected.as_deref() != Some(id) {
            // The player belongs to the meeting on screen.
            self.close_player();
            self.release_pages(Some(id));
        }
        self.selected = Some(id.to_string());
        self.auto_opened = None;
        self.view = View::Meetings;
        self.came_from = None;
        self.find.clear();
        self.renaming = None;
        // Opening a meeting reads its notes only where there is a window to read them in.
        let seen = self.in_sight(id);
        let engine = self.engine.as_ref();
        if let Some(m) = self.meetings.iter_mut().find(|m| m.id == id) {
            if seen
                && std::mem::take(&mut m.unread)
                && let Some(engine) = engine
            {
                let _ = engine.mark_notes_read(id);
            }
            if let Some(prepared) = prepared.filter(|p| !m.loaded && p.uid == m.uid) {
                (m.notes, m.markdown, m.doc) = (prepared.notes, prepared.markdown, prepared.doc);
                (m.transcript, m.said, m.others, m.guesses) =
                    (prepared.transcript, prepared.said, prepared.others, prepared.guesses);
                (m.has_you, m.loaded) = (prepared.has_you, true);
                m.problem = prepared.problem.or_else(|| m.problem.take());
            } else {
                if let (Some(engine), false) = (engine, m.loaded) {
                    engine.load(m);
                }
                m.guess_names();
            }
            self.title = TextEdit::new(m.title.clone());
        }
    }

    /// Meetings the sidebar's filter matches, newest first: by title, notes or anything said.
    /// The last list stays visible while the new query runs.
    pub fn visible(&self) -> Vec<&Meeting> {
        let text = self.filter.text.trim();
        if text.is_empty() || self.filter_rows_for.is_empty() {
            return self.meetings.iter().collect();
        }
        self.meetings.iter().filter(|m| self.hits.contains_key(&m.id)).collect()
    }

    pub fn filter_current(&self) -> bool {
        self.filtered_for.as_deref() == Some(self.filter.text.trim().to_lowercase().as_str())
    }

    pub fn filter_searching(&self) -> bool {
        !self.filter.text.trim().is_empty() && !self.filter_current() && !self.filter_failed()
    }

    pub fn filter_failed(&self) -> bool {
        self.filter_failed_for.as_deref() == Some(self.filter.text.trim().to_lowercase().as_str())
    }

    pub fn sidebar_people(&self, meeting: &Meeting) -> String {
        if !meeting.loaded
            && let Some(people) = self.hit_people.get(&meeting.id)
        {
            return people.clone();
        }
        people_label(meeting.has_you, meeting.others.len(), meeting.others.first().map(String::as_str))
    }

    /// Whether the filter should search now, at `clock`, or else when to look again. Clearing
    /// it, and meetings changing under it, search at once; typing waits for a pause.
    pub fn search_due(&mut self, clock: f64) -> Result<(), f64> {
        let text = self.filter.text.trim().to_lowercase();
        if self.pending_filter.as_ref().is_some_and(|pending| pending.text != text) {
            self.pending_filter = None;
        }
        self.typed.due(&text, self.filtered_for.as_deref(), clock)
    }

    /// Sends the current filter to the worker, or applies its result once it is ready.
    pub fn refilter(&mut self) -> bool {
        let text = self.filter.text.trim().to_lowercase();
        if self.pending_filter.as_ref().is_some_and(|pending| pending.text != text) {
            self.pending_filter = None;
        }
        if self.filtered_for.as_deref() == Some(text.as_str())
            || self.filter_failed_for.as_deref() == Some(text.as_str())
        {
            return false;
        }
        self.filter_failed_for = None;
        let results = if text.is_empty() {
            Results::default()
        } else if self.engine.is_none() {
            search::in_fixtures(&self.meetings, &Needle::new(&text), Surface::Sidebar)
        } else if let Some(pending) = &self.pending_filter {
            let Some(results) = pending.take() else { return false };
            self.pending_filter = None;
            match results {
                Ok(results) => results,
                Err(_) => {
                    self.filter_failed_for = Some(text);
                    return false;
                }
            }
        } else {
            self.pending_filter = Some(self.request_search(text, Surface::Sidebar));
            return false;
        };
        self.hit_lines.clear();
        self.hit_people.clear();
        self.hits = results
            .hits
            .into_iter()
            .map(|(id, found)| {
                if let Some(line) = found.line {
                    self.hit_lines.insert(id.clone(), line);
                }
                if let Some(people) = found.people {
                    self.hit_people.insert(id.clone(), people);
                }
                (id, found.snippet)
            })
            .collect();
        self.filter_rows_for = text.clone();
        self.filtered_for = Some(text);
        true
    }

    pub fn request_search(&mut self, text: String, surface: Surface) -> Pending {
        let entries = self.search_entries.get_or_insert_with(|| {
            self.meetings
                .iter()
                .filter_map(|m| Some(search::Entry { id: m.id.clone(), title: m.title.clone(), dir: m.dir.clone()? }))
                .collect()
        });
        let entries = entries.clone();
        self.search_worker().request(entries, text, surface)
    }

    pub fn search_worker(&mut self) -> &Worker {
        if self.search_worker.as_ref().is_some_and(|worker| !worker.alive()) {
            self.search_worker = None;
        }
        self.search_worker.get_or_insert_with(|| {
            Worker::start(self.engine.as_ref().expect("only the real library needs a worker").waker())
        })
    }

    /// A mutation cancels both searches before they can put the old text back on screen.
    pub fn invalidate_search(&mut self) {
        self.meetings_changed = true;
        self.filtered_for = None;
        self.pending_filter = None;
        self.filter_failed_for = None;
        self.search_entries = None;
        self.pending_search_open = None;
        if let Some(palette) = &mut self.palette {
            palette.invalidate_search();
        }
        if let Some(worker) = &self.search_worker {
            worker.clear();
        }
    }

    /// Seconds recorded so far.
    pub fn elapsed(&self) -> u32 {
        self.live.as_ref().map_or(0, |l| (l.base + (self.now - l.since).max(0.0)) as u32)
    }

    pub fn is_recording(&self, id: &str) -> bool {
        self.live.as_ref().is_some_and(|l| l.id == id)
    }

    pub fn recording_or_starting(&self) -> bool {
        self.live.is_some() || self.starting.is_some()
    }

    /// Keeps meetings in `dir` from now on and lists the ones there. Nothing changes if Runola
    /// can't use it, and the reason is given.
    pub fn move_library(&mut self, dir: &std::path::Path) -> Result<(), String> {
        let Some(engine) = &self.engine else { return Ok(()) };
        if engine.library_root() == dir {
            return Ok(());
        }
        if self.recording_or_starting() {
            return Err("Stop recording first, then choose where meetings are kept.".into());
        }
        self.commit_title();
        let _ = self.finish_editing_notes();
        if self.editing.is_some() {
            return Err("Your note edits couldn’t be saved, so the folder stays as it is for now.".into());
        }
        let Some(engine) = &mut self.engine else { return Ok(()) };
        let meetings = engine.move_library(dir).map_err(|e| format!("Couldn’t keep meetings there: {e:#}"))?;
        self.close_player();
        self.selected = None;
        self.meetings = meetings;
        self.sync_unsaved_targets();
        self.invalidate_search();
        Ok(())
    }

    pub fn say(&mut self, message: impl Into<String>) {
        self.toast = Some((message.into(), self.now + 3.5));
        (self.undo, self.toast_held) = (None, false);
    }

    /// Notes the window's width as layout found it.
    pub fn laid_out_at(&self, width: f32) {
        if width != self.window_width.get() {
            self.window_width.set(width);
            self.resizes.set(self.resizes.get() + 1);
        }
    }

    /// Whether each panel sits beside the card, `[sidebar, transcript]`, as the window's width
    /// allows: the card keeps [`CARD_MIN_WIDTH`] to read in, so the transcript gives way
    /// first, then the sidebar.
    pub fn docked(&self) -> [bool; 2] {
        let transcript = self.transcript_visible && self.open().is_some();
        let width = self.window_width.get();
        if width <= 0.0 {
            return [self.sidebar_visible, transcript];
        }
        let room = |sidebar: bool, transcript: bool| {
            let left = if sidebar { self.sidebar_width } else { GUTTER };
            let right = if transcript { self.transcript_width + GUTTER } else { 0.0 };
            width - left - GUTTER - right
        };
        let transcript = transcript && room(self.sidebar_visible, true) >= CARD_MIN_WIDTH;
        let sidebar = self.sidebar_visible && room(true, transcript) >= CARD_MIN_WIDTH;
        [sidebar, transcript]
    }

    /// The panel floating over the card, if one was called up in a window this wide and there
    /// is no room for it beside the card.
    pub fn floating(&self) -> Option<Panel> {
        let docked = self.docked();
        let (panel, resizes) = self.peek?;
        let here = panel == Panel::Sidebar || self.open().is_some();
        (resizes == self.resizes.get() && !docked[panel as usize] && here).then_some(panel)
    }

    /// Whether a panel can be seen, beside the card or over it.
    pub fn showing(&self, panel: Panel) -> bool {
        self.docked()[panel as usize] || self.floating() == Some(panel)
    }

    /// Hides a panel that shows, or shows one that doesn't. One that won't fit beside the card,
    /// or would push the other panel out, floats over it instead.
    pub fn toggle_panel(&mut self, panel: Panel) {
        if self.floating() == Some(panel) {
            self.peek = None;
        } else if self.docked()[panel as usize] {
            *self.wants(panel) = false;
            self.peek = None;
        } else {
            self.show_panel(panel);
        }
    }

    /// Shows a panel: beside the card where there is room, otherwise over it. The transcript
    /// needs a meeting open.
    pub fn show_panel(&mut self, panel: Panel) {
        if panel == Panel::Transcript && self.open().is_none() {
            return;
        }
        let before = self.docked();
        let wanted = std::mem::replace(self.wants(panel), true);
        let after = self.docked();
        let other = 1 - panel as usize;
        if after[panel as usize] && !(before[other] && !after[other]) {
            return;
        }
        if before[other] && !after[other] {
            *self.wants(panel) = wanted;
        }
        self.peek = Some((panel, self.resizes.get()));
    }

    fn wants(&mut self, panel: Panel) -> &mut bool {
        match panel {
            Panel::Sidebar => &mut self.sidebar_visible,
            Panel::Transcript => &mut self.transcript_visible,
        }
    }

    /// Plays the open meeting's recording from `at` seconds, or from where it was left.
    /// Playing from a chosen moment brings the transcript back to it.
    pub fn play(&mut self, at: Option<f64>) {
        let Some((id, length)) = self.open().filter(|m| m.playable()).map(|m| (m.id.clone(), m.seconds as f64)) else {
            return;
        };
        if self.recording_or_starting() {
            return self.say("Playback waits until the recording stops, or it would record itself.");
        }
        let resumed = self.playback.as_ref().filter(|p| p.id == id).map(|p| p.position);
        let mut position = at.or(resumed).unwrap_or(0.0).clamp(0.0, length);
        if at.is_none() && position >= length {
            position = 0.0;
        }
        if let Some(Err(e)) = self.engine.as_mut().map(|engine| engine.play(&id, position)) {
            return self.say(format!("Couldn’t play the recording: {e:#}"));
        }
        if at.is_some() {
            self.follow_again();
        }
        self.playback = Some(Playback { id, position, playing: true });
    }

    /// Moves the open meeting's playhead to `at` seconds, playing on if it was playing.
    pub fn seek(&mut self, at: f64) {
        let Some((id, length)) = self.open().filter(|m| m.playable()).map(|m| (m.id.clone(), m.seconds as f64)) else {
            return;
        };
        if self.recording_or_starting() {
            return self.say("Playback waits until the recording stops, or it would record itself.");
        }
        let position = at.clamp(0.0, length);
        let playing = self.playback.as_ref().is_some_and(|p| p.id == id && p.playing);
        if let Some(Err(e)) = self.engine.as_mut().map(|engine| engine.seek(&id, position)) {
            return self.say(format!("Couldn’t move through the recording: {e:#}"));
        }
        self.playback = Some(Playback { id, position, playing });
    }

    /// Where the open meeting's playhead is, in seconds: the start until it has played.
    pub fn playhead(&self) -> f64 {
        let id = self.selected.as_deref();
        self.playback.as_ref().filter(|p| Some(p.id.as_str()) == id).map_or(0.0, |p| p.position)
    }

    /// Jumps `by` seconds back (negative) or forward. A transcript following playback goes
    /// with it, a scrolled one stays put.
    pub fn skip(&mut self, by: f64) {
        let Some(length) = self.open().map(|m| m.seconds as f64) else { return };
        self.seek(skip_to(self.playhead(), by, length));
        if self.following {
            self.reveal = Some(Reveal::Jump);
        }
    }

    /// Jumps to the start of the next turn, or back to the start of this one (the one before,
    /// right after it starts), and shows it.
    pub fn step_turn(&mut self, forward: bool) {
        let Some(starts) = self.open().map(|m| m.transcript.iter().map(|t| t.at).collect::<Vec<_>>()) else { return };
        if let Some(at) = turn_start(&starts, self.playhead(), forward) {
            self.seek(at);
            self.following = true;
            self.reveal = Some(Reveal::Jump);
        }
    }

    /// The transcript follows playback again, and goes to where it is.
    pub fn follow_again(&mut self) {
        self.following = true;
        self.followed = None;
        self.reveal = Some(Reveal::Glide);
    }

    /// Plays at the next of [`SPEEDS`], after the fastest going back to 1×.
    pub fn cycle_speed(&mut self) {
        self.set_speed(next_speed(self.speed));
    }

    pub fn set_speed(&mut self, speed: f64) {
        self.speed = nearest_speed(speed);
        if let Some(engine) = &mut self.engine {
            engine.set_speed(self.speed);
        }
    }

    /// The line of the open meeting's transcript to mark in its notes: the one a time was just
    /// followed to, else the one being played.
    pub fn marked_line(&self) -> Option<usize> {
        let m = self.open()?;
        match &self.cited {
            Some(cited) if cited.id == m.id => Some(cited.line),
            _ => crate::ui::transcript::playing_line(self, m),
        }
    }

    pub fn pause(&mut self) {
        if let Some(engine) = &self.engine {
            engine.pause();
        }
        if let Some(playback) = &mut self.playback {
            playback.playing = false;
        }
    }

    pub fn toggle_play(&mut self) {
        match &self.playback {
            Some(playback) if playback.playing && self.selected.as_deref() == Some(playback.id.as_str()) => {
                self.pause()
            }
            _ => self.play(None),
        }
    }

    pub(crate) fn close_player(&mut self) {
        if let Some(engine) = &mut self.engine {
            engine.close_player();
        }
        self.playback = None;
        self.follow_again();
    }

    pub fn offer_call(&mut self, app: String) {
        use std::sync::atomic::{AtomicU64, Ordering};

        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.offer_number = NEXT.fetch_add(1, Ordering::Relaxed);
        crate::desktop::notify_call(&app, self.offer_number);
        self.offer = Some(app);
    }

    pub fn matches_offer(&self, number: u64) -> bool {
        self.offer.is_some() && self.offer_number == number
    }

    pub fn take_offer(&mut self) -> Option<String> {
        let offer = self.offer.take()?;
        crate::desktop::withdraw(crate::desktop::Command::Start);
        Some(offer)
    }

    /// Starts a new meeting and opens its notepad.
    pub fn start(&mut self) {
        if self.recording_or_starting() {
            return;
        }
        if let Some(why) = self.unavailable.clone() {
            // Made-up meetings are for headless scenes. Here they would look like a recording
            // while nothing was being recorded.
            return self.say(why);
        }
        self.close_player();
        let source = self.take_offer();
        let meeting = match &mut self.engine {
            Some(engine) => match engine.start() {
                Ok(meeting) => meeting,
                Err(e) => return self.say(format!("Couldn’t start recording: {e:#}")),
            },
            None => crate::fixtures::blank(format!("new-{}", self.meetings.len())),
        };
        self.started(meeting, source);
    }

    pub fn start_from_hotkey(&mut self, title: Option<String>, origin: Option<runola_core::control::Origin>) {
        let (Some(engine), Some(start)) = (&self.engine, self.starting.clone()) else { return };
        let connect = engine.connect(start, title);
        self.close_player();
        let source = self.take_offer();
        if let Some(now) = crate::desktop::in_background(connect, move |s, result| {
            s.complete_start(result, source, origin);
        }) {
            now(self);
        }
    }

    pub(crate) fn complete_start(
        &mut self,
        result: anyhow::Result<crate::engine::Started>,
        source: Option<String>,
        origin: Option<runola_core::control::Origin>,
    ) {
        let Some(start) = self.starting.take() else { return };
        let uid = start.uid();
        // A library refresh might have listed the folder while the audio was connecting.
        let before = self.meetings.len();
        self.meetings.retain(|m| m.uid != uid);
        if self.meetings.len() != before {
            self.invalidate_search();
        }
        if start.cancel.is_cancelled() {
            return;
        }
        match result {
            Ok(started) => {
                let Some(engine) = &mut self.engine else { return };
                let meeting = engine.attach(started);
                self.started(meeting, source);
                if let Some(by) = origin.filter(|o| o.assistant).map(|o| o.by) {
                    self.live.as_mut().unwrap().started_by = Some(by.clone());
                    crate::desktop::notify_stop(
                        &format!("{by} started recording"),
                        "Runola is recording your microphone and the computer’s audio.",
                        &uid,
                    );
                }
            }
            Err(e) => {
                let message = format!("Couldn’t start recording: {e:#}");
                self.start_failed = Some(runola_core::control::Problem { meeting: uid, message: message.clone() });
                self.say(message);
            }
        }
    }

    fn started(&mut self, meeting: Meeting, source: Option<String>) {
        self.start_failed = None;
        let id = meeting.id.clone();
        self.pad_owner = Some(unsaved::Owner::from(&meeting));
        self.meetings.insert(0, meeting);
        self.invalidate_search();
        self.pad = TextEdit::new("");
        self.pad.focused = true;
        self.pad_saved.clear();
        self.live = Some(Live {
            id: id.clone(),
            base: 0.0,
            since: self.now,
            mic: 0.0,
            system: 0.0,
            heard: Default::default(),
            source,
            problems: Vec::new(),
            alerts: Default::default(),
            call_ended: false,
            started_by: None,
            rough: self.engine.as_ref().and_then(|engine| engine.rough(None)),
            rough_away: None,
        });
        self.select(&id);
    }

    /// Stops recording and begins writing up.
    pub fn stop(&mut self) {
        if let Some(start) = &self.starting {
            start.cancel.cancel();
            return;
        }
        self.save_pad();
        let Some(live) = self.live.take() else { return };
        crate::desktop::withdraw(crate::desktop::Command::Stop);
        let seconds = (live.base + (self.now - live.since).max(0.0)) as u32;
        let notes = self.pad.text.clone();
        let owner = self.pad_owner.take().or_else(|| self.meeting(&live.id).map(unsaved::Owner::from));
        let notes_saved = owner.as_ref().is_none_or(|owner| !self.unsaved.contains_key(&owner.uid));
        let outcome = self.engine.as_mut().map(|engine| {
            let owner = owner.as_ref().ok_or(NotesMeetingGone)?;
            engine.stop(&owner.uid, &live.id, notes.trim().is_empty(), notes_saved)
        });
        if let Some(Ok(stopped)) = &outcome
            && stopped.discarded
        {
            self.meetings.retain(|m| m.id != live.id);
            if self.selected.as_deref() == Some(live.id.as_str()) {
                self.selected = None;
            }
            self.invalidate_search();
            return self.say("Nothing was recorded, so the meeting wasn’t kept.");
        }
        let now = self.now;
        let mut warnings = Vec::new();
        let Some(m) = self.meeting_mut(&live.id).filter(|m| owner.as_ref().is_none_or(|owner| owner.uid == m.uid))
        else {
            return;
        };
        m.minutes = seconds.div_ceil(60);
        m.notes = notes;
        match outcome {
            // Made-up meetings write themselves up on a timer.
            None => {
                m.stage = Stage::Transcribing;
                self.stage_ends = Some(now + 1.6);
            }
            Some(Ok(stopped)) => {
                warnings = stopped.problems;
                if stopped.silent {
                    m.stage = Stage::Unfinished;
                    m.problem = Some(SILENT.into());
                } else if notes_saved {
                    m.stage = Stage::Transcribing;
                } else {
                    m.stage = Stage::Unfinished;
                }
            }
            Some(Err(e)) => {
                m.stage = Stage::Unfinished;
                m.interrupted = true;
                m.problem = Some(format!("The recording didn’t finish cleanly: {e:#}"));
            }
        }
        if let Some(warning) = warnings.into_iter().next() {
            self.say(warning);
        }
        self.invalidate_search();
    }

    /// Starts (or retries) writing up a meeting that has audio but no notes. Asking again while
    /// it is under way does nothing.
    pub fn write_up(&mut self, id: &str) {
        if let Some(target) = self.meeting_job(id) {
            self.write_up_with(target, false);
        }
    }

    /// [`App::write_up`], transcribing on this computer this once. Settings stay as they are.
    pub fn write_up_here(&mut self, id: &str) {
        if let Some(target) = self.meeting_job(id) {
            self.write_up_with(target, true);
        }
    }

    fn meeting_job(&self, id: &str) -> Option<runola_core::pipeline::MeetingJob> {
        use runola_core::pipeline::{JobOrigin, MeetingJob};
        self.meeting(id).map(|m| MeetingJob::new(&m.id, &m.uid, JobOrigin::Person))
    }

    pub(crate) fn write_up_with(&mut self, target: runola_core::pipeline::MeetingJob, here: bool) {
        let id = target.folder.as_str();
        // The write-up reads the notes from disk, so what is only in memory is saved first.
        if self.has_unsaved_notes(id) {
            return self.say("Couldn’t write it up: your notes aren’t saved yet. Try again on the page first.");
        }
        let Some(m) = self.meetings.iter_mut().find(|m| m.id == id) else { return };
        if m.working() {
            return;
        }
        Self::show_write_up(m, here);
        match &self.engine {
            Some(engine) if here => {
                engine.write_up_here(target);
            }
            Some(engine) => {
                engine.write_up(target);
            }
            None => self.stage_ends = Some(self.now + 1.6),
        }
    }

    fn show_write_up(m: &mut Meeting, here: bool) {
        m.problem = None;
        m.write_up_stopped = false;
        // With a transcript already, only the notes are written.
        m.stage = if m.heard_by.is_some() { Stage::Writing } else { Stage::Transcribing };
        m.here_once = here;
        (m.step, m.time_left) = (None, TimeLeft::default());
    }

    fn resume_after_recovery(&mut self, uid: &str) {
        let Some(m) = self.meetings.iter().find(|m| m.uid == uid && !m.working()) else { return };
        let Some(id) = self.engine.as_mut().and_then(|engine| engine.resume_after_recovery(uid, &m.id)) else {
            return;
        };
        if id != m.id {
            let was_open = self.selected.as_deref() == Some(m.id.as_str());
            self.refresh();
            if was_open {
                self.select(&id);
            }
        }
        if let Some(m) = self.meeting_mut(&id).filter(|m| m.uid == uid) {
            Self::show_write_up(m, false);
        }
    }

    /// Stops writing up the open meeting at the next safe boundary.
    pub fn stop_write_up(&mut self) {
        let Some(id) = self.open().filter(|m| m.working() && !m.rewriting).map(|m| m.id.clone()) else {
            return;
        };
        match &self.engine {
            Some(engine) => {
                if engine.stop_write_up(&id)
                    && let Some(m) = self.meeting_mut(&id)
                {
                    m.stopping_write_up = true;
                }
            }
            None => {
                self.stage_ends = None;
                self.write_up_stopped(&id);
            }
        }
    }

    fn write_up_stopped(&mut self, id: &str) {
        let fresh = self.engine.as_ref().and_then(|engine| engine.reload(id).ok());
        if let Some(m) = self.meeting_mut(id) {
            let replacing = m.replacing_write_up;
            let unread = m.unread;
            let problem = m.problem.take();
            if let Some(fresh) = fresh {
                let (day, when) = (m.day, m.when.clone());
                *m = Meeting { day, when, ..fresh };
            }
            m.stage = if replacing { Stage::Done } else { Stage::Unfinished };
            m.problem = if replacing { problem } else { None };
            m.unread = unread;
            m.write_up_stopped = true;
            m.replacing_write_up = false;
            m.stopping_write_up = false;
            (m.step, m.downloading, m.time_left) = (None, None, TimeLeft::default());
        }
        self.invalidate_search();
    }

    /// Imports a recording made elsewhere as a new meeting, showing how it goes on its card;
    /// once it is in, it is written up like any other. One at a time, and not while recording.
    /// Says whether it started; when it didn't, a toast said why.
    pub fn import(&mut self, file: std::path::PathBuf) -> bool {
        let import = Import::of(&file);
        if self.recording_or_starting() {
            self.say("Stop recording first, then import.");
            return false;
        }
        if let Some(busy) = self.import.as_ref().filter(|i| i.running()) {
            self.say(format!("One recording at a time: {} is still being imported.", busy.name));
            return false;
        }
        if let Some(why) = self.unavailable.clone() {
            self.say(why);
            return false;
        }
        if let Some(Err(e)) = self.engine.as_ref().map(|engine| engine.import(file)) {
            self.say(format!("Couldn’t import {}: {e:#}", import.name));
            return false;
        }
        self.show_import();
        self.import = Some(import);
        true
    }

    /// Opens the import's card, in place of the open meeting or the page across the library.
    pub fn show_import(&mut self) {
        self.commit_title();
        if self.editing.is_some() && self.finish_editing_notes().is_err() {
            return;
        }
        self.close_player();
        self.release_pages(None);
        self.selected = None;
        self.renaming = None;
        self.view = View::Meetings;
        (self.came_from, self.person_rename) = (None, None);
    }

    /// Whether the card shows the import (or home): no meeting open, and no page across the
    /// library picked.
    pub fn import_in_sight(&self) -> bool {
        self.selected.is_none() && self.view == View::Meetings
    }

    /// Stops the import under way, or puts away the one that failed.
    pub fn dismiss_import(&mut self) {
        let Some(import) = &mut self.import else { return };
        match (&self.engine, import.running()) {
            // It goes once the engine says it has stopped, having cleared away what it made.
            (Some(engine), true) => {
                import.stopping = true;
                engine.stop_import();
            }
            _ => self.import = None,
        }
    }

    /// Whether closing the window should leave Runola running: there is a tray icon or menu
    /// bar item to bring it back from, or a recording or write-up that must not be cut off.
    pub fn outlives_its_window(&self) -> bool {
        #[cfg(target_os = "linux")]
        let tray = matches!(self.tray, crate::desktop::TrayRegistration::Ready(_));
        #[cfg(target_os = "macos")]
        let tray = crate::desktop::menu_bar::showing();
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let tray = false;
        tray || self.recording_or_starting()
            || self.meetings.iter().any(Meeting::working)
            || self.import.as_ref().is_some_and(Import::running)
    }

    /// Lands news from a write-up running in the background.
    pub fn apply(&mut self, update: Update) {
        match update {
            Update::Watching(watcher) => {
                if let Some(engine) = &mut self.engine {
                    engine.watcher = Some(watcher);
                }
            }
            Update::Restored(id, outcome) => {
                let Some(undo) = self.restoring.take_if(|undo| undo.meeting.id == id) else { return };
                match outcome {
                    Ok(()) => self.put_back(undo),
                    Err(e) => self.say(format!("Couldn’t take the meeting out of the trash: {e}.")),
                }
            }
            Update::Step(id, step) => {
                // Writing notes again leaves the meeting on screen as it is.
                let now = self.now;
                if let Some(m) = self.meeting_mut(&id).filter(|m| !m.rewriting) {
                    (m.stage, m.downloading) = match step {
                        Step::Downloading(percent) => (Stage::Transcribing, Some(percent)),
                        Step::Transcribing(_) => (Stage::Transcribing, None),
                        Step::Writing(_) => (Stage::Writing, None),
                    };
                    m.step = Some(step);
                    match step {
                        Step::Transcribing(Progress::Done(done)) => m.time_left.observe(now, done.into()),
                        // What was left of transcribing isn't left of the notes.
                        Step::Writing(_) => m.time_left = TimeLeft::default(),
                        _ => {}
                    }
                }
            }
            Update::Renamed(id, new_id, title) => self.follow_rename(&id, &new_id, &title),
            Update::Importing(done) => {
                if let Some(import) = &mut self.import {
                    import.progress = done;
                }
            }
            Update::ImportStopped => self.import = None,
            Update::WriteUpStopped(id) => self.write_up_stopped(&id),
            Update::Imported(Ok(target)) => {
                let watching = self.import_in_sight();
                self.import = None;
                self.refresh();
                if !self.meeting(&target.folder).is_some_and(|m| m.uid == target.uid) {
                    self.say(runola_core::pipeline::MEETING_CHANGED);
                    return;
                }
                if watching {
                    self.select(&target.folder);
                }
                self.write_up_with(target, false);
            }
            Update::Imported(Err(why)) => {
                let in_sight = self.import_in_sight();
                let Some(import) = &mut self.import else { return };
                import.failed = Some(why);
                if !in_sight || !crate::desktop::window_showing() {
                    crate::desktop::notify(
                        &format!("{} wasn’t imported", import.name),
                        "Open Runola for details.",
                        Some(("Show", crate::desktop::Command::Show)),
                    );
                }
            }
            Update::Audio { removed, days, restored } => {
                for id in &removed {
                    if let Some(m) = self.meeting_mut(id) {
                        m.audio_removed = Some(days);
                    }
                }
                for id in &restored {
                    if let Some(m) = self.meeting_mut(id) {
                        m.audio_removed = None;
                    }
                }
                // The sweep never takes what is in the player, but a player left on a meeting
                // without audio would only fail.
                if self.playback.as_ref().is_some_and(|p| removed.contains(&p.id)) {
                    self.close_player();
                }
                // What the folder takes is measured again, if Settings shows it.
                crate::ui::settings::measure(self);
            }
            Update::Elsewhere(id) => {
                let Some(engine) = &self.engine else { return };
                let fresh = engine.reload(&id);
                let Some(m) = self.meetings.iter_mut().find(|m| m.id == id) else { return };
                if let Ok(fresh) = fresh {
                    let (day, when) = (m.day, m.when.clone());
                    *m = Meeting { day, when, ..fresh };
                }
                if m.stage != Stage::Done {
                    m.stage = Stage::Unfinished;
                    m.problem = Some(WRITTEN_ELSEWHERE.into());
                }
                self.invalidate_search();
            }
            Update::Finished(id, outcome) => {
                let Some(engine) = &self.engine else { return };
                // Transcribing here once fetches the models.
                self.models_here = Engine::local_models_present();
                let open = self.selected.as_deref() == Some(id.as_str());
                let seen = self.in_sight(&id);
                let fresh = engine.reload(&id);
                let Some(m) = self.meetings.iter_mut().find(|m| m.id == id) else { return };
                let rewrote = m.rewriting;
                let replaced = m.replacing_write_up;
                match fresh {
                    Ok(fresh) => {
                        // The sidebar keeps saying "now" until the next launch regroups the list.
                        let (day, when) = (m.day, m.when.clone());
                        // What the meeting says on disk, which a failed write-up left as it was.
                        // Written while the meeting is on screen, it was read as it finished.
                        // Open behind a window that is closed, it is still news.
                        let unread = fresh.unread && fresh.stage == Stage::Done && !seen;
                        if fresh.unread && seen {
                            let _ = engine.mark_notes_read(&id);
                        }
                        *m = Meeting { day, when, unread, ..fresh };
                    }
                    Err(e) => m.problem = Some(format!("{e:#}")),
                }
                m.rewriting = false;
                m.replacing_write_up = false;
                let title = m.title.clone();
                if let (Err(problem), true) = (&outcome, rewrote) {
                    // The notes it was replacing are still there, and still out of date.
                    m.problem = Some(format!("Couldn’t write the notes again: {problem}"));
                    if !open || !crate::desktop::window_showing() {
                        crate::desktop::notify(
                            &format!("{title}: the notes weren’t written again"),
                            "Open Runola for details.",
                            Some(("Show", crate::desktop::Command::Show)),
                        );
                    }
                    self.invalidate_search();
                    return;
                }
                if let Err(problem) = outcome {
                    if replaced {
                        m.stage = Stage::Done;
                        m.problem = Some(format!("Couldn’t write it up again: {problem}"));
                        self.invalidate_search();
                        self.say("Couldn’t write it up again. The previous write-up is still here.");
                        return;
                    }
                    m.stage = Stage::Unfinished;
                    m.problem = Some(problem);
                    crate::desktop::notify(
                        &format!("{title} wasn’t written up"),
                        "Open Runola for details.",
                        Some(("Show", crate::desktop::Command::Show)),
                    );
                } else {
                    if open {
                        self.tab = NotesTab::Notes;
                    }
                    if !open || !crate::desktop::window_showing() {
                        // You are elsewhere: say the notes are ready.
                        crate::desktop::notify("Notes ready", &title, Some(("Show", crate::desktop::Command::Show)));
                    }
                }
                self.invalidate_search();
            }
        }
    }

    /// Writes a finished meeting up from scratch: a new transcript, then new notes.
    pub fn write_up_again(&mut self, id: &str) {
        if let Some(target) = self.meeting_job(id) {
            self.write_up_again_with(target);
        }
    }

    pub(crate) fn write_up_again_with(&mut self, target: runola_core::pipeline::MeetingJob) {
        let id = target.folder.clone();
        let Some(m) = self.meeting(&id).filter(|m| !m.working()) else { return };
        let replacing = m.stage == Stage::Done;
        if !self.ready_to_replace_notes(&id) {
            return;
        }
        if let Some(engine) = &self.engine {
            if !engine.write_up_again(target) {
                return;
            }
        } else {
            self.stage_ends = Some(self.now + 1.6);
        }
        if let Some(m) = self.meeting_mut(&id) {
            m.stage = Stage::Transcribing;
            m.replacing_write_up = replacing;
            m.write_up_stopped = false;
            (m.step, m.time_left) = (None, TimeLeft::default());
        }
        self.invalidate_search();
    }

    /// Keeps a meeting from assistants, or lets them see it again.
    pub fn keep_from_assistants(&mut self, id: &str, keep: bool) {
        if let Some(Err(e)) = self.engine.as_ref().map(|engine| engine.keep_from_assistants(id, keep)) {
            return self.say(format!("Couldn’t change that: {e:#}"));
        }
        if let Some(m) = self.meeting_mut(id) {
            m.kept = keep;
        }
        self.say(if keep {
            "Assistants can’t see this meeting now"
        } else {
            "Assistants can see this meeting again"
        });
    }

    /// Keeps a meeting's recording whatever Settings says about how long recordings stay, or
    /// lets it follow the setting again.
    pub fn keep_recording(&mut self, id: &str, keep: bool) {
        if let Some(Err(e)) = self.engine.as_ref().map(|engine| engine.keep_recording(id, keep)) {
            return self.say(format!("Couldn’t change that: {e:#}"));
        }
        if let Some(m) = self.meeting_mut(id) {
            m.keep_audio = keep;
        }
        self.say(if keep { "This recording is kept" } else { "This recording follows Settings again" });
    }

    /// Chooses the kind of meeting the notes are written for, and writes finished notes again
    /// for it.
    pub fn set_template(&mut self, id: &str, template: Option<String>) {
        let rewrite = self.meeting(id).is_some_and(|m| m.stage == Stage::Done && !m.markdown.is_empty());
        if rewrite && !self.ready_to_replace_notes(id) {
            return;
        }
        if let Some(Err(e)) = self.engine.as_ref().map(|engine| engine.set_template(id, template.as_deref())) {
            return self.say(format!("Couldn’t change that: {e:#}"));
        }
        let Some(m) = self.meeting_mut(id) else { return };
        m.template = template;
        if rewrite {
            self.rewrite_notes(id);
        }
    }

    /// Drops a meeting the command line moved to the trash: from the list, the player, the
    /// selection and search's cache. No Undo is offered for a trash the window didn't do.
    pub fn removed_from_library(&mut self, id: &str) {
        if self.playback.as_ref().is_some_and(|p| p.id == id) {
            self.close_player();
        }
        self.meetings.retain(|m| m.id != id);
        if self.selected.as_deref() == Some(id) {
            self.selected = None;
        }
        if self.renaming.is_some() {
            self.renaming = None;
        }
        self.forget_undo_for(id);
        self.invalidate_search();
    }

    /// An Undo that points at meeting `id`, which is no longer there, has nothing to undo: it
    /// goes, and so does its toast. A rename that reached other meetings too keeps them.
    fn forget_undo_for(&mut self, id: &str) {
        use crate::overview::Undo;
        let stale = match &mut self.undo {
            Some(Undo::Tick { id: ticked, .. }) => ticked == id,
            Some(Undo::Rename { changed, .. }) => {
                changed.retain(|c| c.id != id);
                changed.is_empty()
            }
            _ => false,
        };
        if stale {
            (self.undo, self.toast, self.toast_held) = (None, None, false);
        }
    }

    /// Moves a meeting to the trash because the command line asked: no Undo in the window,
    /// just a toast. The meeting's own menu uses [`App::trash`], which offers Undo.
    #[allow(dead_code)]
    pub fn trash_from_terminal(&mut self, id: &str) -> Result<(), String> {
        let Some(engine) = self.engine.as_mut() else { return Err("Runola has no library open".into()) };
        engine.trash(id).map_err(|e| format!("{e:#}"))?;
        self.removed_from_library(id);
        self.say("Moved to the trash from a terminal");
        Ok(())
    }

    /// Moves a meeting to the trash. Not while it is being recorded or written up.
    pub fn trash(&mut self, id: &str) {
        let Some(m) = self.meeting(id) else { return };
        if self.is_recording(id) || m.working() {
            return self.say("Wait until this meeting has finished recording and writing up.");
        }
        // Notes you typed that were never saved stay in Runola, not in the trash with the
        // meeting: say so first.
        if self.has_unsaved_notes(id) {
            let (title, id) = (m.title.clone(), id.to_string());
            self.confirm = Some(crate::ui::confirm::Confirm::new(
                "Move to the trash?",
                format!(
                    "The notes you typed in “{title}” were never saved. They stay in Runola, on Home, until you save, copy or discard them."
                ),
                "Move to the trash",
                move |s: &mut App, _: &mut rune::Tx| s.trash_now(&id),
            ));
            return;
        }
        self.trash_now(id);
    }

    fn trash_now(&mut self, id: &str) {
        let Some(m) = self.meeting(id) else { return };
        if self.is_recording(id) || m.working() {
            return self.say("Wait until this meeting has finished recording and writing up.");
        }
        if self.playback.as_ref().is_some_and(|p| p.id == id) {
            self.close_player();
        }
        let trashed = match self.engine.as_mut().map(|engine| engine.trash(id)) {
            Some(Err(e)) => return self.say(format!("Couldn’t delete the meeting: {e:#}")),
            Some(Ok(trashed)) => Some(trashed),
            None => None,
        };
        let Some(at) = self.meetings.iter().position(|m| m.id == id) else { return };
        let meeting = self.meetings.remove(at);
        let open = self.selected.as_deref() == Some(id);
        if open {
            self.selected = None;
        }
        self.invalidate_search();
        let undo = crate::overview::Undo::Trash(Box::new(InTrash { meeting, at, open, trashed }));
        self.say_undoably("Moved to the trash", undo);
    }

    /// Brings back a meeting moved to the trash, as it was, and opens it if it was open; the
    /// toast's Undo ([`App::undo`]) does this for the last one. The folder is moved back in the
    /// background, since finding it can mean reading the whole trash; the meeting returns when
    /// the engine says it is back ([`Update::Restored`]).
    pub fn untrash(&mut self, mut undo: InTrash) {
        // What it was opened from has done its job.
        self.peek = None;
        if let (Some(engine), Some(trashed)) = (&self.engine, undo.trashed.take()) {
            engine.restore(&undo.meeting.id, trashed);
            self.restoring = Some(undo);
            return;
        }
        self.put_back(undo);
    }

    fn put_back(&mut self, undo: InTrash) {
        let id = undo.meeting.id.clone();
        self.meetings.insert(undo.at.min(self.meetings.len()), undo.meeting);
        self.invalidate_search();
        if undo.open {
            self.select(&id);
        }
    }

    /// The open meeting's transcript as text: `[12:34] Priya: We ship on Friday.`
    pub fn transcript_text(&self) -> Option<String> {
        let m = self.open().filter(|m| !m.transcript.is_empty())?;
        let line = |t: &Turn| format!("[{:02}:{:02}] {}: {}\n", t.at / 60, t.at % 60, m.voice_name(t.voice), t.text);
        Some(m.transcript.iter().map(line).collect())
    }

    /// Without an engine: moves a meeting being written up to its next stage once its time is up.
    pub fn advance(&mut self) -> bool {
        let Some(ends) = self.stage_ends else { return false };
        if self.now < ends {
            return false;
        }
        let now = self.now;
        let mut next = None;
        for m in &mut self.meetings {
            if m.rewriting {
                (m.rewriting, m.names_changed) = (false, false);
                continue;
            }
            match m.stage {
                Stage::Transcribing => {
                    m.stage = Stage::Writing;
                    next = Some(now + 1.6);
                }
                Stage::Writing => {
                    m.stage = Stage::Done;
                    m.replacing_write_up = false;
                    m.names_changed = false;
                    crate::fixtures::write_up(m);
                }
                _ => {}
            }
        }
        self.stage_ends = next;
        if next.is_none() {
            self.tab = NotesTab::Notes;
            self.invalidate_search();
        }
        true
    }

    /// Saves the open meeting's title if it was edited. Renaming moves its folder, so it waits
    /// until the meeting is not being written up.
    pub fn commit_title(&mut self) {
        let Some(id) = self.selected.clone() else { return };
        let title = self.title.text.trim().to_string();
        let Some(m) = self.meetings.iter().find(|m| m.id == id) else { return };
        if title == m.title || m.working() {
            return;
        }
        let current = m.title.clone();
        if title.is_empty() {
            self.title = TextEdit::new(current);
            return;
        }
        // Whatever happens, the field ends up showing the saved title. Left showing something
        // else (a title saved without its colon, or one that couldn't be saved) it would count
        // as an unsaved edit and be committed again on every poll.
        if let Err(e) = self.retitle(&id, &title) {
            self.title = TextEdit::new(current);
            self.say(format!("Couldn’t rename the meeting: {e:#}"));
        }
    }

    /// Renames a meeting, which moves its folder, and follows it in the window. Returns its new
    /// folder name.
    pub fn retitle(&mut self, id: &str, title: &str) -> anyhow::Result<String> {
        let (new_id, title) = match &mut self.engine {
            Some(engine) => engine.rename(id, title)?,
            None => (id.to_string(), title.trim().to_string()),
        };
        self.follow_rename(id, &new_id, &title);
        if self.selected.as_deref() == Some(new_id.as_str()) && self.title.text.trim() != title {
            self.title = TextEdit::new(title);
        }
        Ok(new_id)
    }

    /// Follows a meeting whose folder was renamed, here or by its write-up. A title being typed
    /// for it is left alone, and saved over this one when it is done.
    fn follow_rename(&mut self, id: &str, new_id: &str, title: &str) {
        let mut old_title = None;
        if let Some(m) = self.meeting_mut(id) {
            old_title = Some(std::mem::replace(&mut m.title, title.to_string()));
            m.id = new_id.to_string();
            if let Some(dir) = &mut m.dir {
                dir.set_file_name(new_id);
            }
        }
        if let Some(live) = self.live.as_mut().filter(|l| l.id == id) {
            live.id = new_id.to_string();
        }
        if let Some(playback) = self.playback.as_mut().filter(|p| p.id == id) {
            playback.id = new_id.to_string();
        }
        if self.selected.as_deref() == Some(id) {
            self.selected = Some(new_id.to_string());
            if old_title.is_some_and(|old| self.title.text.trim() == old) {
                self.title = TextEdit::new(title);
            }
        }
        self.invalidate_search();
    }

    /// Gives the voice being renamed its new name.
    pub fn commit_rename(&mut self) {
        let Some(renaming) = self.renaming.take() else { return };
        self.name_voice(renaming.voice, &renaming.edit.text);
    }

    /// Calls a voice in the open meeting by the name the transcript suggests for it.
    pub fn accept_guess(&mut self, voice: usize) {
        let Some(name) = self.open().and_then(|m| m.guess(Voice::Other(voice))).map(|g| g.name.clone()) else {
            return;
        };
        self.renaming = None;
        self.name_voice(voice, &name);
    }

    /// Names a voice in the open meeting, everywhere it speaks. An empty name unnames it.
    fn name_voice(&mut self, index: usize, name: &str) {
        let Some(id) = self.selected.clone() else { return };
        if self.meeting(&id).is_some_and(Meeting::working) {
            // The write-up saves the meeting's details as it read them, which would undo this.
            return self.say("Names can be changed once the notes are written.");
        }
        let name = name.trim().to_string();
        if self.meeting(&id).and_then(|m| m.others.get(index)) == Some(&name) {
            return;
        }
        let outdated = match self.engine.as_ref().map(|engine| engine.rename_speaker(&id, index, &name)) {
            Some(Err(e)) => return self.say(format!("Couldn’t save the name: {e:#}")),
            Some(Ok(outdated)) => outdated,
            None => true,
        };
        if let Some(m) = self.meeting_mut(&id) {
            match name.is_empty() {
                true => m.speakers.remove(&Voice::Other(index).id()),
                false => m.speakers.insert(Voice::Other(index).id(), name.clone()),
            };
            if let Some(slot) = m.others.get_mut(index) {
                *slot = name;
            }
            m.names_changed = outdated && m.stage == Stage::Done && !m.markdown.is_empty();
            m.guess_names();
        }
        self.invalidate_search();
    }

    /// Writes the open meeting's notes again from the transcript as it is now named, keeping
    /// the transcript itself.
    pub fn rewrite_notes(&mut self, id: &str) {
        if let Some(target) = self.meeting_job(id) {
            self.rewrite_notes_with(target);
        }
    }

    pub(crate) fn rewrite_notes_with(&mut self, target: runola_core::pipeline::MeetingJob) {
        let id = target.folder.as_str();
        if !self.ready_to_replace_notes(id) {
            return;
        }
        let Some(m) = self.meetings.iter_mut().find(|m| m.id == id) else { return };
        if m.working() || m.stage != Stage::Done {
            return;
        }
        // The notes and transcript on screen stay until the new notes arrive, and stay if they don't.
        m.problem = None;
        m.write_up_stopped = false;
        m.rewriting = true;
        self.renaming = None;
        match &self.engine {
            Some(engine) => engine.rewrite_notes(target),
            None => self.stage_ends = Some(self.now + 1.6),
        }
    }

    /// Opens the open meeting's finished notes for editing, as Markdown.
    pub fn edit_notes(&mut self) {
        let Some(m) = self.open().filter(|m| m.stage == Stage::Done && !m.working()) else { return };
        if self.unsaved_of(m).is_some() {
            return self.say("Resolve the waiting notes before editing this meeting.");
        }
        let owner = unsaved::Owner::from(m);
        let mut edit = TextEdit::new(m.markdown.clone());
        edit.focused = true;
        let (saved, before, was_edited) = (m.markdown.clone(), m.markdown.clone(), m.edited);
        self.editing = Some(NotesEdit { id: m.id.clone(), edit, saved, before, was_edited });
        self.editor_owner = Some(owner);
    }

    /// Saves the notes being edited if they changed since they were last saved. When it can't,
    /// the reason is said and returned, and the editor keeps its text.
    pub fn save_edited_notes(&mut self) -> Result<(), String> {
        let Some(editing) = &self.editing else { return Ok(()) };
        let waiting = self
            .editor_owner
            .as_ref()
            .and_then(|owner| self.unsaved.get(&owner.uid))
            .is_some_and(|draft| matches!(draft.file, NotesFile::Finished { .. }));
        if editing.edit.text == editing.saved && !waiting {
            return Ok(());
        }
        let (id, text) = (editing.id.clone(), editing.edit.text.clone());
        let saved = self.set_markdown(&id, &text, true);
        if (saved.is_ok() || saved.as_ref().is_err_and(|e| e.is::<NotesPublished>()))
            && let Some(editing) = &mut self.editing
        {
            editing.saved = text;
        }
        if let Err(e) = saved {
            let why = format!("{e:#}");
            self.say(format!("Couldn’t save the notes: {why}"));
            return Err(why);
        }
        Ok(())
    }

    /// Saves the notes being edited and stops editing them. If they can't be saved the editor
    /// stays open with what was typed.
    pub fn finish_editing_notes(&mut self) -> Result<(), String> {
        self.save_edited_notes()?;
        self.editing = None;
        self.editor_owner = None;
        Ok(())
    }

    /// Whether meeting `id`'s finished notes were changed by hand: saved so, or typed in the
    /// editor and not saved yet.
    pub fn has_note_edits(&self, id: &str) -> bool {
        self.meeting(id).is_some_and(|m| m.edited)
            || self.editing.as_ref().is_some_and(|e| e.id == id && e.edit.text != e.before)
    }

    /// Saves and closes the editor if it holds this meeting's notes, which are about to be
    /// replaced. False, with the reason said, when they can't be saved: nothing is replaced then.
    fn ready_to_replace_notes(&mut self, id: &str) -> bool {
        if self.editing.as_ref().is_some_and(|e| e.id == id) && self.finish_editing_notes().is_err() {
            return false;
        }
        if self.has_unsaved_notes(id) {
            self.say("Resolve the waiting notes before replacing this meeting’s notes.");
            return false;
        }
        true
    }

    /// Stops editing and puts the notes back as they were before.
    pub fn discard_note_edits(&mut self) {
        let Some(editing) = &self.editing else { return };
        let owner = self.editor_owner.clone().or_else(|| self.meeting(&editing.id).map(unsaved::Owner::from));
        if let Some(owner) = &owner
            && self
                .unsaved
                .get(&owner.uid)
                .is_none_or(|u| u.recovered_on.is_none() && matches!(u.file, NotesFile::Finished { .. }))
            && !self.revoke_unsaved(&owner.uid)
        {
            return;
        }

        let editing = self.editing.take().unwrap();
        self.editor_owner = None;
        if editing.saved != editing.before
            && let Some(owner) = owner
            && let Err(e) =
                self.save_current_notes(owner, NotesFile::Finished { edited: editing.was_edited }, &editing.before)
        {
            self.say(format!("Couldn’t put the notes back: {e:#}"));
        }
    }

    /// Replaces a meeting's finished notes, on disk and on screen.
    fn set_markdown(&mut self, id: &str, markdown: &str, edited: bool) -> anyhow::Result<()> {
        let owner = self.editor_owner.clone().or_else(|| self.meeting(id).map(unsaved::Owner::from));
        let Some(owner) = owner else { return Err(NotesMeetingGone.into()) };
        self.save_current_notes(owner, NotesFile::Finished { edited }, markdown)?;
        Ok(())
    }

    /// Only the window initiates writes. A retry never carries a snapshot to another thread.
    pub fn save_pad(&mut self) {
        let Some(live) = &self.live else { return };
        let Some(owner) = self.pad_owner.clone().or_else(|| self.meeting(&live.id).map(unsaved::Owner::from)) else {
            return;
        };
        let waiting = self.unsaved.get(&owner.uid).is_some_and(|draft| draft.file == NotesFile::Pad);
        if self.pad.text == self.pad_saved && !waiting {
            return;
        }
        let text = self.pad.text.clone();
        let saved = self.save_current_notes(owner, NotesFile::Pad, &text);
        if saved.is_ok() || saved.as_ref().is_err_and(|e| e.is::<NotesPublished>()) {
            self.pad_saved = text;
        }
        if let Err(why) = saved
            && !waiting
        {
            self.say(format!("Couldn’t save your notes: {why:#}"));
        }
    }

    pub fn retry_unsaved_now(&mut self, uid: &str) {
        self.resolve_unsaved(uid, false);
    }

    pub fn append_recovered(&mut self, uid: &str) {
        self.resolve_unsaved(uid, true);
    }

    fn resolve_unsaved(&mut self, uid: &str, recovered: bool) {
        let Some(u) = self.unsaved.get(uid) else { return };
        if u.gone || u.recovered_on.is_some() != recovered {
            return;
        }
        if !recovered
            && u.file == NotesFile::Pad
            && self.live.is_some()
            && self.pad_owner.as_ref().is_some_and(|owner| owner.uid == uid)
        {
            self.save_pad();
            return;
        }
        if !recovered
            && matches!(u.file, NotesFile::Finished { .. })
            && self.editing.is_some()
            && self.editor_owner.as_ref().is_some_and(|owner| owner.uid == uid)
        {
            let _ = self.save_edited_notes();
            return;
        }
        let Some(engine) = &self.engine else { return };
        let revision = self.note_revisions.entry(uid.into()).or_default();
        let ticket = revision.advance();
        let file = match (recovered, u.file) {
            (true, NotesFile::Finished { .. }) => NotesFile::Finished { edited: true },
            _ => u.file,
        };
        let result = engine.write_notes(uid, &u.id, file, || {
            let u = self.unsaved.get(uid)?;
            revision.is_current(ticket).then(|| match &u.recovered_on {
                Some(date) => NotesChange::Append { text: &u.text, date },
                None => NotesChange::Replace(&u.text),
            })
        });
        match result {
            Ok(outcome @ (NotesWritten::Saved | NotesWritten::AlreadySaved)) => {
                self.drop_unsaved(uid);
                self.refresh();
                if let Some(id) = self.meetings.iter().find(|m| m.uid == uid).map(|m| m.id.clone())
                    && self.selected.as_deref() == Some(id.as_str())
                {
                    self.apply(Update::Elsewhere(id));
                }
                self.invalidate_search();
                if recovered {
                    self.resume_after_recovery(uid);
                    self.say(if outcome == NotesWritten::AlreadySaved {
                        "These notes are already saved"
                    } else {
                        "Recovered notes added"
                    });
                }
            }
            Ok(NotesWritten::Superseded) => {}
            Err(why) => {
                let u = self.unsaved.get_mut(uid).unwrap();
                u.gone = why.is::<NotesMeetingGone>();
                u.why = format!("{why:#}");
                if let Some(published) = why.downcast_ref::<NotesPublished>() {
                    self.show_published_notes(uid, file, &published.text, false);
                }
            }
        }
    }

    /// Writes the buffers to disk once more, here and now, as Runola quits.
    pub fn flush_unsaved(&mut self) {
        let uids: Vec<String> = self
            .unsaved
            .iter()
            .filter(|(_, u)| u.recovered_on.is_none() && !u.gone)
            .map(|(uid, _)| uid.clone())
            .collect();
        for uid in uids {
            self.retry_unsaved_now(&uid);
        }
    }

    /// Writes remaining buffers, reporting failure so quit can be deferred.
    pub fn keep_recovery_files(&mut self) -> bool {
        let Some(dir) = &self.state_dir else { return self.unsaved.is_empty() };
        let mut all_saved = true;
        for (uid, u) in &mut self.unsaved {
            if let Err(e) = unsaved::keep(dir, uid, u) {
                log::warn!("couldn't keep the unsaved notes of {}: {e:#}", u.title);
                all_saved = false;
            }
        }
        all_saved
    }

    pub fn can_quit_with_notes(&mut self) -> bool {
        self.save_pad();
        let _ = self.save_edited_notes();
        self.flush_unsaved();
        if self.keep_recovery_files() {
            return true;
        }
        self.confirm = Some(crate::ui::confirm::Confirm::new(
            "These notes can’t be saved anywhere",
            "Runola couldn’t save the notes to the meeting or make a recovery copy. Copy them before quitting, or keep Runola open.",
            "Quit anyway",
            |_, tx| tx.quit(),
        ).with_copy(|s, tx| {
            let all: Vec<_> = s.unsaved.values().map(|u| format!("{}\n\n{}", u.title, u.text)).collect();
            tx.copy(all.join("\n\n---\n\n"));
        }));
        crate::desktop::run(crate::desktop::Command::Show);
        false
    }

    /// Brings back the buffers a Runola that quit left in recovery files: on their meeting if it
    /// is in the library, else for Home to offer.
    #[cfg(test)]
    pub fn restore_unsaved_notes(&mut self) {
        let Some(dir) = self.state_dir.as_deref() else { return };
        let (found, unreadable) = unsaved::recovered(dir);
        self.install_recovered_notes(found, unreadable);
    }

    pub fn install_recovered_notes(&mut self, found: Vec<unsaved::Recovered>, unreadable: usize) {
        self.unreadable_recovery = unreadable;
        for unsaved::Recovered { uid, mut buffer } in found {
            let here = self.meetings.iter().find(|m| m.uid == uid);
            buffer.gone = here.is_none();
            if let Some(meeting) = here {
                buffer.id = meeting.id.clone();
            }
            self.unsaved.entry(uid).or_insert(buffer);
        }
    }

    pub(crate) fn sync_unsaved_targets(&mut self) {
        for (uid, buffer) in &mut self.unsaved {
            let here = self.meetings.iter().find(|m| &m.uid == uid);
            buffer.gone = here.is_none();
            if let Some(meeting) = here {
                buffer.id.clone_from(&meeting.id);
            }
        }
    }

    /// Whether the notes of the meeting in folder `id` are waiting for a save that has been
    /// failing: the buffer is kept apart from the page, so this holds however the page changes.
    pub fn has_unsaved_notes(&self, id: &str) -> bool {
        self.meeting(id).is_some_and(|m| self.unsaved.contains_key(&m.uid))
    }

    /// The unsaved notes of `m`, if it has any.
    pub fn unsaved_of(&self, m: &Meeting) -> Option<&Unsaved> {
        self.unsaved.get(&m.uid)
    }

    /// Lets go of a buffer: it was saved or discarded.
    pub(crate) fn drop_unsaved(&mut self, uid: &str) {
        if let Some(revision) = self.note_revisions.get(uid) {
            revision.advance();
        }
        if let Some(u) = self.unsaved.remove(uid)
            && let Some(recovery) = &u.recovery
            && let Err(e) = unsaved::forget(recovery)
        {
            self.say(format!("The recovery copy could not be removed: {e:#}"));
        }
    }

    pub fn current_unsaved_text(&mut self, uid: &str) -> Option<&str> {
        let u = self.unsaved.get_mut(uid)?;
        if u.recovered_on.is_none() {
            match u.file {
                NotesFile::Pad
                    if self.live.is_some() && self.pad_owner.as_ref().is_some_and(|owner| owner.uid == uid) =>
                {
                    u.text.clone_from(&self.pad.text);
                }
                NotesFile::Finished { .. } if self.editor_owner.as_ref().is_some_and(|owner| owner.uid == uid) => {
                    if let Some(editor) = &self.editing {
                        u.text.clone_from(&editor.edit.text);
                    }
                }
                _ => {}
            }
        }
        Some(&u.text)
    }

    /// An explicit discard is complete only when its owned recovery copy is gone.
    fn revoke_unsaved(&mut self, uid: &str) -> bool {
        if let Some(u) = self.unsaved.get_mut(uid)
            && let Some(recovery) = &u.recovery
        {
            if let Err(e) = unsaved::forget(recovery) {
                self.say(format!("The recovery copy could not be removed: {e:#}"));
                return false;
            }
            u.recovery = None;
        }
        self.drop_unsaved(uid);
        true
    }

    pub fn discard_unsaved(&mut self, uid: &str) -> bool {
        let Some(u) = self.unsaved.get(uid) else { return true };
        let (recovered, file) = (u.recovered_on.is_some(), u.file);
        if !self.revoke_unsaved(uid) {
            return false;
        }
        if recovered {
            self.resume_after_recovery(uid);
        } else {
            match file {
                NotesFile::Pad
                    if self.live.is_some() && self.pad_owner.as_ref().is_some_and(|owner| owner.uid == uid) =>
                {
                    self.pad.text.clone_from(&self.pad_saved);
                }
                NotesFile::Finished { .. } if self.editor_owner.as_ref().is_some_and(|owner| owner.uid == uid) => {
                    if let Some(editor) = &mut self.editing {
                        editor.edit.text.clone_from(&editor.saved);
                    }
                }
                _ => {}
            }
        }
        true
    }

    /// Makes a meeting of notes whose own meeting is gone, and opens it.
    pub fn save_unsaved_as_new(&mut self, uid: &str) {
        self.current_unsaved_text(uid);
        let Some(u) = self.unsaved.get(uid).filter(|u| u.gone) else { return };
        let made = match &self.engine {
            Some(engine) if engine.can_save_notes_as_new(uid, &u.id) => {
                // Always kept from assistants: the flag saved with the buffer can be older than the
                // meeting's last word on it (hidden after the save failed, or from a terminal),
                // and showing a meeting again is one menu item, while unsending notes is not.
                engine.save_as_new_meeting(&u.title, &u.text, true)
            }
            Some(_) => return self.say("The original meeting may still be here. Refresh the library and try again."),
            None => Err(anyhow::anyhow!("this is a preview")),
        };
        match made {
            Ok(id) => {
                if self.live.is_some() && self.pad_owner.as_ref().is_some_and(|owner| owner.uid == uid) {
                    self.pad_saved.clone_from(&self.pad.text);
                }
                if self.editor_owner.as_ref().is_some_and(|owner| owner.uid == uid) {
                    self.editing = None;
                    self.editor_owner = None;
                }
                self.drop_unsaved(uid);
                self.refresh();
                self.select(&id);
                self.say("Saved as a new meeting, kept from assistants");
            }
            Err(e) => self.say(format!("Couldn’t save it as a new meeting: {e:#}")),
        }
    }

    fn save_current_notes(&mut self, owner: unsaved::Owner, file: NotesFile, text: &str) -> anyhow::Result<()> {
        let uid = &owner.uid;
        anyhow::ensure!(
            self.unsaved.get(uid).is_none_or(|u| {
                u.recovered_on.is_none() && std::mem::discriminant(&u.file) == std::mem::discriminant(&file)
            }),
            "resolve the recovered notes first"
        );
        if let Some(u) = self.unsaved.get_mut(uid).filter(|u| u.gone) {
            u.text = text.into();
            return Err(NotesMeetingGone.into());
        }
        let hidden = self.meetings.iter().find(|m| m.uid == *uid).map(|m| m.kept).or(owner.hidden);
        let revision = self.note_revisions.entry(uid.clone()).or_default();
        let ticket = revision.advance();
        let saved = self.engine.as_ref().map_or(Ok(NotesWritten::Saved), |engine| {
            engine
                .write_notes(uid, &owner.id, file, || revision.is_current(ticket).then_some(NotesChange::Replace(text)))
        });
        match saved {
            Ok(NotesWritten::Saved | NotesWritten::AlreadySaved) => {
                self.drop_unsaved(uid);
                self.show_published_notes(uid, file, text, true);
                Ok(())
            }
            Err(why) => {
                let gone = why.is::<NotesMeetingGone>();
                let u = self
                    .unsaved
                    .entry(uid.clone())
                    .or_insert_with(|| Unsaved::new(&owner.id, &owner.title, text, "", gone));
                (u.text, u.why, u.gone, u.hidden, u.file) = (text.into(), format!("{why:#}"), gone, hidden, file);
                if let Some(published) = why.downcast_ref::<NotesPublished>() {
                    self.show_published_notes(uid, file, &published.text, false);
                }
                Err(why)
            }
            Ok(NotesWritten::Superseded) => anyhow::bail!("a newer version of the notes is waiting"),
        }
    }

    fn show_published_notes(&mut self, uid: &str, file: NotesFile, text: &str, complete: bool) {
        if let Some(m) = self.meetings.iter_mut().find(|m| m.uid == uid) {
            match file {
                NotesFile::Pad => m.notes = text.into(),
                NotesFile::Finished { edited } => {
                    m.markdown = text.into();
                    m.read_doc();
                    // Until the flag is saved, keep treating visible hand edits as edits.
                    m.edited = edited || (m.edited && !complete);
                }
            }
        }
        self.invalidate_search();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn wait_for_search_open(app: &mut App, ready: &std::sync::mpsc::Receiver<()>) {
        let until = Instant::now() + Duration::from_secs(5);
        while app.pending_search_open.is_some() && !crate::palette::poll_top_hit(app) {
            ready.recv_timeout(until.saturating_duration_since(Instant::now())).unwrap();
        }
    }

    /// A library whose meeting folder can be made unwritable and writable again.
    #[cfg(unix)]
    fn library_with_two_meetings() -> (tempfile::TempDir, App, String, String) {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::Permissions::from_mode(0o755);
        let dir = tempfile::tempdir().unwrap();
        let library = runola_core::store::Library::open(dir.path().join("Runola")).unwrap();
        let stamp = |s: &str| s.parse::<jiff::ZonedDateTime>().unwrap();
        let (a, b) = (
            library.create("First", stamp("2026-11-10T09:00:00-05:00[America/Toronto]")).unwrap(),
            library.create("Second", stamp("2026-11-10T10:00:00-05:00[America/Toronto]")).unwrap(),
        );
        let engine = Engine::on_library(library, Arc::new(|| {}));
        let app = App { meetings: engine.meetings().unwrap(), engine: Some(engine), ..App::default() };
        (dir, app, a.id(), b.id())
    }

    #[cfg(unix)]
    fn recording(id: &str) -> Live {
        Live {
            id: id.into(),
            base: 0.0,
            since: 0.0,
            mic: 0.0,
            system: 0.0,
            heard: Default::default(),
            source: None,
            problems: Vec::new(),
            alerts: Default::default(),
            call_ended: false,
            started_by: None,
            rough: None,
            rough_away: None,
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_save_of_edited_notes_is_still_an_edit_that_nothing_may_discard() {
        use std::os::unix::fs::PermissionsExt as _;
        let (dir, mut app, first, second) = library_with_two_meetings();
        let folder = dir.path().join("Runola").join(&first);
        let set = |mode| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap();
        // Finished notes, on disk and on screen.
        app.engine.as_ref().unwrap().save_enhanced(&first, "## Pricing\n- $12 a seat", false).unwrap();
        app.select(&first);
        app.meeting_mut(&first).unwrap().stage = Stage::Done;
        app.meeting_mut(&first).unwrap().markdown = "## Pricing\n- $12 a seat".into();
        app.edit_notes();
        app.editing.as_mut().unwrap().edit = TextEdit::new("## Pricing\n- $15 a seat");
        set(0o555);
        if std::fs::write(folder.join("probe"), "").is_ok() {
            set(0o755);
            return; // running as someone who can write anywhere
        }
        assert!(app.save_edited_notes().is_err());
        assert!(!app.meeting(&first).unwrap().edited, "nothing reached the disk");
        assert!(app.has_note_edits(&first), "but the editor holds an edit");
        // Write up again asks (here: stops), and never replaces them.
        let replaced = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = replaced.clone();
        crate::ui::actions::unless_edited(&mut app, &mut rune::Tx::default(), &first, "more", move |_, _| {
            seen.set(true)
        });
        assert!(!replaced.get(), "the replacement didn't run over an edit that wasn't saved");
        assert_eq!(app.editing.as_ref().unwrap().edit.text, "## Pricing\n- $15 a seat");
        app.write_up_again(&first);
        app.rewrite_notes(&first);
        assert!(app.editing.is_some() && !app.meeting(&first).unwrap().working(), "neither started");
        // Leaving for another meeting stays put.
        app.select(&second);
        assert_eq!(app.selected.as_deref(), Some(first.as_str()));
        assert!(app.finish_editing_notes().is_err() && app.editing.is_some());
        // Once the disk takes it, it is an edit like any, and asks.
        set(0o755);
        app.save_edited_notes().unwrap();
        assert!(app.meeting(&first).unwrap().edited);
        crate::ui::actions::unless_edited(&mut app, &mut rune::Tx::default(), &first, "more", {
            let seen = replaced.clone();
            move |_, _| seen.set(true)
        });
        assert!(!replaced.get(), "it asks first");
    }

    #[cfg(unix)]
    #[test]
    fn notes_that_could_not_be_saved_are_kept_retried_and_never_cleared() {
        use std::os::unix::fs::PermissionsExt as _;
        let (dir, mut app, first, second) = library_with_two_meetings();
        let folder = dir.path().join("Runola").join(&first);
        let set = |mode| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap();
        if std::fs::write(folder.join("probe"), "").is_ok() && {
            set(0o555);
            let writable = std::fs::write(folder.join("probe2"), "").is_ok();
            set(0o755);
            writable
        } {
            return; // running as someone who can write anywhere
        }
        // Recording the first meeting, and the folder stops taking writes.
        app.select(&first);
        app.live = Some(recording(&first));
        app.pad = TextEdit::new("the important point");
        set(0o555);
        app.save_pad();
        assert!(app.has_unsaved_notes(&first), "the failure is kept in a buffer of its own");
        assert_eq!(app.pad.text, "the important point");
        // Stopping can't save either: the text stays in the buffer, apart from the page.
        app.stop();
        let m = app.meeting(&first).unwrap();
        assert_eq!(app.unsaved_of(m).map(|u| u.text.as_str()), Some("the important point"));
        // Another meeting opening releases pages: this one is kept.
        app.select(&second);
        app.release_pages(Some(&second));
        let m = app.meeting(&first).unwrap();
        assert!(m.loaded && m.notes == "the important point", "an unsaved page is never released");
        // Starting another recording isn't held up by it: whatever it says, it isn't about them.
        app.start();
        assert!(app.toast.as_ref().is_none_or(|(t, _)| !t.contains("aren’t saved yet")), "{:?}", app.toast);
        assert!(app.has_unsaved_notes(&first), "and the buffer is as it was");
        // Writing it up would read the older notes from disk: it saves first too, and refuses.
        app.write_up(&first);
        assert!(!app.meeting(&first).unwrap().working());
        // The folder comes back: the next try saves it, and the page is let go.
        set(0o755);
        app.retry_unsaved_now(&app.meeting(&first).unwrap().uid.clone());
        assert!(!app.has_unsaved_notes(&first));
        assert_eq!(std::fs::read_to_string(folder.join("notes.md")).unwrap(), "the important point");
        app.release_pages(Some(&second));
        assert!(!app.meeting(&first).unwrap().loaded, "once saved it is released like any other");
    }

    /// The state a window with unsaved notes of `roadmap` is in, with no engine to save them.
    fn with_unsaved_roadmap() -> (App, String) {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        let uid = app.meeting("roadmap").unwrap().uid.clone();
        app.unsaved
            .insert(uid.clone(), Unsaved::new("roadmap", "Q1 roadmap", "the important point", "disk full", false));
        (app, uid)
    }

    #[test]
    fn a_new_recording_starts_with_an_empty_pad_while_another_meetings_notes_wait() {
        let (mut app, uid) = with_unsaved_roadmap();
        app.pad = TextEdit::new("what was typed before");
        app.start();
        assert!(app.live.is_some(), "recording isn't held up: {:?}", app.toast);
        assert_eq!(app.pad.text, "", "the new recording has a pad of its own");
        let m = app.meeting("roadmap").unwrap();
        assert_eq!(app.unsaved_of(m).map(|u| u.text.as_str()), Some("the important point"), "the old buffer is intact");
        assert!(app.unsaved.contains_key(&uid));
        // Opening other meetings and the page of the one with notes waiting go on as usual.
        app.select("dana");
        app.select("roadmap");
        assert!(app.unsaved.contains_key(&uid));
    }

    #[test]
    fn what_cannot_be_saved_is_only_discarded_when_asked_and_then_it_is_gone() {
        let (mut app, uid) = with_unsaved_roadmap();
        let tx = &mut rune::Tx::default();
        crate::ui::actions::copy_unsaved(&mut app, tx, &uid);
        assert_eq!(app.toast.as_ref().map(|(t, _)| t.as_str()), Some("Notes copied"));
        crate::ui::actions::ask_discard_unsaved(&mut app, tx, &uid, true);
        assert!(
            app.unsaved[&uid].asking_discard && app.unsaved[&uid].text == "the important point",
            "asking changes nothing"
        );
        crate::ui::actions::ask_discard_unsaved(&mut app, tx, &uid, false);
        assert!(!app.unsaved[&uid].asking_discard);
        crate::ui::actions::discard_unsaved(&mut app, tx, &uid);
        assert!(app.unsaved.is_empty());
    }

    #[test]
    fn notes_that_still_cannot_be_saved_at_quit_come_back_at_the_next_launch() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, uid) = with_unsaved_roadmap();
        app.state_dir = Some(dir.path().to_path_buf());
        app.keep_recovery_files();
        // The next launch: the meeting is in the library, so the buffer is on it.
        let mut next =
            App { meetings: crate::fixtures::library(), state_dir: Some(dir.path().to_path_buf()), ..App::default() };
        next.restore_unsaved_notes();
        assert_eq!(next.unsaved[&uid].text, "the important point");
        assert!(!next.unsaved[&uid].gone);
        // Or it isn't, and the buffer stands alone, for Home to offer.
        let mut elsewhere = App { state_dir: Some(dir.path().to_path_buf()), ..App::default() };
        elsewhere.restore_unsaved_notes();
        assert!(elsewhere.unsaved[&uid].gone);
        // Discarding removes the file; nothing comes back after that.
        elsewhere.drop_unsaved(&uid);
        let mut after = App { state_dir: Some(dir.path().to_path_buf()), ..App::default() };
        after.restore_unsaved_notes();
        assert!(after.unsaved.is_empty());
    }

    #[test]
    fn notes_of_a_meeting_whose_folder_is_gone_can_be_made_a_new_meeting() {
        let (dir, mut app, first, _) = library_with_two_meetings();
        let uid = app.meeting(&first).unwrap().uid.clone();
        std::fs::remove_dir_all(dir.path().join("Runola").join(&first)).unwrap();
        app.unsaved.insert(uid.clone(), Unsaved::new(&first, "First", "ship friday", "gone", true));
        app.save_unsaved_as_new(&uid);
        assert!(app.unsaved.is_empty(), "{:?}", app.toast);
        let id = app.selected.clone().unwrap();
        assert!(app.meeting(&id).is_some() && id != first, "the library has it now, and opens it");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("Runola").join(&id).join("enhanced.md")).unwrap(),
            "ship friday"
        );
        assert_eq!(app.open().unwrap().stage, Stage::Done);
        assert!(!app.open().unwrap().interrupted);
    }

    #[test]
    fn save_as_new_keeps_notes_hidden_when_the_source_flag_is_unknown() {
        let (dir, mut app, first, _) = library_with_two_meetings();
        let uid = app.meeting(&first).unwrap().uid.clone();
        std::fs::remove_dir_all(dir.path().join("Runola").join(&first)).unwrap();
        app.unsaved.insert(uid.clone(), Unsaved::new(&first, "First", "private", "gone", true));
        app.save_unsaved_as_new(&uid);
        assert!(app.open().unwrap().kept, "legacy recovery with unknown privacy must stay hidden");
    }

    #[test]
    fn save_as_new_is_kept_from_assistants_whatever_the_recovery_file_says() {
        for hidden in [false, true] {
            let (dir, mut app, first, _) = library_with_two_meetings();
            let uid = app.meeting(&first).unwrap().uid.clone();
            let mut buffer = Unsaved::new(&first, "First", "important", "gone", true);
            // What the meeting was when the save failed. It may have been hidden since.
            buffer.hidden = Some(hidden);
            app.unsaved.insert(uid.clone(), buffer);
            app.state_dir = Some(dir.path().into());
            assert!(app.keep_recovery_files());
            app.unsaved.clear();
            std::fs::remove_dir_all(dir.path().join("Runola").join(&first)).unwrap();
            app.refresh();
            app.restore_unsaved_notes();
            app.save_unsaved_as_new(&uid);
            assert!(app.open().unwrap().kept, "saved as visible from a flag that said {hidden}");
            assert_eq!(app.open().unwrap().markdown, "important");
        }
    }

    #[test]
    fn quit_cannot_discard_notes_when_the_state_folder_is_unwritable() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _) = with_unsaved_roadmap();
        let state = dir.path().join("state");
        std::fs::write(&state, "").unwrap();
        app.state_dir = Some(state);
        assert!(!app.can_quit_with_notes());
        assert!(app.confirm.is_some(), "the window must offer a way to copy the last copy");
    }

    /// Notes of the first meeting that the disk wouldn't take, in a library on a temp dir.
    #[cfg(unix)]
    fn with_unsaved_first() -> (tempfile::TempDir, App, String, String, String) {
        let (dir, mut app, first, second) = library_with_two_meetings();
        let uid = app.meeting(&first).unwrap().uid.clone();
        app.unsaved.insert(uid.clone(), Unsaved::new(&first, "First", "the important point", "disk full", false));
        (dir, app, first, second, uid)
    }

    #[cfg(unix)]
    fn recovery_leaves_disk_alone(replace_folder: bool) {
        let (dir, mut app, first, second, uid) = with_unsaved_first();
        let root = dir.path().join("Runola");
        if replace_folder {
            std::fs::rename(root.join(&first), root.join("elsewhere")).unwrap();
            std::fs::rename(root.join(&second), root.join(&first)).unwrap();
        }
        let notes = root.join(&first).join("notes.md");
        std::fs::write(&notes, "newer on disk").unwrap();
        app.state_dir = Some(dir.path().into());
        app.keep_recovery_files();
        app.unsaved.clear();
        app.refresh();
        app.restore_unsaved_notes();
        app.flush_unsaved();
        assert_eq!(std::fs::read_to_string(&notes).unwrap(), "newer on disk");
        assert!(app.unsaved.contains_key(&uid));
        app.append_recovered(&uid);
        assert!(!app.unsaved.contains_key(&uid));
        if replace_folder {
            assert_eq!(std::fs::read_to_string(notes).unwrap(), "newer on disk");
            assert!(std::fs::read_to_string(root.join("elsewhere/notes.md")).unwrap().ends_with("the important point"));
        } else {
            let merged = std::fs::read_to_string(notes).unwrap();
            assert!(merged.starts_with("newer on disk\n\nRecovered notes from "));
            assert!(merged.ends_with("\n\nthe important point"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn recovery_does_not_overwrite_newer_notes() {
        recovery_leaves_disk_alone(false);
    }

    #[cfg(unix)]
    #[test]
    fn recovery_does_not_write_into_a_reused_folder() {
        recovery_leaves_disk_alone(true);
    }

    #[cfg(unix)]
    #[test]
    fn recovery_leaves_a_suffix_folder_alone_when_its_uid_changed() {
        let (dir, mut app, first, second, uid) = with_unsaved_first();
        let root = dir.path().join("Runola");
        let suffix = format!("{first} (2)");
        std::fs::rename(root.join(&first), dir.path().join("outside")).unwrap();
        std::fs::rename(root.join(&second), root.join(&suffix)).unwrap();
        let notes = root.join(&suffix).join("notes.md");
        std::fs::write(&notes, "somebody else's notes").unwrap();
        app.unsaved.get_mut(&uid).unwrap().id = suffix;
        app.state_dir = Some(dir.path().into());
        assert!(app.keep_recovery_files());
        app.unsaved.clear();
        app.refresh();
        app.restore_unsaved_notes();
        assert!(app.unsaved[&uid].gone);
        app.flush_unsaved();
        app.append_recovered(&uid);
        assert!(app.unsaved.contains_key(&uid));
        assert_eq!(std::fs::read_to_string(notes).unwrap(), "somebody else's notes");
    }

    #[cfg(unix)]
    #[test]
    fn appending_an_already_saved_recovery_does_not_duplicate_it() {
        let (dir, mut app, first, _, uid) = with_unsaved_first();
        let path = dir.path().join("Runola").join(first).join("notes.md");
        let text = "already on disk\n\nthe important point";
        std::fs::write(&path, text).unwrap();
        app.state_dir = Some(dir.path().into());
        assert!(app.keep_recovery_files());
        app.unsaved.clear();
        app.restore_unsaved_notes();
        app.append_recovered(&uid);
        assert!(!app.unsaved.contains_key(&uid));
        assert_eq!(std::fs::read_to_string(path).unwrap(), text);
        assert_eq!(app.toast.unwrap().0, "These notes are already saved");
    }

    #[cfg(unix)]
    #[test]
    fn recovered_editor_text_is_added_to_finished_notes_and_not_the_pad() {
        let (dir, mut app, first, _, uid) = with_unsaved_first();
        let folder = dir.path().join("Runola").join(&first);
        let pad = folder.join("notes.md");
        let finished = folder.join("enhanced.md");
        std::fs::write(&pad, "the notepad").unwrap();
        std::fs::write(&finished, "newer finished notes").unwrap();
        app.unsaved.get_mut(&uid).unwrap().file = NotesFile::Finished { edited: false };
        app.state_dir = Some(dir.path().into());
        assert!(app.keep_recovery_files());
        app.unsaved.clear();
        app.restore_unsaved_notes();
        app.append_recovered(&uid);
        assert!(!app.unsaved.contains_key(&uid));
        assert_eq!(std::fs::read_to_string(pad).unwrap(), "the notepad");
        let saved = std::fs::read_to_string(finished).unwrap();
        assert!(saved.starts_with("newer finished notes\n\nRecovered notes from "));
        assert!(saved.ends_with("the important point"));
        assert!(runola_core::store::Meeting::load(folder).unwrap().meta.notes_edited);
    }

    #[cfg(unix)]
    #[test]
    fn reverting_the_editor_to_saved_text_clears_the_older_failed_draft() {
        let (dir, mut app, first, _) = library_with_two_meetings();
        let folder = dir.path().join("Runola").join(&first);
        let uid = app.meeting(&first).unwrap().uid.clone();
        app.engine.as_ref().unwrap().save_enhanced(&first, "already on disk", false).unwrap();
        app.select(&first);
        app.meeting_mut(&first).unwrap().stage = Stage::Done;
        app.edit_notes();
        let mut waiting = Unsaved::new(&first, "First", "older failed draft", "disk full", false);
        waiting.file = NotesFile::Finished { edited: true };
        app.unsaved.insert(uid.clone(), waiting);
        app.editing.as_mut().unwrap().edit = TextEdit::new("already on disk");
        app.finish_editing_notes().unwrap();
        assert!(app.editing.is_none());
        assert!(!app.unsaved.contains_key(&uid));
        assert_eq!(std::fs::read_to_string(folder.join("enhanced.md")).unwrap(), "already on disk");
    }

    #[cfg(unix)]
    #[test]
    fn startup_leaves_the_recovered_notepad_unreserved() {
        use runola_core::store::{Meeting as Stored, Status};
        let (dir, mut app, first, second, uid) = with_unsaved_first();
        for (id, status) in [(&first, Status::Recording), (&second, Status::Recorded)] {
            let mut meeting = Stored::load(dir.path().join("Runola").join(id)).unwrap();
            meeting
                .modify(|meta| {
                    meta.status = status;
                    meta.mic.peak = 0.5;
                })
                .unwrap();
        }
        app.state_dir = Some(dir.path().into());
        assert!(app.keep_recovery_files());
        app.unsaved.clear();
        let (recovered, unreadable) = unsaved::recovered(dir.path());
        let waiting = recovered.iter().map(|draft| draft.uid.as_str()).collect();
        app.meetings = app.engine.as_mut().unwrap().initial_meetings(&waiting).unwrap();
        app.install_recovered_notes(recovered, unreadable);
        assert!(app.unsaved.contains_key(&uid));
        assert_eq!(
            app.meeting(&first).unwrap().stage,
            Stage::Unfinished,
            "a crashed recording with recovered notes must not be reserved"
        );
        assert_eq!(app.meeting(&second).unwrap().stage, Stage::Transcribing);
    }

    #[cfg(unix)]
    #[test]
    fn appending_or_discarding_recovered_notes_releases_the_deferred_write_up() {
        use runola_core::store::{Library, Meeting as Stored, Status};
        for append in [true, false] {
            let (dir, mut app, first, _, uid) = with_unsaved_first();
            let root = dir.path().join("Runola");
            let folder = root.join(&first);
            let mut meeting = Stored::load(folder.clone()).unwrap();
            meeting.modify(|meta| meta.status = Status::Transcribed).unwrap();
            meeting.set_notes("saved pad").unwrap();
            // The queued worker can run but must stop locally when it reads the bad transcript.
            std::fs::write(folder.join("transcript.json"), "{").unwrap();
            let (wake, updates) = std::sync::mpsc::channel();
            let mut engine = Engine::on_library(
                Library::open(root).unwrap(),
                Arc::new(move || {
                    let _ = wake.send(());
                }),
            );
            app.state_dir = Some(dir.path().into());
            assert!(app.keep_recovery_files());
            app.unsaved.clear();
            app.meetings = engine.initial_meetings(&std::collections::HashSet::from([uid.as_str()])).unwrap();
            app.engine = Some(engine);
            app.restore_unsaved_notes();

            if append {
                app.append_recovered(&uid);
            } else {
                app.discard_unsaved(&uid);
            }
            assert!(app.meeting(&first).unwrap().working());
            assert!(!app.unsaved.contains_key(&uid));
            let pad = std::fs::read_to_string(folder.join("notes.md")).unwrap();
            if append {
                assert!(pad.starts_with("saved pad\n\nRecovered notes from "));
                assert!(pad.ends_with("the important point"));
            } else {
                assert_eq!(pad, "saved pad");
            }
            updates.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(
                app.engine
                    .as_ref()
                    .unwrap()
                    .updates()
                    .into_iter()
                    .any(|update| { matches!(update, Update::Finished(id, Err(_)) if id == first) })
            );
        }
    }

    #[cfg(unix)]
    fn editing_finished_notes() -> (tempfile::TempDir, App, String, String) {
        let (dir, mut app, first, _) = library_with_two_meetings();
        let uid = app.meeting(&first).unwrap().uid.clone();
        app.engine.as_ref().unwrap().save_enhanced(&first, "original", false).unwrap();
        app.select(&first);
        let meeting = app.meeting_mut(&first).unwrap();
        meeting.stage = Stage::Done;
        meeting.markdown = "original".into();
        app.edit_notes();
        app.editing.as_mut().unwrap().edit = TextEdit::new("discard me");
        app.state_dir = Some(dir.path().into());
        (dir, app, first, uid)
    }

    #[cfg(unix)]
    #[test]
    fn undo_after_a_failed_edit_flag_puts_back_the_original_notes() {
        let (dir, mut app, first, uid) = editing_finished_notes();
        let folder = dir.path().join("Runola").join(first);
        let path = folder.join("enhanced.md");
        runola_core::store::fail_next_modify();
        assert!(app.save_edited_notes().is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "discard me");
        assert!(!runola_core::store::Meeting::load(&folder).unwrap().meta.notes_edited);

        app.discard_note_edits();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "original");
        assert!(!app.unsaved.contains_key(&uid));
        assert!(!runola_core::store::Meeting::load(folder).unwrap().meta.notes_edited);
    }

    #[cfg(unix)]
    #[test]
    fn a_renamed_pad_file_is_the_baseline_even_when_its_folder_cannot_be_flushed() {
        let (dir, mut app, first, _) = library_with_two_meetings();
        let owner = unsaved::Owner::from(app.meeting(&first).unwrap());
        let uid = owner.uid.clone();
        let path = dir.path().join("Runola").join(&first).join("notes.md");
        app.live = Some(recording(&first));
        app.pad_owner = Some(owner);
        app.pad = TextEdit::new("first draft");

        runola_core::fsx::fail_next_dir_sync();
        app.save_pad();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first draft");
        assert!(app.unsaved.contains_key(&uid), "keep a copy until the write is durable");
        assert_eq!(app.pad_saved, "first draft", "the rename already replaced the old text");

        app.pad = TextEdit::new("newer draft");
        app.retry_unsaved_now(&uid);
        assert_eq!(std::fs::read_to_string(path).unwrap(), "newer draft");
        assert!(!app.unsaved.contains_key(&uid));
    }

    #[cfg(unix)]
    #[test]
    fn undo_revokes_failed_editor_text_before_a_parked_write_and_quit() {
        let (dir, mut app, first, uid) = editing_finished_notes();
        let path = dir.path().join("Runola").join(&first).join("enhanced.md");
        let original = path.with_extension("backup");
        std::fs::rename(&path, &original).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(app.save_edited_notes().is_err());
        assert!(app.keep_recovery_files());
        std::fs::remove_dir(&path).unwrap();
        std::fs::rename(&original, &path).unwrap();

        let (release, retry) = parked_write_for(&mut app, &uid, &first, NotesFile::Finished { edited: true });
        app.discard_note_edits();
        release.send(()).unwrap();
        let parked = retry.join().unwrap();
        assert!(app.can_quit_with_notes());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "original");
        assert_eq!(parked, NotesWritten::Superseded);
        assert!(app.unsaved.is_empty() && unsaved::recovered(dir.path()).0.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_undo_owes_the_original_finished_notes() {
        let (dir, mut app, first, uid) = editing_finished_notes();
        app.save_edited_notes().unwrap();
        let folder = dir.path().join("Runola").join(&first);
        let path = folder.join("enhanced.md");
        let saved_edit = path.with_extension("backup");
        std::fs::rename(&path, &saved_edit).unwrap();
        std::fs::create_dir(&path).unwrap();
        app.editing.as_mut().unwrap().edit = TextEdit::new("another edit");
        assert!(app.save_edited_notes().is_err());
        assert!(app.keep_recovery_files());

        app.discard_note_edits();
        assert!(app.editing.is_none());
        assert!(unsaved::recovered(dir.path()).0.is_empty());
        let draft = &app.unsaved[&uid];
        assert_eq!(draft.text, "original");
        assert_eq!(draft.file, NotesFile::Finished { edited: false });

        std::fs::remove_dir(&path).unwrap();
        std::fs::rename(&saved_edit, &path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "discard me");
        assert!(app.can_quit_with_notes());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "original");
        assert!(!runola_core::store::Meeting::load(folder).unwrap().meta.notes_edited);
    }

    #[cfg(unix)]
    #[test]
    fn banner_discard_revokes_the_finished_draft_without_resetting_the_pad() {
        let (dir, mut app, first, uid) = editing_finished_notes();
        app.pad_owner = app.editor_owner.clone();
        app.live = Some(recording(&first));
        app.pad = TextEdit::new("notepad text");
        let mut draft = Unsaved::new(&first, "First", "discard me", "disk full", false);
        draft.file = NotesFile::Finished { edited: true };
        app.unsaved.insert(uid.clone(), draft);
        assert!(app.keep_recovery_files());

        let (release, retry) = parked_write_for(&mut app, &uid, &first, NotesFile::Finished { edited: true });
        assert!(app.discard_unsaved(&uid));
        release.send(()).unwrap();
        assert_eq!(retry.join().unwrap(), NotesWritten::Superseded);
        assert_eq!(app.pad.text, "notepad text");
        assert_eq!(app.editing.as_ref().unwrap().edit.text, "original");
        assert!(app.unsaved.is_empty() && unsaved::recovered(dir.path()).0.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn clearing_the_notepad_saves_empty_text() {
        let (dir, mut app, first, _) = library_with_two_meetings();
        let path = dir.path().join("Runola").join(&first).join("notes.md");
        app.live = Some(recording(&first));
        app.pad = TextEdit::new("notepad text");
        app.save_pad();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "notepad text");
        app.pad = TextEdit::new("");
        app.save_pad();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "");
        assert!(app.unsaved.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn replacing_finished_notes_waits_for_a_draft_after_the_editor_closes() {
        let (_dir, mut app, first, uid) = editing_finished_notes();
        app.editing = None;
        app.editor_owner = None;
        let mut draft = Unsaved::new(&first, "First", "waiting text", "disk full", false);
        draft.file = NotesFile::Finished { edited: true };
        app.unsaved.insert(uid.clone(), draft);

        app.write_up_again(&first);
        app.set_template(&first, Some("new template".into()));
        let meeting = app.meeting(&first).unwrap();
        assert!(!meeting.working());
        assert_eq!(meeting.template, None);
        assert_eq!(app.unsaved[&uid].text, "waiting text");
    }

    #[cfg(unix)]
    #[test]
    fn a_paused_retry_cannot_undo_the_final_save() {
        let (dir, mut app, first, _, uid) = with_unsaved_first();
        let (release, retry) = parked_write(&mut app, &uid, &first);
        app.live = Some(recording(&first));
        app.pad = TextEdit::new("final version");
        app.stop();
        release.send(()).unwrap();
        assert_eq!(retry.join().unwrap(), NotesWritten::Superseded);
        let path = dir.path().join("Runola").join(first).join("notes.md");
        assert_eq!(std::fs::read_to_string(path).unwrap(), "final version");
    }

    #[cfg(unix)]
    fn parked_write(
        app: &mut App,
        uid: &str,
        id: &str,
    ) -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<NotesWritten>) {
        parked_write_for(app, uid, id, NotesFile::Pad)
    }

    #[cfg(unix)]
    fn parked_write_for(
        app: &mut App,
        uid: &str,
        id: &str,
        file: NotesFile,
    ) -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<NotesWritten>) {
        let folder = app.engine.as_ref().unwrap().library_root().join(id);
        let meeting = runola_core::store::Meeting::load(folder).unwrap();
        let uid = uid.to_string();
        let revision = app.note_revisions.entry(uid.clone()).or_default().clone();
        let ticket = revision.advance();
        let (release, paused) = std::sync::mpsc::channel();
        let retry = std::thread::spawn(move || {
            paused.recv().unwrap();
            meeting
                .write_notes(&uid, file, || {
                    revision.is_current(ticket).then_some(NotesChange::Replace("retry version"))
                })
                .unwrap()
        });
        (release, retry)
    }

    /// `with_unsaved_first`, with the folder unwritable. `None` where nothing can be made so.
    #[cfg(unix)]
    fn with_unwritable_first() -> Option<(tempfile::TempDir, App, String, String, impl Fn(u32))> {
        use std::os::unix::fs::PermissionsExt as _;
        let (dir, app, first, _, uid) = with_unsaved_first();
        let folder = dir.path().join("Runola").join(&first);
        let set = move |mode| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap();
        set(0o555);
        let can_write = std::fs::write(dir.path().join("Runola").join(&first).join("probe"), "").is_ok();
        if can_write {
            set(0o755);
            return None; // running as someone who can write anywhere
        }
        Some((dir, app, first, uid, set))
    }

    #[cfg(unix)]
    #[test]
    fn try_again_keeps_the_buffer_until_the_current_text_reaches_disk() {
        let Some((_dir, mut app, first, uid, set)) = with_unwritable_first() else { return };
        app.retry_unsaved_now(&uid);
        assert!(app.has_unsaved_notes(&first));
        app.unsaved.get_mut(&uid).unwrap().text = "latest version".into();
        set(0o755);
        app.retry_unsaved_now(&uid);
        assert!(!app.has_unsaved_notes(&first), "{:?}", app.toast);
        let notes = app.engine.as_ref().unwrap().library_root().join(first).join("notes.md");
        assert_eq!(std::fs::read_to_string(notes).unwrap(), "latest version");
    }

    #[cfg(unix)]
    #[test]
    fn racing_saves_leave_the_latest_revision_even_when_it_finishes_first() {
        let (dir, mut app, first, _, uid) = with_unsaved_first();
        let (release, older) = parked_write(&mut app, &uid, &first);
        let meeting = runola_core::store::Meeting::load(dir.path().join("Runola").join(&first)).unwrap();
        let revisions = app.note_revisions[&uid].clone();
        let latest = revisions.advance();
        let newer = std::thread::spawn(move || {
            meeting
                .write_notes(&uid, NotesFile::Pad, || {
                    revisions.is_current(latest).then_some(NotesChange::Replace("newest"))
                })
                .unwrap()
        });
        assert_eq!(newer.join().unwrap(), NotesWritten::Saved);
        release.send(()).unwrap();
        assert_eq!(older.join().unwrap(), NotesWritten::Superseded);
        assert_eq!(std::fs::read_to_string(dir.path().join("Runola").join(first).join("notes.md")).unwrap(), "newest");
    }

    #[cfg(unix)]
    #[test]
    fn discard_and_save_as_new_invalidate_a_parked_write() {
        for save_as_new in [false, true] {
            let (dir, mut app, first, _, uid) = with_unsaved_first();
            let (release, retry) = parked_write(&mut app, &uid, &first);
            let folder = dir.path().join("Runola").join(&first);
            std::fs::write(folder.join("notes.md"), "already saved").unwrap();
            let mut original = folder.clone();
            if save_as_new {
                original = dir.path().join("outside");
                std::fs::rename(&folder, &original).unwrap();
                app.unsaved.get_mut(&uid).unwrap().gone = true;
                app.save_unsaved_as_new(&uid);
                assert_eq!(app.open().unwrap().markdown, "the important point");
            } else {
                crate::ui::actions::discard_unsaved(&mut app, &mut rune::Tx::default(), &uid);
            }
            release.send(()).unwrap();
            assert_eq!(retry.join().unwrap(), NotesWritten::Superseded);
            assert_eq!(std::fs::read_to_string(original.join("notes.md")).unwrap(), "already saved");
            assert!(!app.unsaved.contains_key(&uid));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_change_from_the_command_line_reloads_the_meeting_and_not_the_buffer() {
        let (_dir, mut app, first, _, uid) = with_unsaved_first();
        app.select(&first);
        assert!(app.service_changed(&first).error.is_none());
        let m = app.meeting(&first).unwrap();
        assert_eq!(app.unsaved_of(m).map(|u| u.text.as_str()), Some("the important point"));
        assert!(app.unsaved.contains_key(&uid));
    }

    #[cfg(unix)]
    #[test]
    fn a_refresh_that_drops_a_missing_meeting_keeps_its_notes_waiting() {
        let (dir, mut app, first, _, uid) = with_unsaved_first();
        std::fs::remove_dir_all(dir.path().join("Runola").join(&first)).unwrap();
        app.refresh();
        assert!(app.meeting(&first).is_none(), "the meeting is gone from the list");
        assert_eq!(app.unsaved[&uid].text, "the important point", "its notes are not");
        assert!(!app.has_unsaved_notes(&first), "the folder name no longer identifies the buffer");
    }

    #[cfg(unix)]
    #[test]
    fn choosing_another_library_keeps_notes_waiting() {
        let (dir, mut app, first, _, uid) = with_unsaved_first();
        app.move_library(&dir.path().join("Another")).unwrap();
        assert!(app.meeting(&first).is_none(), "the collection is the new folder's");
        assert_eq!(app.unsaved[&uid].text, "the important point");
    }

    #[cfg(unix)]
    #[test]
    fn trashing_a_meeting_with_unsaved_notes_asks_first_and_the_notes_outlive_the_undo() {
        let (_dir, mut app, first, _, uid) = with_unsaved_first();
        app.select(&first);
        app.trash(&first);
        let asked = app.confirm.clone().expect("it asks");
        assert!(asked.body.contains("“First”") && asked.body.contains("never saved"), "{}", asked.body);
        assert!(app.meeting(&first).is_some(), "nothing moved yet");
        crate::ui::confirm::cancel(&mut app, &mut rune::Tx::default());
        assert!(app.meeting(&first).is_some() && app.confirm.is_none());
        app.trash(&first);
        (app.confirm.take().unwrap().then)(&mut app, &mut rune::Tx::default());
        assert!(app.meeting(&first).is_none(), "trashed once confirmed");
        // The toast's Undo goes away, and the notes are still there to save, copy or discard.
        app.undo = None;
        app.toast = None;
        assert_eq!(app.unsaved[&uid].text, "the important point");
        assert!(!app.covered());
    }

    #[cfg(unix)]
    #[test]
    fn changing_the_meetings_folder_asks_first_and_names_the_unsaved_notes() {
        let (dir, mut app, _, _, _) = with_unsaved_first();
        crate::scene_settings(&mut app);
        app.settings.as_mut().unwrap().library = dir.path().join("Another");
        crate::ui::actions::close_settings(&mut app, &mut rune::Tx::default());
        let asked = app.confirm.clone().expect("it asks");
        assert!(asked.body.contains("“First”"), "{}", asked.body);
        assert!(app.settings.is_some(), "Settings stays as it was");
        assert!(app.covered());
    }

    #[test]
    fn anything_over_the_page_counts_as_covering_it() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("roadmap");
        assert!(!app.covered());
        let covers: [fn(&mut App); 4] = [
            |a| a.whats_new = true,
            |a| a.shortcuts = true,
            |a| a.palette = Some(crate::palette::Palette::new(a)),
            |a| a.onboarding = Some(Onboarding::from(&runola_core::config::Config::default())),
        ];
        for cover in covers {
            let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
            cover(&mut app);
            assert!(app.covered());
        }
    }

    #[test]
    fn skips_stay_inside_the_recording() {
        assert_eq!(skip_to(100.0, -15.0, 600.0), 85.0);
        assert_eq!(skip_to(100.0, 15.0, 600.0), 115.0);
        assert_eq!(skip_to(10.0, -15.0, 600.0), 0.0);
        assert_eq!(skip_to(595.0, 15.0, 600.0), 600.0);
    }

    #[test]
    fn going_back_a_turn_restarts_it_then_goes_to_the_one_before() {
        let starts = [5, 20, 42];
        assert_eq!(turn_start(&starts, 30.0, true), Some(42.0));
        assert_eq!(turn_start(&starts, 30.0, false), Some(20.0), "well into a turn: its start");
        assert_eq!(turn_start(&starts, 20.5, false), Some(5.0), "just after it starts: the one before");
        assert_eq!(turn_start(&starts, 6.0, false), Some(5.0), "the first turn has none before it");
        assert_eq!(turn_start(&starts, 2.0, false), None, "before anyone speaks");
        assert_eq!(turn_start(&starts, 2.0, true), Some(5.0));
        assert_eq!(turn_start(&starts, 50.0, true), None, "after the last turn");
        // Turns starting in the same second are passed together, both ways.
        let starts = [3, 10, 10, 17];
        assert_eq!(turn_start(&starts, 10.0, false), Some(3.0));
        assert_eq!(turn_start(&starts, 3.0, true), Some(10.0));
        assert_eq!(turn_start(&starts, 10.0, true), Some(17.0));
    }

    #[test]
    fn the_speed_button_goes_round_the_speeds() {
        let mut speed = 1.0;
        let mut seen = Vec::new();
        for _ in 0..5 {
            speed = next_speed(speed);
            seen.push(speed_label(speed));
        }
        assert_eq!(seen, ["1.25×", "1.5×", "2×", "1×", "1.25×"]);
        // Whatever the settings file says, it plays at one of them.
        assert_eq!(nearest_speed(1.4), 1.5);
        assert_eq!(nearest_speed(9.0), 2.0);
        assert_eq!(nearest_speed(f64::NAN), 1.0);
    }

    #[test]
    fn skipping_keeps_playing_or_paused_and_turns_bring_the_transcript_back() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("roadmap");
        app.skip(15.0);
        let playback = app.playback.as_ref().unwrap();
        assert_eq!((playback.position, playback.playing), (15.0, false), "skipping before playing stays paused");
        app.play(None);
        app.skip(-30.0);
        assert_eq!((app.playhead(), app.playback.as_ref().unwrap().playing), (0.0, true));

        // Scrolled away by hand, a skip leaves the transcript where you put it; a turn doesn't.
        app.following = false;
        app.skip(15.0);
        assert!(!app.following);
        let first = app.open().unwrap().transcript[0].at as f64;
        app.step_turn(true);
        assert_eq!(app.playhead(), first, "from 0:15, the next turn is the first");
        assert!(app.following && app.reveal == Some(Reveal::Jump), "the transcript jumps to the turn");

        app.following = false;
        app.reveal = None;
        app.skip(15.0);
        assert_eq!(app.reveal, None, "a skip leaves a scrolled transcript alone");
        app.play(Some(100.0));
        assert!(
            app.following && app.reveal == Some(Reveal::Glide),
            "playing from a line or the scrubber follows again"
        );
    }

    /// Stands in for Soniox and the notes model, on one local port.
    fn services() -> String {
        use serde_json::json;
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", server.server_addr());
        std::thread::spawn(move || {
            for mut request in server.incoming_requests() {
                let mut body = Vec::new();
                let _ = request.as_reader().read_to_end(&mut body);
                let line = format!("{} {}", request.method(), request.url());
                let (code, reply) = match line.as_str() {
                    "POST /v1/files" => {
                        assert!(body.len() > 2_000, "real audio is uploaded, not an empty file");
                        (201, json!({"id": "f"}))
                    }
                    "POST /v1/transcriptions" => (201, json!({"id": "t", "status": "queued"})),
                    "GET /v1/transcriptions/t" => (200, json!({"id": "t", "status": "completed"})),
                    "GET /v1/transcriptions/t/transcript" => (
                        200,
                        json!({"id": "t", "text": "", "tokens": [
                            {"text": "We", "start_ms": 200, "end_ms": 300, "confidence": 0.9, "speaker": "1"},
                            {"text": " ship", "start_ms": 310, "end_ms": 500, "confidence": 0.9, "speaker": "1"},
                            {"text": " Friday.", "start_ms": 510, "end_ms": 900, "confidence": 0.9, "speaker": "1"},
                            {"text": " Agreed.", "start_ms": 1500, "end_ms": 1900, "confidence": 0.9, "speaker": "2"},
                        ]}),
                    ),
                    "POST /v1/chat/completions" => {
                        let sent = String::from_utf8_lossy(&body);
                        assert!(
                            sent.contains("ship friday") && sent.contains("We ship Friday."),
                            "notes and transcript are both sent"
                        );
                        (
                            200,
                            json!({"choices": [{"message": {"content": "## Decision\n- **Ship Friday**, as everyone agreed."}}]}),
                        )
                    }
                    _ if line.starts_with("DELETE ") => (204, json!(null)),
                    _ => (404, json!({"message": line})),
                };
                let text = if code == 204 { String::new() } else { reply.to_string() };
                let _ = request.respond(tiny_http::Response::from_string(text).with_status_code(code));
            }
        });
        base
    }

    #[test]
    fn a_meeting_can_be_written_up_again_or_thrown_away() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("roadmap");
        let text = app.transcript_text().unwrap();
        assert!(text.starts_with("[00:42] Priya Raman: Okay, let’s start with pricing"), "{text}");
        assert!(text.contains("[13:02] Speaker 3: Could the pilot start"));

        app.write_up_again("roadmap");
        let m = app.open().unwrap();
        assert_eq!(m.stage, Stage::Transcribing);
        assert_eq!(app.transcript_text().as_deref(), Some(text.as_str()));
        assert_eq!(m.notes.lines().count(), 5, "your own notes are not");

        // Not while it is being worked on.
        app.trash("roadmap");
        assert!(app.meeting("roadmap").is_some());
        assert!(app.toast.as_ref().unwrap().0.starts_with("Wait"));

        let m = app.meeting_mut("roadmap").unwrap();
        m.unread = true;
        let markdown = m.markdown.clone();
        app.stop_write_up();
        let restored = app.open().unwrap();
        assert_eq!(restored.stage, Stage::Done);
        assert!(restored.unread);
        assert_eq!(restored.markdown, markdown);
        assert_eq!(app.transcript_text().as_deref(), Some(text.as_str()));
        let status = app.service_status();
        assert_eq!(status.stopped, ["roadmap"]);
        assert!(!status.working.iter().any(|job| job.meeting == "roadmap"));
        assert!(!status.problems.iter().any(|problem| problem.meeting == "roadmap"));

        let before = app.meetings.len();
        app.select("dana");
        app.trash("dana");
        assert_eq!(app.meetings.len(), before - 1);
        assert!(app.meeting("dana").is_none() && app.selected.is_none());
    }

    #[test]
    fn an_import_started_from_a_page_shows_its_card_and_one_finished_there_leaves_you_there() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.show_view(View::People);
        app.person_rename =
            Some(crate::overview::PersonRename { key: "dana".into(), edit: TextEdit::new("D"), confirming: false });
        assert!(app.import("Weekly sync.m4a".into()));
        assert_eq!((app.view.clone(), app.person_rename.is_none()), (View::Meetings, true));
        assert!(app.import_in_sight(), "its card shows, and its row is the one selected");

        // Gone back to a page while it runs, finishing doesn't take you away from it.
        app.show_view(View::ActionItems);
        assert!(!app.import_in_sight());
        app.apply(Update::Imported(Ok(app.meeting_job("dana").unwrap())));
        assert_eq!((app.view.clone(), app.selected.as_deref()), (View::ActionItems, None));

        // Watching its card, the new meeting opens.
        assert!(app.import("Standup.m4a".into()));
        app.apply(Update::Imported(Ok(app.meeting_job("crit").unwrap())));
        assert_eq!(app.selected.as_deref(), Some("crit"));
    }

    #[test]
    fn an_import_keeps_runola_open_and_waits_its_turn() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("roadmap");
        assert!(app.import("Weekly sync (2026-11-10 14:02 GMT-5).m4a".into()));
        assert!(app.selected.is_none(), "its card shows");
        let import = app.import.clone().unwrap();
        assert_eq!(
            (import.title.as_str(), import.name.as_str()),
            ("Weekly sync", "Weekly sync (2026-11-10 14:02 GMT-5).m4a")
        );
        assert!(app.outlives_its_window(), "closing the window mustn't drop it");
        assert!(!app.import("b.mp3".into()), "one at a time");
        assert!(app.toast.as_ref().unwrap().0.starts_with("One recording at a time"));

        // Failed, it no longer holds Runola open, and the next can start.
        app.import.as_mut().unwrap().failed = Some("damaged".into());
        assert!(!app.outlives_its_window());
        assert!(app.import("b.mp3".into()));

        // Not while recording: the way in is hidden then, and the keys and drops agree.
        app.import = None;
        app.start();
        assert!(!app.import("c.mp3".into()));
        assert!(app.import.is_none());
        assert_eq!(app.toast.as_ref().unwrap().0, "Stop recording first, then import.");
    }

    #[test]
    fn a_meeting_moved_to_the_trash_can_be_brought_back() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        let order: Vec<String> = app.meetings.iter().map(|m| m.id.clone()).collect();
        app.select("dana");
        app.trash("dana");
        assert!(app.meeting("dana").is_none() && app.undo.is_some());
        assert_eq!(app.toast.as_ref().unwrap().0, "Moved to the trash");
        app.undo();
        assert_eq!(app.meetings.iter().map(|m| m.id.clone()).collect::<Vec<_>>(), order, "back in its place");
        assert_eq!(app.selected.as_deref(), Some("dana"), "and open again");
        assert!(app.toast.is_none() && app.undo.is_none());

        // From a floating sidebar, the meeting comes back without the sidebar over it.
        app.laid_out_at(700.0);
        app.trash("dana");
        app.toggle_panel(Panel::Sidebar);
        app.undo();
        assert_eq!((app.selected.as_deref(), app.floating()), (Some("dana"), None));

        // Anything said after it takes the offer away.
        app.trash("crit");
        app.say("Notes copied");
        app.undo();
        assert!(app.meeting("crit").is_none());
    }

    #[test]
    fn a_narrow_window_puts_the_panels_away_transcript_first() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("roadmap");
        app.laid_out_at(1240.0);
        assert_eq!(app.docked(), [true, true]);
        app.laid_out_at(1100.0);
        assert_eq!(app.docked(), [true, false], "the transcript gives way first");
        app.laid_out_at(700.0);
        assert_eq!(app.docked(), [false, false], "then the sidebar");

        // Called back, a panel floats over the card, and goes again when asked.
        app.laid_out_at(900.0);
        app.toggle_panel(Panel::Transcript);
        assert_eq!(app.floating(), Some(Panel::Transcript));
        app.toggle_panel(Panel::Transcript);
        assert_eq!((app.floating(), app.docked()), (None, [true, false]));

        // With the sidebar put away, the transcript has the room; bringing the sidebar back
        // floats it rather than pushing the transcript out.
        app.toggle_panel(Panel::Sidebar);
        assert_eq!(app.docked(), [false, true]);
        app.toggle_panel(Panel::Sidebar);
        assert_eq!((app.floating(), app.docked()), (Some(Panel::Sidebar), [false, true]));
        app.laid_out_at(1240.0);
        app.peek = None;
        app.toggle_panel(Panel::Sidebar);
        assert_eq!(app.docked(), [true, true], "where there is room it sits beside the card again");

        // A floating panel goes with the width it was called up at: widened, it docks, and
        // hiding it hides it, in one press.
        app.laid_out_at(900.0);
        app.toggle_panel(Panel::Transcript);
        assert_eq!(app.floating(), Some(Panel::Transcript));
        app.laid_out_at(1240.0);
        assert_eq!((app.floating(), app.docked()), (None, [true, true]));
        app.toggle_panel(Panel::Transcript);
        assert_eq!((app.showing(Panel::Transcript), app.floating()), (false, None));
        app.transcript_visible = true;

        // Narrowed again after widening, a sidebar that floated once doesn't come back by itself.
        app.laid_out_at(700.0);
        app.toggle_panel(Panel::Sidebar);
        assert_eq!(app.floating(), Some(Panel::Sidebar));
        app.laid_out_at(1000.0);
        app.laid_out_at(700.0);
        assert_eq!(app.floating(), None);

        // With no meeting open there is no transcript to call up, now or once one opens.
        app.laid_out_at(1240.0);
        (app.sidebar_visible, app.transcript_visible) = (true, true);
        app.selected = None;
        app.toggle_panel(Panel::Transcript);
        assert!(app.peek.is_none_or(|(panel, _)| panel != Panel::Transcript));
        app.select("roadmap");
        assert_eq!(app.docked(), [true, true]);
        app.toggle_panel(Panel::Transcript);
        assert_eq!((app.showing(Panel::Transcript), app.floating()), (false, None), "hidden in one press");
    }

    /// A refused Soniox key, from a stand-in Soniox, lands on the meeting as the window shows it:
    /// a transcription failure, with Settings and transcribing here to offer.
    #[test]
    fn a_failed_soniox_transcription_offers_to_transcribe_here() {
        use runola_core::store::{Status, TrackStats};
        static SONIOX: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        SONIOX.set(format!("http://{}/v1", server.server_addr())).unwrap();
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                let _ = request.respond(tiny_http::Response::from_string("{}").with_status_code(401));
            }
        });
        let tmp = tempfile::tempdir().unwrap();
        let library = runola_core::store::Library::open(tmp.path()).unwrap();
        let mut on_disk = library.create("Planning", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
        let tone: Vec<f32> = (0..48_000).map(|i| (i as f32 * 0.05).sin() * 0.4).collect();
        let track = std::fs::File::create(on_disk.mic_track()).unwrap();
        let mut writer = runola_core::audio::OggOpusWriter::new(track, 32_000).unwrap();
        writer.push(&tone).unwrap();
        writer.finish().unwrap();
        (on_disk.meta.mic, on_disk.meta.status) = (TrackStats { peak: 0.4 }, Status::Recorded);
        on_disk.save().unwrap();

        let engine = Engine::on_library(library, Arc::new(|| {}));
        let mut app = App { meetings: engine.meetings().unwrap(), engine: Some(engine), ..App::default() };
        let id = app.meetings[0].id.clone();
        app.meeting_mut(&id).unwrap().stage = Stage::Transcribing;
        app.engine.as_ref().unwrap().write_up_with(&id, |meeting, claim, on_step, cancel| {
            let mut config = runola_core::config::Config::default();
            config.stt.engine = runola_core::config::SttEngine::Soniox;
            config.stt.soniox.api_key = "refused".into();
            config.stt.soniox.base_url = SONIOX.get().unwrap().clone();
            runola_core::pipeline::write_up_claimed_saving_failure(&config, meeting, claim, on_step, cancel)
        });
        let started = Instant::now();
        while app.meeting(&id).unwrap().working() && started.elapsed() < Duration::from_secs(20) {
            for update in app.engine.as_ref().unwrap().updates() {
                app.apply(update);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let m = app.meeting(&id).unwrap();
        let problem = m.problem.clone().unwrap_or_default();
        assert_eq!(m.stage, Stage::Unfinished);
        assert!(problem.contains("Soniox rejected the API key"), "{problem}");
        assert!(!m.transcribed, "it failed at the transcript");
        assert_eq!(crate::ui::meeting::can_transcribe_here(&app, m), cfg!(feature = "local"));
        app.transcribes_here = true;
        assert!(!crate::ui::meeting::can_transcribe_here(&app, app.meeting(&id).unwrap()), "already here");
    }

    #[test]
    fn transcribing_here_once_leaves_the_settings_alone() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.write_up_here("retro");
        let m = app.meeting("retro").unwrap();
        assert!(m.here_once && m.stage == Stage::Transcribing && m.problem.is_none());
        assert!(!app.transcribes_here);
    }

    #[test]
    fn progress_from_the_engine_lands_on_the_meeting_and_a_new_write_up_starts_it_afresh() {
        use runola_core::notes::Writing;
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.write_up("retro");
        for (now, done) in [(0.0, 0.0), (30.0, 0.25)] {
            app.now = now;
            app.apply(Update::Step("retro".into(), Step::Transcribing(Progress::Done(done))));
        }
        let m = app.meeting("retro").unwrap();
        assert_eq!(m.step, Some(Step::Transcribing(Progress::Done(0.25))));
        assert_eq!(m.time_left.left(30.0).map(f64::round), Some(90.0), "a quarter in 30 s: 90 s to go");
        assert_eq!(app.step(m), "transcribing… 25%, about 2 min left", "as the command line is told");

        app.apply(Update::Step("retro".into(), Step::Writing(Writing::Part { part: 2, parts: 4 })));
        let m = app.meeting("retro").unwrap();
        assert_eq!(m.stage, Stage::Writing);
        assert_eq!(app.step(m), "writing the notes, part 2 of 4…");
        assert_eq!(m.time_left.left(app.now), None, "no time left for the notes");

        // The banner's words change with each percent; the stage a screen reader is told doesn't.
        app.select("retro");
        app.apply(Update::Step("retro".into(), Step::Transcribing(Progress::Done(0.3))));
        let banner = crate::ui::meeting::writing_up_state(&app, app.open().unwrap());
        app.apply(Update::Step("retro".into(), Step::Transcribing(Progress::Done(0.5))));
        let later = crate::ui::meeting::writing_up_state(&app, app.open().unwrap());
        assert_ne!(banner.title, later.title);
        assert_eq!(
            (banner.stage.as_str(), later.stage.as_str()),
            ("Transcribing on this machine", banner.stage.as_str())
        );

        let m = app.meeting_mut("retro").unwrap();
        m.stage = Stage::Unfinished;
        app.write_up("retro");
        let m = app.meeting("retro").unwrap();
        assert_eq!((m.step, m.time_left.left(30.0)), (None, None), "nothing carried over from the last try");
    }

    #[test]
    fn asking_again_while_a_meeting_is_written_up_changes_nothing() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.write_up("retro");
        assert_eq!(app.meeting("retro").unwrap().stage, Stage::Transcribing);
        let ends = app.stage_ends;
        app.now = 1.0;
        app.advance();
        assert_eq!(app.meeting("retro").unwrap().stage, Stage::Transcribing, "not yet");
        app.write_up("retro");
        assert_eq!(app.stage_ends, ends, "the write-up under way carries on as it was");
        app.now = 1.7;
        app.advance();
        assert_eq!(app.meeting("retro").unwrap().stage, Stage::Writing, "and was not started over");
    }

    #[test]
    fn a_suggested_name_names_the_voice_everywhere_and_the_notes_can_catch_up() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("roadmap");
        let m = app.open().unwrap();
        let guess = m.guess(Voice::Other(2)).expect("Priya asks Jonas a question, and Speaker 3 answers");
        assert_eq!((guess.name.as_str(), m.said_by(guess).as_str()), ("Jonas", "Priya Raman"));
        assert!(m.guess(Voice::Other(0)).is_none(), "named voices get no suggestion");

        app.accept_guess(2);
        let m = app.open().unwrap();
        assert!(app.transcript_text().unwrap().contains("[13:02] Jonas: Could the pilot start"));
        assert!(m.guess(Voice::Other(2)).is_none() && m.names_changed);

        // Starting to name a voice from a transcript line fills in its name.
        crate::ui::meeting::start_renaming(&mut app, 2, Some(9));
        let renaming = app.renaming.as_ref().unwrap();
        assert_eq!((renaming.edit.text.as_str(), renaming.line), ("Jonas", Some(9)));
        app.renaming = None;

        // The notes are written again, and both they and the transcript stay on screen meanwhile.
        app.rewrite_notes("roadmap");
        let m = app.open().unwrap();
        assert!(m.rewriting && m.working() && m.stage == Stage::Done);
        assert!(!m.doc.is_empty() && !m.transcript.is_empty());
        app.renaming = Some(Renaming { voice: 1, edit: TextEdit::new("Marc"), line: None });
        app.commit_rename();
        assert_eq!(app.open().unwrap().voice_name(Voice::Other(1)), "Marcus Feld", "not while writing");

        app.now = 10.0;
        assert!(app.advance());
        let m = app.open().unwrap();
        assert!(!m.rewriting && !m.names_changed && m.stage == Stage::Done);
        assert_eq!(m.voice_name(Voice::Other(2)), "Jonas", "the names survive");
    }

    #[test]
    fn search_reaches_into_notes_and_what_was_said() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.filter = TextEdit::new("  Discount ");
        assert!(app.refilter());
        assert!(!app.refilter(), "nothing changed, so it does not search again");
        let found: Vec<&str> = app.visible().iter().map(|m| m.id.as_str()).collect();
        assert_eq!(found, ["roadmap"]);
        let snippet = app.hits["roadmap"].clone().expect("matched in the notes, not the title");
        assert_eq!(&snippet.text[snippet.hit.0..snippet.hit.1], "discount");
        assert!(snippet.text.starts_with("discount for pilot"), "{}", snippet.text);

        // A title match needs no snippet, and a speaker's words carry their name.
        app.filter = TextEdit::new("standup");
        app.refilter();
        assert_eq!(app.hits["standup"], None);
        app.filter = TextEdit::new("twenty seats");
        app.refilter();
        let said = app.hits["roadmap"].clone().unwrap();
        assert!(said.text.starts_with("Speaker 3: …pilot start with twenty seats"), "{}", said.text);
        assert_eq!(&said.text[said.hit.0..said.hit.1], "twenty seats");

        app.filter = TextEdit::new("");
        app.refilter();
        assert_eq!(app.visible().len(), app.meetings.len());
    }

    #[test]
    fn a_point_leads_to_its_line_and_waits_there_unless_playing() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("roadmap");
        let m = app.open().unwrap();
        let at = &m.doc.sections[0].blocks[1].at;
        assert_eq!(*at, [150_000, 171_000], "the made-up notes cite their lines");
        assert_eq!(at.iter().map(|&ms| m.turn_at(ms)).collect::<Vec<_>>(), [Some(3), Some(4)]);
        assert_eq!((m.turn_at(0), m.turn_at(160_000), m.turn_at(u64::MAX)), (Some(0), Some(3), Some(13)));

        // Paused, it waits at the moment; playing, it plays on from there.
        app.seek(150.0);
        let playback = app.playback.as_ref().unwrap();
        assert_eq!((playback.position, playback.playing), (150.0, false));
        assert_eq!(app.marked_line(), Some(3), "the line being played is marked in the notes");
        app.play(None);
        app.seek(754.0);
        let playback = app.playback.as_ref().unwrap();
        assert_eq!((playback.position, playback.playing), (754.0, true));
        app.seek(1e9);
        assert_eq!(app.playback.as_ref().unwrap().position, 2830.0, "no further than the end");

        // A line just led to is marked over the one playing.
        app.cited = Some(Cited { id: "roadmap".into(), line: 9, until: 1e9, fading: false });
        assert_eq!(app.marked_line(), Some(9));
        app.cited = Some(Cited { id: "dana".into(), line: 9, until: 1e9, fading: false });
        assert_eq!(app.marked_line(), Some(13), "another meeting's isn't");
    }

    #[test]
    fn edited_notes_keep_their_times_and_lose_those_past_the_end() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("roadmap");
        app.edit_notes();
        app.editing.as_mut().unwrap().edit = TextEdit::new("- **Ship** on Friday [12:34, 59:00]\n- Added by hand");
        app.finish_editing_notes().unwrap();
        let m = app.open().unwrap();
        assert!(m.markdown.contains("[12:34, 59:00]"), "the Markdown is kept as typed");
        let blocks: Vec<_> = m.doc.blocks().collect();
        assert_eq!(blocks[0].at, [754_000], "a 47-minute meeting has no 59:00");
        assert!(blocks[1].at.is_empty());
        assert!(m.export(false).markdown().contains("- **Ship** on Friday [12:34, 59:00]"));
    }

    #[test]
    fn finished_notes_can_be_edited_saved_and_put_back() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("roadmap");
        let written = app.open().unwrap().markdown.clone();
        app.edit_notes();
        let editing = app.editing.as_ref().unwrap();
        assert_eq!((editing.id.as_str(), editing.edit.text.as_str()), ("roadmap", written.as_str()));

        app.editing.as_mut().unwrap().edit = TextEdit::new("## Decided\n- **Ship** on Friday");
        app.save_edited_notes().unwrap();
        let m = app.open().unwrap();
        assert!(m.edited && m.markdown.starts_with("## Decided"));
        assert_eq!(m.doc.sections[0].heading, "Decided", "the page shows the edit");
        app.filter = TextEdit::new("on friday");
        app.refilter();
        assert!(app.hits.contains_key("roadmap"), "search sees the edit");

        app.discard_note_edits();
        let m = app.open().unwrap();
        assert!(app.editing.is_none() && !m.edited && m.markdown == written, "put back as written");

        // Moving to another meeting keeps the edit.
        app.edit_notes();
        app.editing.as_mut().unwrap().edit = TextEdit::new("- kept");
        app.select("dana");
        assert!(app.editing.is_none());
        assert_eq!(app.meeting("roadmap").unwrap().markdown, "- kept");

        // Writing the notes again closes the editor first.
        app.select("roadmap");
        app.edit_notes();
        app.rewrite_notes("roadmap");
        assert!(app.editing.is_none() && app.open().unwrap().rewriting);
    }

    #[test]
    fn a_meeting_exports_with_its_title_date_and_names_as_shown() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("roadmap");
        app.accept_guess(2);
        let m = app.open().unwrap();
        let notes = m.export(false).markdown();
        assert!(notes.starts_with(&format!("# {}\n\n{} · 47 min\n\n## Pricing\n", m.title, m.date)), "{notes}");
        assert!(!notes.contains("## Transcript"));
        let both = m.export(true).markdown();
        assert!(both.contains("\n## Transcript\n\n**[00:42] Priya Raman:** Okay"), "{both}");
        assert!(both.contains("**[13:02] Jonas:** Could the pilot"), "voices as they are named now");
        assert_eq!(m.export(true).file_name("md"), format!("{}.md", m.title));
    }

    #[test]
    fn typing_narrows_the_search_without_losing_anything() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        for word in ["pricing", "Speaker", "the pilot", "SSO", "seats", "**"] {
            for end in 1..=word.len() {
                app.filter = TextEdit::new(&word[..end]);
                app.refilter();
            }
            let mut fresh = App { meetings: crate::fixtures::library(), ..App::default() };
            fresh.filter = TextEdit::new(word);
            fresh.refilter();
            assert_eq!(app.hits, fresh.hits, "typing {word:?} a letter at a time finds what it does at once");
            app.filter = TextEdit::new("");
            app.refilter();
        }
    }

    #[test]
    fn search_sees_meetings_change() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.filter = TextEdit::new("twenty seats");
        app.refilter();
        assert!(app.hits["roadmap"].as_ref().unwrap().text.starts_with("Speaker 3: "));
        // A voice named since: the snippet says who, though what was said is the same.
        app.select("roadmap");
        app.accept_guess(2);
        app.refilter();
        assert!(app.hits["roadmap"].as_ref().unwrap().text.starts_with("Jonas: "), "{:?}", app.hits["roadmap"]);

        // Notes replaced in place, the way a write-up lands, are searched as they are now.
        app.filter = TextEdit::new("zebra");
        app.refilter();
        assert!(app.hits.is_empty());
        app.meeting_mut("dana").unwrap().markdown = "## Zoo\n- The **zebra** crossing".into();
        app.filtered_for = None;
        app.refilter();
        let found = app.hits["dana"].clone().unwrap();
        assert_eq!(
            (found.text.as_str(), &found.text[found.hit.0..found.hit.1]),
            ("The zebra crossing", "zebra"),
            "the point's mark is left out"
        );
    }

    #[test]
    fn the_library_filter_applies_only_the_latest_query_and_keeps_details_out_of_the_list() {
        use runola_core::store::Library;
        use runola_core::stt::Transcript;

        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let older = library.create("First", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
        older.set_notes("a zebra").unwrap();
        let mut recent = library.create("Second", "2026-11-11T09:00:00[UTC]".parse().unwrap()).unwrap();
        recent
            .set_transcript(&Transcript {
                engine: "test".into(),
                segments: vec![
                    Segment { speaker: YOU.into(), start_ms: 0, end_ms: 1000, text: "Hello".into() },
                    Segment { speaker: "s1".into(), start_ms: 2_000, end_ms: 4_000, text: "a penguin".into() },
                ],
            })
            .unwrap();
        recent.rename_speaker("s1", "Dana").unwrap();
        let (wake, ready) = std::sync::mpsc::channel();
        let engine = Engine::on_library(
            library,
            Arc::new(move || {
                let _ = wake.send(());
            }),
        );
        let mut app = App { meetings: engine.meetings().unwrap(), engine: Some(engine), ..App::default() };
        let settle = |app: &mut App| {
            let until = Instant::now() + Duration::from_secs(5);
            while !app.refilter() {
                ready
                    .recv_timeout(until.saturating_duration_since(Instant::now()))
                    .expect("the worker wakes the window with results");
            }
        };
        app.filter = TextEdit::new("zebra");
        assert!(!app.refilter(), "the update only sends the query");
        app.filter = TextEdit::new("penguin");
        assert_eq!(app.visible().len(), 2, "the library remains visible while the first search runs");
        settle(&mut app);
        assert_eq!(app.visible().iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), [recent.id()]);
        assert_eq!(app.hit_lines[&recent.id()], 1);
        assert!(app.meetings.iter().all(|m| !m.loaded));
        assert_eq!(app.sidebar_people(app.meeting(&recent.id()).unwrap()), "Dana");
        let pending = app.request_search("penguin".into(), Surface::Palette);
        let until = Instant::now() + Duration::from_secs(5);
        let palette = loop {
            if let Some(result) = pending.take() {
                break result.unwrap();
            }
            ready.recv_timeout(until.saturating_duration_since(Instant::now())).unwrap();
        };
        assert_eq!(palette.hits[0].1.at_seconds, Some(2));
        crate::palette::open_top_hit(&mut app);
        assert!(app.open().is_none(), "the result is applied before the page is read");
        wait_for_search_open(&mut app, &ready);
        assert_eq!(app.open().unwrap().transcript[1].at, 2);
        assert!(!app.meeting(&older.id()).unwrap().loaded);

        app.name_voice(0, "Priya");
        settle(&mut app);
        assert!(app.hits[&recent.id()].as_ref().unwrap().text.starts_with("Priya: "));

        app.set_markdown(&recent.id(), "The zebra returned.", true).unwrap();
        app.filter = TextEdit::new("zebra");
        settle(&mut app);
        assert!(app.hits.contains_key(&recent.id()), "the search sees newly saved notes");
        assert!(app.hits.contains_key(&older.id()));
        app.select(&older.id());
        crate::palette::open_top_hit(&mut app);
        assert!(app.pending_search_open.is_none(), "a selected meeting needs no new page read");
    }

    #[test]
    fn leaving_a_meeting_releases_saved_text_but_not_a_page_in_use() {
        let tmp = tempfile::tempdir().unwrap();
        let library = runola_core::store::Library::open(tmp.path()).unwrap();
        let meeting = library.create("Call", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
        meeting.set_notes("keep these notes").unwrap();
        let id = meeting.id();
        let engine = Engine::on_library(library, Arc::new(|| {}));
        let mut app = App { meetings: engine.meetings().unwrap(), engine: Some(engine), ..App::default() };
        app.select(&id);
        app.meetings[0].rewriting = true;
        app.show_view(View::Meetings);
        assert_eq!(app.meetings[0].notes, "keep these notes");
        app.meetings[0].rewriting = false;
        app.select(&id);
        app.show_view(View::Meetings);
        assert!(app.meetings[0].notes.is_empty() && !app.meetings[0].loaded);
        app.select(&id);
        assert_eq!(app.open().unwrap().notes, "keep these notes");
    }

    #[test]
    fn an_auto_opened_hit_keeps_the_problem_with_its_unreadable_transcript() {
        let tmp = tempfile::tempdir().unwrap();
        let library = runola_core::store::Library::open(tmp.path()).unwrap();
        let meeting = library.create("Call", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
        meeting.set_notes("price at twelve dollars").unwrap();
        std::fs::create_dir(meeting.dir().join("transcript.json")).unwrap();
        let (wake, ready) = std::sync::mpsc::channel();
        let engine = Engine::on_library(
            library,
            Arc::new(move || {
                let _ = wake.send(());
            }),
        );
        let mut app = App {
            meetings: engine.meetings().unwrap(),
            engine: Some(engine),
            filter: TextEdit::new("twelve dollars"),
            ..App::default()
        };
        let until = Instant::now() + Duration::from_secs(5);
        while !app.refilter() {
            ready.recv_timeout(until.saturating_duration_since(Instant::now())).unwrap();
        }
        crate::palette::open_top_hit(&mut app);
        wait_for_search_open(&mut app, &ready);
        let opened = app.open().expect("the readable notes matched the filter");
        assert_eq!(opened.notes, "price at twelve dollars");
        assert!(opened.problem.as_ref().unwrap().contains("transcript.json"));
    }

    #[test]
    fn typing_in_the_filter_searches_once_it_pauses() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.refilter();
        assert_eq!(app.search_due(1.0), Ok(()), "nothing typed");
        app.filter = TextEdit::new("disc");
        assert_eq!(app.search_due(10.0), Err(10.1));
        assert_eq!(app.visible().len(), app.meetings.len(), "the list stays as it was meanwhile");
        app.filter = TextEdit::new("discount");
        assert_eq!(app.search_due(10.05), Err(10.15), "another key starts the wait again");
        assert_eq!(app.search_due(10.2), Ok(()));
        app.refilter();
        assert_eq!(app.visible().len(), 1);
        app.filter = TextEdit::new("");
        assert_eq!(app.search_due(10.25), Ok(()), "clearing it shows everything at once");
        app.filter = TextEdit::new("discount");
        app.refilter();
        app.filtered_for = None;
        assert_eq!(app.search_due(10.3), Ok(()), "meetings that changed under it are searched again at once");
    }

    /// The whole real path, minus the window: record through PipeWire, stop, and let the
    /// background write-up run. `scripts/real-test.sh` sets up a silent sink to record from
    /// and a private config folder, then runs this.
    #[test]
    #[ignore = "records real audio; run scripts/real-test.sh"]
    fn a_real_meeting_goes_from_recording_to_written_up() {
        let config_home = std::env::var("XDG_CONFIG_HOME").unwrap_or_default();
        assert!(
            config_home.contains("runola-real-test"),
            "refusing to touch a real config folder: run scripts/real-test.sh"
        );
        let base = services();
        let mut config = runola_core::config::Config::default();
        config.stt.engine = runola_core::config::SttEngine::Soniox;
        config.stt.soniox.api_key = "s".into();
        config.stt.soniox.base_url = base.clone();
        config.notes.api_key = "n".into();
        config.notes.base_url = base;
        // A microphone that was chosen once and has since been unplugged.
        config.capture.microphone = Some("a-microphone-that-is-gone".into());
        config.save().unwrap();
        assert!(runola_core::capture::microphones().is_ok(), "the microphones can be listed");

        let engine = Engine::open(Arc::new(|| {})).unwrap();
        let mut app = App { meetings: engine.meetings().unwrap(), engine: Some(engine), ..App::default() };
        assert!(app.meetings.is_empty(), "the test library starts empty");

        app.start();
        assert!(app.live.is_some(), "recording started: {:?}", app.toast);
        // Name the meeting and take a note while it records.
        app.title = TextEdit::new("Planning sync");
        app.commit_title();
        app.pad = TextEdit::new("ship friday");
        app.save_pad();
        std::thread::sleep(Duration::from_millis(2500));
        let crate::engine::Recording { seconds, system, problems, .. } =
            app.engine.as_ref().unwrap().recording().unwrap();
        assert!(
            problems.iter().any(|p| p.contains("isn't connected")),
            "an unplugged microphone falls back to the default, and says so: {problems:?}"
        );
        assert!(seconds >= 2.4 && system > 0.1, "the system track hears the tone: {seconds}s at level {system}");

        let id = app.selected.clone().unwrap();
        assert!(id.ends_with("Planning sync"), "renaming mid-recording moved the folder: {id}");
        app.now = seconds;
        app.stop();
        assert_eq!(app.open().unwrap().stage, Stage::Transcribing, "{:?}", app.open().unwrap().problem);

        let started = Instant::now();
        while app.open().unwrap().working() && started.elapsed() < Duration::from_secs(30) {
            for update in app.engine.as_ref().unwrap().updates() {
                app.apply(update);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let m = app.open().unwrap().clone();
        assert_eq!(m.stage, Stage::Done, "{:?}", m.problem);
        assert!(m.doc.marked && m.markdown.contains("**Ship Friday**"));
        assert_eq!(m.transcript.len(), 2);
        assert_eq!(
            (m.others.len(), m.has_you),
            (2, false),
            "only the system track had sound, so it was diarized on its own"
        );
        assert_eq!(m.notes, "ship friday");
        assert_eq!((m.heard_by.as_deref(), m.written_by.as_deref()), (Some("Soniox"), Some("glm-5.3")));
        let dir = m.dir.clone().unwrap();
        for file in ["meeting.json", "notes.md", "enhanced.md", "transcript.json", "mic.ogg", "system.ogg"] {
            assert!(dir.join(file).is_file(), "{file} is on disk");
        }

        // The recording plays back, from a moment of your choosing.
        app.play(Some(0.5));
        // Asked straight away, as the window does, it is already playing.
        assert!(app.engine.as_ref().unwrap().playback().unwrap().1, "playing as soon as Play is pressed");
        std::thread::sleep(Duration::from_millis(700));
        let (position, playing) = app.engine.as_ref().unwrap().playback().unwrap();
        assert!(playing && position > 0.8, "playing from 0.5 s: at {position}, playing {playing} ({:?})", app.toast);
        app.pause();
        std::thread::sleep(Duration::from_millis(200));
        assert!(!app.engine.as_ref().unwrap().playback().unwrap().1);

        // Naming a voice is saved, and a fresh start reads everything back.
        app.renaming = Some(Renaming { voice: 1, edit: TextEdit::new("Priya"), line: None });
        app.commit_rename();
        assert!(app.open().unwrap().names_changed, "the notes were written before the name");
        let engine = Engine::open(Arc::new(|| {})).unwrap();
        let mut reopened = App { meetings: engine.meetings().unwrap(), engine: Some(engine), ..App::default() };
        assert_eq!(reopened.meetings.len(), 1);
        reopened.select(&id);
        let m = reopened.open().unwrap();
        assert_eq!(
            (m.title.as_str(), m.stage, m.voice_name(Voice::Other(1))),
            ("Planning sync", Stage::Done, "Priya".to_string())
        );
        assert_eq!(m.transcript[0].text, "We ship Friday.");
        assert!(m.names_changed, "still out of date after a restart");

        // The notes are written again with the name, and the transcript stays as it was.
        reopened.rewrite_notes(&id);
        let started = Instant::now();
        while reopened.open().unwrap().working() && started.elapsed() < Duration::from_secs(30) {
            for update in reopened.engine.as_ref().unwrap().updates() {
                reopened.apply(update);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let m = reopened.open().unwrap();
        assert_eq!(m.stage, Stage::Done, "{:?}", m.problem);
        assert!(!m.names_changed && !m.markdown.is_empty());
        assert_eq!(m.voice_name(Voice::Other(1)), "Priya");

        // Written up again from scratch, then moved to the trash (a throwaway one).
        reopened.write_up_again(&id);
        assert!(dir.join("transcript.json").exists(), "the old transcript remains until the replacement is ready");
        let started = Instant::now();
        while reopened.open().unwrap().working() && started.elapsed() < Duration::from_secs(30) {
            for update in reopened.engine.as_ref().unwrap().updates() {
                reopened.apply(update);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let again = reopened.open().unwrap();
        assert_eq!((again.stage, again.transcript.len()), (Stage::Done, 2), "{:?}", again.problem);
        assert_eq!(again.voice_name(Voice::Other(1)), "Speaker 2", "a new transcript starts with unnamed voices");

        assert!(
            std::env::var("XDG_DATA_HOME").is_ok_and(|home| home.contains("runola-real-test")),
            "the trash must be the throwaway one"
        );
        reopened.trash(&id);
        assert!(!dir.exists() && reopened.meetings.is_empty(), "{:?}", reopened.toast);
    }

    /// The same real path, driven as the command line, a hotkey and assistants drive it: by the
    /// requests the control socket carries. `scripts/real-test.sh` runs this after the test above.
    #[test]
    #[ignore = "records real audio; run scripts/real-test.sh"]
    fn a_real_meeting_driven_from_outside() {
        use runola_core::control::Origin;
        let config_home = std::env::var("XDG_CONFIG_HOME").unwrap_or_default();
        assert!(
            config_home.contains("runola-real-test"),
            "refusing to touch a real config folder: run scripts/real-test.sh"
        );
        let base = services();
        let mut config = runola_core::config::Config::default();
        config.stt.engine = runola_core::config::SttEngine::Soniox;
        (config.stt.soniox.api_key, config.stt.soniox.base_url) = ("s".into(), base.clone());
        (config.notes.api_key, config.notes.base_url) = ("n".into(), base);
        config.save().unwrap();

        let engine = Engine::open(Arc::new(|| {})).unwrap();
        let mut app = App { meetings: engine.meetings().unwrap(), engine: Some(engine), ..App::default() };
        let started = app.service_start(Some("Pricing call".into()), Some(Origin::assistant("Claude Code")));
        assert!(started.ok && started.pending, "{started:?}");
        let status = app.service_status();
        let recording = status.recording.unwrap();
        assert_eq!(recording.uid, started.meeting);
        assert_eq!(recording.started_by.as_deref(), Some("Claude Code"));
        let id = recording.meeting;
        assert!(id.ends_with("Pricing call"), "named as asked: {id}");
        assert!(!app.service_start(None, None).ok, "one recording at a time");
        app.pad = TextEdit::new("ship friday");
        app.save_pad();
        assert!(!app.service_write_up(&id, false).ok, "not while it records");

        // While it records, no other Runola can write it up.
        let library = runola_core::store::Library::open(std::env::var("RUNOLA_LIBRARY").unwrap()).unwrap();
        assert!(library.find(&id).unwrap().claim().is_err(), "the recording holds the meeting");

        std::thread::sleep(Duration::from_millis(2500));
        let stopped = app.service_stop(Some(Origin::you("the command line")));
        assert_eq!(stopped.meeting.as_deref(), Some(id.as_str()), "{stopped:?}");
        assert!(app.service_status().working.iter().any(|job| job.meeting == id), "writing up");
        let begun = Instant::now();
        while app.meeting(&id).unwrap().working() && begun.elapsed() < Duration::from_secs(30) {
            for update in app.engine.as_ref().unwrap().updates() {
                app.apply(update);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let status = app.service_status();
        assert!(status.working.is_empty() && status.problems.is_empty(), "{:?}", status.problems);
        assert_eq!(app.meeting(&id).unwrap().stage, Stage::Done);

        // Retitled from outside, it moves, keeps its id, and the window follows it.
        let uid = library.find(&id).unwrap().uid();
        let renamed = app.service_retitle(&uid, "Pricing, agreed").meeting.unwrap();
        assert!(renamed.ends_with("Pricing, agreed") && app.meeting(&renamed).is_some(), "{renamed}");
        assert_eq!(library.find(&uid).unwrap().id(), renamed);

        // Named on disk by someone else, then shown as it is.
        library.find(&uid).unwrap().rename_speaker("s1", "Priya").unwrap();
        assert!(app.service_changed(&uid).ok);
        app.select(&renamed);
        assert_eq!(app.open().unwrap().voice_name(Voice::Other(0)), "Priya");

        // A meeting made outside the window since it last looked is found.
        let made = library.create("Made elsewhere", jiff::ZonedDateTime::now()).unwrap();
        assert!(app.service_show(&made.id()).ok && app.selected.as_deref() == Some(made.id().as_str()));
        assert!(!app.service_write_up("no meeting is called this", false).ok);
        assert!(!app.service_stop(None).ok, "nothing is recording");

        assert!(std::env::var("XDG_DATA_HOME").is_ok_and(|home| home.contains("runola-real-test")));
        for id in [renamed, made.id()] {
            app.trash(&id);
        }
        assert!(app.meetings.is_empty(), "{:?}", app.toast);
    }

    /// Time spent sending and applying searches on the window's thread. The wait for the
    /// worker is measured separately, and is not counted as time spent in the update.
    /// `cargo run --release -p runola-cli --example bench -- --make <dir>` writes the library;
    /// run this with `RUNOLA_LIBRARY=<dir>` and a throwaway `XDG_CONFIG_HOME`.
    #[test]
    #[ignore = "times the window against a library made by the bench example"]
    fn first_search_of_a_large_library() {
        let library = std::env::var("RUNOLA_LIBRARY").expect("RUNOLA_LIBRARY names a made-up library");
        assert!(library.contains("bench"), "refusing to time a real library: {library}");
        let time = |what: &str, f: &mut dyn FnMut()| {
            let started = Instant::now();
            f();
            println!("window     {what:<44} {:>10.2} ms", started.elapsed().as_secs_f64() * 1000.0);
        };
        let (wake, ready) = std::sync::mpsc::channel();
        let mut app = App::default();
        time("open the library", &mut || {
            let wake = wake.clone();
            let engine = Engine::open(Arc::new(move || {
                let _ = wake.send(());
            }))
            .unwrap();
            app = App { meetings: engine.meetings().unwrap(), engine: Some(engine), ..App::default() };
        });
        let update = |app: &mut App, apply: fn(&mut App) -> bool| {
            let started = Instant::now();
            let mut spent = Duration::ZERO;
            loop {
                let before = Instant::now();
                let done = apply(app);
                spent += before.elapsed();
                if done {
                    break;
                }
                ready.recv_timeout(Duration::from_secs(10)).expect("worker woke the window");
            }
            (spent.as_secs_f64() * 1000.0, started.elapsed().as_secs_f64() * 1000.0)
        };
        let filter = |app: &mut App| {
            if app.refilter() {
                crate::palette::open_top_hit(app);
            }
            crate::palette::poll_top_hit(app);
            app.filter_current() && app.pending_search_open.is_none()
        };
        let palette = |app: &mut App| {
            app.palette.as_ref().is_some_and(crate::palette::Palette::current) || crate::palette::search_now(app)
        };
        for needle in ["zebra", "pricing", "e"] {
            app.invalidate_search();
            app.filter = TextEdit::new(needle);
            let (blocked, finished) = update(&mut app, filter);
            assert_eq!(app.hits.is_empty(), needle == "zebra");
            println!("window     first search for \"{needle}\": blocked {blocked:>8.4} ms, result {finished:>8.2} ms");
        }
        let id = app.meetings[0].id.clone();
        app.meetings[0].loaded = false;
        time("open a meeting", &mut || app.select(&id));

        // Let every letter get as far as it can in a pause in typing.
        for word in ["pricing", "zebra crossing", "hamburg needs saml"] {
            app.filter = TextEdit::new("");
            update(&mut app, filter);
            let mut worst = 0.0f64;
            let mut total = 0.0;
            for end in 1..=word.len() {
                app.filter = TextEdit::new(&word[..end]);
                let (ms, _) = update(&mut app, filter);
                (worst, total) = (worst.max(ms), total + ms);
            }
            let mean = total / word.len() as f64;
            println!("window     typing \"{word}\": mean {mean:>6.2} ms, worst {worst:>6.2} ms per keystroke");
        }
        let word = "hamburg needs saml zebra";
        let (mut worst, mut total) = (0.0f64, 0.0);
        for end in (1..word.len()).rev() {
            app.filter = TextEdit::new(&word[..end]);
            let (ms, _) = update(&mut app, filter);
            (worst, total) = (worst.max(ms), total + ms);
        }
        let mean = total / (word.len() - 1) as f64;
        println!("window     backspacing \"{word}\": mean {mean:>6.2} ms, worst {worst:>6.2} ms per keystroke");

        for word in ["pricing", "zebra crossing"] {
            app.invalidate_search();
            app.palette = Some(crate::palette::Palette::new(&app));
            let (mut worst, mut total, mut latest) = (0.0f64, 0.0, 0.0);
            for end in 1..=word.len() {
                app.palette.as_mut().unwrap().query = TextEdit::new(&word[..end]);
                let (ms, finished) = update(&mut app, palette);
                (worst, total, latest) = (worst.max(ms), total + ms, finished);
            }
            assert_eq!(app.palette.as_ref().unwrap().found.is_empty(), word == "zebra crossing");
            let mean = total / word.len() as f64;
            println!(
                "palette    typing \"{word}\" cold: mean {mean:>8.4} ms, worst {worst:>8.4} ms per keystroke, final result {latest:>8.2} ms"
            );
        }
    }

    /// A library on disk with one meeting whose write-up finished, as the app starts from it.
    fn launched(library: &runola_core::store::Library) -> App {
        let engine = Engine::on_library(library.clone(), Arc::new(|| {}));
        App { meetings: engine.meetings().unwrap(), engine: Some(engine), ..App::default() }
    }

    fn written_up_library() -> (tempfile::TempDir, runola_core::store::Library, String) {
        let dir = tempfile::tempdir().unwrap();
        let library = runola_core::store::Library::open(dir.path().join("Runola")).unwrap();
        let mut meeting =
            library.create("Pricing", "2026-11-10T09:00:00-05:00[America/Toronto]".parse().unwrap()).unwrap();
        meeting.set_enhanced("## Notes\n- A point", "model").unwrap();
        let id = meeting.id();
        (dir, library, id)
    }

    #[test]
    fn a_write_up_nobody_opened_is_still_new_after_a_relaunch_until_it_is_opened() {
        let (_dir, library, id) = written_up_library();
        let listed = |app: &App| {
            app.meetings.iter().filter(|m| m.unread && m.stage == Stage::Done).map(|m| m.id.clone()).collect::<Vec<_>>()
        };
        // Quit and launch, twice, without opening it.
        assert_eq!(listed(&launched(&library)), std::slice::from_ref(&id));
        assert_eq!(listed(&launched(&library)), std::slice::from_ref(&id));
        // Opening it is what reads it, for every launch after.
        let mut app = launched(&library);
        app.select(&id);
        assert!(!app.meeting(&id).unwrap().unread);
        assert!(listed(&launched(&library)).is_empty());
    }

    #[test]
    fn a_write_up_that_finishes_on_the_meeting_on_screen_is_read_and_stays_read() {
        let (_dir, library, id) = written_up_library();
        let mut app = launched(&library);
        let other = library.create("Other", "2026-11-10T10:00:00-05:00[America/Toronto]".parse().unwrap()).unwrap();
        app.refresh();
        app.select(&id);
        // Written up again while it is open: the write-up lands on disk as news.
        library.find(&id).unwrap().set_enhanced("## Notes\n- Newer", "model").unwrap();
        assert!(library.find(&id).unwrap().meta.notes_unread);
        app.apply(Update::Finished(id.clone(), Ok(())));
        assert!(!app.meeting(&id).unwrap().unread);
        assert!(!launched(&library).meeting(&id).unwrap().unread, "read on disk too");

        // The same finish for a meeting that isn't open is news.
        let mut waiting = library.find(&other.id()).unwrap();
        waiting.set_enhanced("## Notes", "model").unwrap();
        app.apply(Update::Finished(other.id(), Ok(())));
        assert!(app.meeting(&other.id()).unwrap().unread);
        assert!(launched(&library).meeting(&other.id()).unwrap().unread);
    }

    #[test]
    fn a_write_up_that_finishes_behind_a_closed_window_stays_unread_until_it_is_shown() {
        let (_dir, library, id) = written_up_library();
        let mut app = launched(&library);
        // Runola started at login, or closed to the tray: the meeting is selected, as a
        // recording started with no window is, and nobody is looking at it.
        app.window_stand_in = Some(false);
        app.select(&id);
        assert!(app.meeting(&id).unwrap().unread, "opened with no window, it hasn't been read");
        library.find(&id).unwrap().set_enhanced("## Notes\n- Newer", "model").unwrap();
        app.apply(Update::Finished(id.clone(), Ok(())));
        assert!(app.meeting(&id).unwrap().unread, "finished behind a closed window is news");
        assert!(library.find(&id).unwrap().meta.notes_unread, "and stays so on disk");
        assert!(!app.read_what_is_in_sight(), "still no window");
        assert!(launched(&library).meeting(&id).unwrap().unread, "and across a launch");

        // The window comes back with that meeting on its page: now it is read, both places.
        app.window_stand_in = Some(true);
        assert!(app.read_what_is_in_sight());
        assert!(!app.meeting(&id).unwrap().unread);
        assert!(!library.find(&id).unwrap().meta.notes_unread);
        assert!(!app.read_what_is_in_sight(), "once");

        // On another page of the window, the selected meeting isn't what is shown.
        library.find(&id).unwrap().set_enhanced("## Notes\n- Newest", "model").unwrap();
        app.view = View::People;
        app.apply(Update::Finished(id.clone(), Ok(())));
        assert!(app.meeting(&id).unwrap().unread, "People is showing, not the notes");
    }

    #[cfg(target_os = "linux")]
    mod perf;
}
