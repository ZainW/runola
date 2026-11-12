//! Meetings on disk: one folder each, every file readable without Runola.
//!
//! ```text
//! ~/Documents/Runola/
//!   2026-11-10 21.56 Weekly sync/
//!     meeting.json     title, times, speaker names, what produced what
//!     notes.md         what you typed during the meeting
//!     enhanced.md      the notes Runola wrote from yours plus the transcript
//!     transcript.json  who said what, when
//!     mic.ogg          your microphone
//!     system.ogg       everything the computer played
//! ```

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use jiff::Zoned;
use serde::{Deserialize, Serialize};

use crate::stt::Transcript;

const META: &str = "meeting.json";
const NOTES: &str = "notes.md";
const ENHANCED: &str = "enhanced.md";
const TRANSCRIPT: &str = "transcript.json";
pub const MIC_TRACK: &str = "mic.ogg";
pub const SYSTEM_TRACK: &str = "system.ogg";
pub const DEFAULT_TITLE: &str = "Untitled meeting";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Audio is still being written. Seen after a crash too.
    Recording,
    Recorded,
    Transcribed,
    Enhanced,
}

/// How loud a track got, so silent tracks are never sent for transcription.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct TrackStats {
    /// Highest absolute sample value, 0 to 1.
    pub peak: f32,
}

impl TrackStats {
    /// Below about -50 dBFS there is nothing but noise floor.
    pub fn has_audio(&self) -> bool {
        self.peak > 0.003
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Meta {
    pub title: String,
    pub started_at: Zoned,
    #[serde(default)]
    pub duration_ms: u64,
    pub status: Status,
    #[serde(default)]
    pub mic: TrackStats,
    #[serde(default)]
    pub system: TrackStats,
    /// Display names for the speaker ids used in the transcript.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub speakers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcribed_with: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enhanced_with: Option<String>,
    /// The speaker names the finished notes were written with, to tell when they are out of
    /// date. `None` for notes written before Runola kept track, which are taken as current.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enhanced_names: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone)]
pub struct Library {
    root: PathBuf,
}

impl Library {
    pub fn open(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        fs::create_dir_all(&root).with_context(|| format!("creating library at {}", root.display()))?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn create(&self, title: &str, started_at: Zoned) -> Result<Meeting> {
        let title = clean_title(title);
        let dir = free_dir(&self.root, &folder_name(&started_at, &title), None)?;
        fs::create_dir(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let meeting = Meeting {
            dir,
            meta: Meta {
                title,
                started_at,
                duration_ms: 0,
                status: Status::Recording,
                mic: TrackStats::default(),
                system: TrackStats::default(),
                speakers: BTreeMap::new(),
                transcribed_with: None,
                enhanced_with: None,
                enhanced_names: None,
            },
        };
        meeting.save()?;
        Ok(meeting)
    }

    /// Every meeting, newest first. Folders that aren't meetings are skipped, and so is a
    /// meeting whose `meeting.json` can't be read: one damaged folder must not hide the rest.
    pub fn meetings(&self) -> Result<Vec<Meeting>> {
        let mut meetings = Vec::new();
        for entry in fs::read_dir(&self.root).with_context(|| format!("reading {}", self.root.display()))? {
            let dir = entry?.path();
            if dir.join(META).is_file() {
                match Meeting::load(&dir) {
                    Ok(meeting) => meetings.push(meeting),
                    Err(e) => log::warn!("skipping {}: {e:#}", dir.display()),
                }
            }
        }
        meetings.sort_by_key(|m| std::cmp::Reverse(m.meta.started_at.timestamp()));
        Ok(meetings)
    }

    /// Finds a meeting by folder name, or by a unique fragment of one.
    pub fn find(&self, query: &str) -> Result<Meeting> {
        let exact = self.root.join(query);
        if exact.join(META).is_file() {
            return Meeting::load(exact);
        }
        let needle = query.to_lowercase();
        let mut hits: Vec<Meeting> =
            self.meetings()?.into_iter().filter(|m| m.id().to_lowercase().contains(&needle)).collect();
        match hits.len() {
            0 => bail!("no meeting matches \"{query}\" in {}", self.root.display()),
            1 => Ok(hits.remove(0)),
            n => bail!("\"{query}\" matches {n} meetings; use more of the folder name"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Meeting {
    dir: PathBuf,
    pub meta: Meta,
}

impl Meeting {
    pub fn load(dir: impl Into<PathBuf>) -> Result<Self> {
        let dir = dir.into();
        let path = dir.join(META);
        let json = fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        let meta = serde_json::from_str(&json).with_context(|| format!("parsing {}", path.display()))?;
        Ok(Self { dir, meta })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The folder name, which is how a meeting is addressed.
    pub fn id(&self) -> String {
        self.dir.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    pub fn mic_track(&self) -> PathBuf {
        self.dir.join(MIC_TRACK)
    }

    pub fn system_track(&self) -> PathBuf {
        self.dir.join(SYSTEM_TRACK)
    }

    pub fn save(&self) -> Result<()> {
        write_atomic(&self.dir.join(META), &serde_json::to_string_pretty(&self.meta)?)
    }

    /// Renames the meeting and its folder. Open audio files keep recording.
    pub fn set_title(&mut self, title: &str) -> Result<()> {
        let title = clean_title(title);
        let parent = self.dir.parent().context("meeting folder has no parent")?;
        let target = free_dir(parent, &folder_name(&self.meta.started_at, &title), Some(&self.dir))?;
        if target != self.dir {
            fs::rename(&self.dir, &target)
                .with_context(|| format!("renaming {} to {}", self.dir.display(), target.display()))?;
            self.dir = target;
        }
        self.meta.title = title;
        self.save()
    }

    pub fn notes(&self) -> Result<String> {
        read_optional(&self.dir.join(NOTES))
    }

    pub fn set_notes(&self, markdown: &str) -> Result<()> {
        write_atomic(&self.dir.join(NOTES), markdown)
    }

    pub fn enhanced(&self) -> Result<Option<String>> {
        let path = self.dir.join(ENHANCED);
        if !path.is_file() {
            return Ok(None);
        }
        Ok(Some(read_optional(&path)?))
    }

    pub fn set_enhanced(&mut self, markdown: &str, model: &str) -> Result<()> {
        write_atomic(&self.dir.join(ENHANCED), markdown)?;
        self.meta.enhanced_with = Some(model.to_owned());
        self.meta.enhanced_names = Some(self.meta.speakers.clone());
        self.meta.status = Status::Enhanced;
        self.save()
    }

    /// Whether speakers were named, or renamed, after the finished notes were written, so
    /// the notes still call them something else.
    pub fn notes_predate_names(&self) -> bool {
        self.meta.status == Status::Enhanced
            && self.meta.enhanced_names.as_ref().is_some_and(|names| *names != self.meta.speakers)
    }

    pub fn transcript(&self) -> Result<Option<Transcript>> {
        let path = self.dir.join(TRANSCRIPT);
        if !path.is_file() {
            return Ok(None);
        }
        let json = fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        Ok(Some(serde_json::from_str(&json).with_context(|| format!("parsing {}", path.display()))?))
    }

    pub fn set_transcript(&mut self, transcript: &Transcript) -> Result<()> {
        write_atomic(&self.dir.join(TRANSCRIPT), &serde_json::to_string_pretty(transcript)?)?;
        self.meta.transcribed_with = Some(transcript.engine.clone());
        // Re-transcribing an enhanced meeting keeps its notes.
        if self.meta.status != Status::Enhanced {
            self.meta.status = Status::Transcribed;
        }
        self.save()
    }

    /// The name shown for a speaker id: a rename if there is one, else a default.
    pub fn speaker_name(&self, id: &str) -> String {
        if let Some(name) = self.meta.speakers.get(id) {
            return name.clone();
        }
        match id.strip_prefix('s') {
            Some(n) => format!("Speaker {n}"),
            None => "You".to_owned(),
        }
    }

    pub fn rename_speaker(&mut self, id: &str, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            self.meta.speakers.remove(id);
        } else {
            self.meta.speakers.insert(id.to_owned(), name.to_owned());
        }
        self.save()
    }

    /// Throws away the transcript and the finished notes, leaving the recording and your own
    /// notes, so the meeting can be written up afresh (with another engine, say). Speaker
    /// names go too: a new transcript numbers its voices anew.
    pub fn forget_write_up(&mut self) -> Result<()> {
        for name in [TRANSCRIPT, ENHANCED] {
            match fs::remove_file(self.dir.join(name)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).with_context(|| format!("removing {name}")),
            }
        }
        self.meta.speakers.clear();
        (self.meta.transcribed_with, self.meta.enhanced_with) = (None, None);
        self.meta.enhanced_names = None;
        if self.meta.status != Status::Recording {
            self.meta.status = Status::Recorded;
        }
        self.save()
    }
}

/// Titles become folder names, so path separators and control characters go.
/// The date prefix means a title can never be `.` or `..` on its own.
fn clean_title(title: &str) -> String {
    let cleaned: String =
        title.chars().map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':') { ' ' } else { c }).collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        return DEFAULT_TITLE.to_owned();
    }
    // Leave room for the date prefix inside a 255-byte file name.
    let mut end = cleaned.len().min(120);
    while !cleaned.is_char_boundary(end) {
        end -= 1;
    }
    cleaned[..end].trim_end().to_owned()
}

fn folder_name(started_at: &Zoned, title: &str) -> String {
    format!("{} {title}", started_at.strftime("%Y-%m-%d %H.%M"))
}

/// `name` under `parent`, with a counter appended if something else has it.
fn free_dir(parent: &Path, name: &str, own: Option<&Path>) -> Result<PathBuf> {
    for n in 1..1000 {
        let candidate = parent.join(if n == 1 { name.to_owned() } else { format!("{name} ({n})") });
        if own == Some(candidate.as_path()) || !candidate.exists() {
            return Ok(candidate);
        }
    }
    bail!("too many meetings named \"{name}\"");
}

fn read_optional(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// Writes through a temp file so a crash never leaves a half-written file.
fn write_atomic(path: &Path, contents: &str) -> Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, contents).with_context(|| format!("writing {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stt::{Segment, YOU};

    fn at(text: &str) -> Zoned {
        text.parse().unwrap()
    }

    fn library() -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(dir.path().join("Runola")).unwrap();
        (dir, library)
    }

    #[test]
    fn folder_is_named_for_date_and_title() {
        let (_tmp, library) = library();
        let meeting = library.create("Weekly sync", at("2026-11-10T21:56:04[America/Toronto]")).unwrap();
        assert_eq!(meeting.id(), "2026-11-10 21.56 Weekly sync");
        assert_eq!(meeting.meta.status, Status::Recording);
    }

    #[test]
    fn hostile_titles_stay_inside_the_library() {
        let (_tmp, library) = library();
        let meeting = library.create("../../etc/passwd\n", at("2026-11-10T09:00:00[UTC]")).unwrap();
        assert_eq!(meeting.dir().parent().unwrap(), library.root());
        assert_eq!(meeting.meta.title, ".. .. etc passwd");
        let blank = library.create(" \t ", at("2026-11-10T09:01:00[UTC]")).unwrap();
        assert_eq!(blank.meta.title, DEFAULT_TITLE);
    }

    #[test]
    fn same_minute_same_title_gets_a_counter() {
        let (_tmp, library) = library();
        let when = at("2026-11-10T09:00:00[UTC]");
        let first = library.create("Standup", when.clone()).unwrap();
        let second = library.create("Standup", when).unwrap();
        assert_ne!(first.dir(), second.dir());
        assert_eq!(second.id(), "2026-11-10 09.00 Standup (2)");
    }

    #[test]
    fn renaming_moves_the_folder_and_keeps_its_files() {
        let (_tmp, library) = library();
        let mut meeting = library.create("", at("2026-11-10T09:00:00[UTC]")).unwrap();
        meeting.set_notes("- ship it").unwrap();
        meeting.set_title("Roadmap: Q1").unwrap();
        assert_eq!(meeting.id(), "2026-11-10 09.00 Roadmap Q1");
        assert_eq!(meeting.notes().unwrap(), "- ship it");
        let reloaded = library.find("roadmap").unwrap();
        assert_eq!(reloaded.meta.title, "Roadmap Q1");
        // Renaming to the name it already has is not a collision.
        meeting.set_title("Roadmap Q1").unwrap();
        assert_eq!(meeting.id(), "2026-11-10 09.00 Roadmap Q1");
    }

    #[test]
    fn meetings_list_newest_first_and_ignore_other_folders() {
        let (_tmp, library) = library();
        library.create("Old", at("2026-11-01T09:00:00[UTC]")).unwrap();
        library.create("New", at("2026-11-09T09:00:00[UTC]")).unwrap();
        fs::create_dir(library.root().join("not a meeting")).unwrap();
        // A meeting whose file was damaged is left out, not a reason to show nothing at all.
        fs::create_dir(library.root().join("damaged")).unwrap();
        fs::write(library.root().join("damaged").join(META), "{").unwrap();
        let titles: Vec<_> = library.meetings().unwrap().into_iter().map(|m| m.meta.title).collect();
        assert_eq!(titles, ["New", "Old"]);
    }

    #[test]
    fn transcript_and_speaker_names_roundtrip() {
        let (_tmp, library) = library();
        let mut meeting = library.create("Call", at("2026-11-10T09:00:00[UTC]")).unwrap();
        assert!(meeting.transcript().unwrap().is_none());
        let transcript = Transcript {
            engine: "test".into(),
            segments: vec![Segment { speaker: "s1".into(), start_ms: 0, end_ms: 900, text: "Hello".into() }],
        };
        meeting.set_transcript(&transcript).unwrap();
        meeting.rename_speaker("s1", "Priya").unwrap();

        let reloaded = library.find("Call").unwrap();
        assert_eq!(reloaded.transcript().unwrap().unwrap(), transcript);
        assert_eq!(reloaded.meta.status, Status::Transcribed);
        assert_eq!(reloaded.speaker_name("s1"), "Priya");
        assert_eq!(reloaded.speaker_name("s2"), "Speaker 2");
        assert_eq!(reloaded.speaker_name(YOU), "You");
    }

    #[test]
    fn forgetting_a_write_up_keeps_the_recording_and_your_notes() {
        let (_tmp, library) = library();
        let mut meeting = library.create("Call", at("2026-11-10T09:00:00[UTC]")).unwrap();
        meeting.set_notes("- mine").unwrap();
        fs::write(meeting.mic_track(), b"audio").unwrap();
        let said = Segment { speaker: "s1".into(), start_ms: 0, end_ms: 900, text: "Hello".into() };
        meeting.set_transcript(&Transcript { engine: "test".into(), segments: vec![said] }).unwrap();
        meeting.rename_speaker("s1", "Priya").unwrap();
        meeting.set_enhanced("## Notes", "model").unwrap();

        meeting.forget_write_up().unwrap();
        let reloaded = library.find("Call").unwrap();
        assert_eq!(reloaded.meta.status, Status::Recorded);
        assert!(reloaded.transcript().unwrap().is_none() && reloaded.enhanced().unwrap().is_none());
        assert!(reloaded.meta.speakers.is_empty() && reloaded.meta.transcribed_with.is_none());
        assert_eq!(reloaded.notes().unwrap(), "- mine");
        assert!(reloaded.mic_track().is_file(), "the recording is untouched");
        // Doing it twice is harmless.
        meeting.forget_write_up().unwrap();
    }

    #[test]
    fn notes_written_before_a_rename_are_out_of_date_until_written_again() {
        let (_tmp, library) = library();
        let mut meeting = library.create("Call", at("2026-11-10T09:00:00[UTC]")).unwrap();
        let said = Segment { speaker: "s1".into(), start_ms: 0, end_ms: 900, text: "Hello".into() };
        meeting.set_transcript(&Transcript { engine: "test".into(), segments: vec![said] }).unwrap();
        assert!(!meeting.notes_predate_names(), "no notes yet");
        meeting.set_enhanced("## Notes", "model").unwrap();
        assert!(!meeting.notes_predate_names());

        meeting.rename_speaker("s1", "Priya").unwrap();
        assert!(library.find("Call").unwrap().notes_predate_names());

        meeting.rename_speaker("s1", "").unwrap();
        assert!(!meeting.notes_predate_names(), "back to the names the notes were written with");
        meeting.rename_speaker("s1", "Priya").unwrap();
        meeting.set_enhanced("## Notes, with Priya", "model").unwrap();
        assert!(!library.find("Call").unwrap().notes_predate_names());

        // Notes from before Runola kept track of names are taken as written with them.
        meeting.meta.enhanced_names = None;
        meeting.rename_speaker("s1", "Priya Raman").unwrap();
        assert!(!library.find("Call").unwrap().notes_predate_names());
    }

    #[test]
    fn ambiguous_lookup_is_an_error() {
        let (_tmp, library) = library();
        library.create("Standup", at("2026-11-09T09:00:00[UTC]")).unwrap();
        library.create("Standup", at("2026-11-10T09:00:00[UTC]")).unwrap();
        assert!(library.find("standup").is_err());
        assert!(library.find("2026-11-10").is_ok());
    }
}
