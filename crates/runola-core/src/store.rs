//! Meetings on disk: one folder each, every file readable without Runola.
//!
//! ```text
//! ~/Documents/Runola/
//!   2026-11-10 21.56 Weekly sync/
//!     meeting.json     title, times, speaker names, what produced what
//!     notes.md         what you typed during the meeting
//!     enhanced.md      the notes Runola wrote from yours plus the transcript
//!     transcript.json  who said what, when
//!     action-items.json which action items are ticked off (see `action_items`)
//!     mic.partial.json one track's transcript, while a write-up that failed part-way waits
//!     mic.ogg          your microphone
//!     system.ogg       everything the computer played
//! ```
//!
//! An imported recording (a Zoom download, a voice memo) is one mixed track with nobody's
//! microphone apart, so it is kept as `system.ogg` alone, and `meeting.json` names the file it
//! came from. Older Runolas read it as a recording with the microphone silent: one track,
//! diarized into speakers, which is what it is.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use jiff::ZonedDateTime;
use serde::{Deserialize, Serialize};

use crate::stt::{Partials, Track, Transcript, Utterance};

const META: &str = "meeting.json";
const NOTES: &str = "notes.md";
const ENHANCED: &str = "enhanced.md";
const TRANSCRIPT: &str = "transcript.json";
/// New finished notes that would have replaced ones changed by hand meanwhile.
const ENHANCED_NEW: &str = "enhanced.new.md";
const REWRITE: &str = ".write-up-staging";
const ROLLBACK: &str = ".write-up-rollback.json";
const WRITE_UP_FILES: [&str; 4] = [TRANSCRIPT, ENHANCED, ENHANCED_NEW, NOTES_PARTS];
/// Notes on the parts of a transcript too long to send whole, kept until the finished notes
/// are saved, so a retry doesn't pay for them again.
pub(crate) const NOTES_PARTS: &str = ".notes-parts.json";
/// One track's transcript, kept until the whole transcript is saved, so a retry only
/// transcribes the track that failed.
const PARTIAL: &str = "partial";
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
    pub started_at: ZonedDateTime,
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
    /// A write-up finished and the window hasn't opened the meeting since. Only a write-up sets
    /// it (not an edit by hand, a speaker rename or a recovered draft), and opening the meeting
    /// in the window clears it. Absent means read, so a meeting.json from before this field is
    /// read, and an older Runola that rewrites the file drops it: that only reads as "read".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub notes_unread: bool,
    /// The finished notes were changed by hand since they were written.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub notes_edited: bool,
    /// Left out of everything assistants can see, search included.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_from_assistants: bool,
    /// Keeps the recording whatever the recording retention setting says.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_audio: bool,
    /// What went wrong while recording without ending it, such as a track that couldn't be
    /// read back after a crash.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
    /// Why the last write-up failed, until one gets through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<Failure>,
    /// The user stopped the write-up. Wait until they ask to start it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub write_up_stopped: bool,
    /// The kind of meeting the notes are written for, when it isn't the one Settings chooses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// Made from a recording imported from a file, rather than recorded here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported: Option<Imported>,
    /// The audio was deleted for being older than Settings keeps recordings. The transcript and
    /// notes stay, but it can never be transcribed again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_removed: Option<AudioRemoved>,
}

impl Meta {
    /// A meeting about to be recorded: nothing in it yet.
    pub fn new(title: String, started_at: ZonedDateTime) -> Meta {
        Meta {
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
            notes_unread: false,
            notes_edited: false,
            keep_from_assistants: false,
            keep_audio: false,
            problems: Vec::new(),
            failed: None,
            write_up_stopped: false,
            template: None,
            imported: None,
            audio_removed: None,
        }
    }
}

/// Where an imported meeting's audio came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Imported {
    /// The file's name, never its path.
    pub file: String,
    /// What it was, as people call it: "M4A", "WebM".
    pub format: String,
    /// When it was imported. Keeping recordings counts from here for it, not from when it was
    /// recorded, so an old file isn't deleted the day it comes in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<jiff::Timestamp>,
}

/// When a meeting's audio was deleted, and how long recordings were kept then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioRemoved {
    pub at: jiff::Timestamp,
    pub after_days: u32,
}

/// A write-up that failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub reason: String,
    /// Trying again unchanged won't help: a missing key, say, rather than a dropped connection.
    /// Only a failure that isn't lasting is retried by itself.
    pub lasting: bool,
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

    pub fn create(&self, title: &str, started_at: ZonedDateTime) -> Result<Meeting> {
        let title = clean_title(title);
        let dir = free_dir(&self.root, &folder_name(&started_at, &title), None)?;
        fs::create_dir(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let meeting = Meeting { dir, meta: Meta::new(title, started_at), follow_links: true };
        meeting.save()?;
        Ok(meeting)
    }

    /// Publishes a finished, handwritten meeting only after the notes and privacy setting exist.
    pub fn create_notes_only(&self, title: &str, text: &str, hidden: bool) -> Result<Meeting> {
        let stage = self.stage()?;
        let mut meta = Meta::new(title.to_string(), ZonedDateTime::now());
        meta.status = Status::Enhanced;
        meta.notes_edited = true;
        meta.keep_from_assistants = hidden;
        let staged = Meeting { dir: stage.dir().to_path_buf(), meta: meta.clone(), follow_links: true };
        staged.save()?;
        staged.write_notes(&staged.uid(), NotesFile::Finished { edited: true }, || Some(NotesChange::Replace(text)))?;
        self.adopt(stage, meta)
    }

    /// A hidden folder in the library to build a meeting in, out of sight until
    /// [`Library::adopt`] moves it into place whole. Dropped without that, it goes, with
    /// whatever was put in it. Ones a crash left behind are cleared away here, once old.
    pub fn stage(&self) -> Result<Staged> {
        let six_hours = std::time::Duration::from_secs(6 * 60 * 60);
        if let Ok(entries) = fs::read_dir(&self.root) {
            for entry in entries.flatten() {
                let stale = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > six_hours));
                if entry.file_name().to_string_lossy().starts_with(STAGING) && stale {
                    let _ = fs::remove_dir_all(entry.path());
                }
            }
        }
        let now = jiff::Timestamp::now().as_nanosecond();
        let name = format!("{STAGING}{}-{now:x}", std::process::id());
        let dir = self.root.join(name);
        fs::create_dir(&dir).with_context(|| format!("creating {}", dir.display()))?;
        Ok(Staged { dir: Some(dir) })
    }

    /// Makes a staged folder a meeting: writes `meta` into it and moves it into the library
    /// under the meeting's name, in one step, so the library never holds half of it.
    pub fn adopt(&self, mut staged: Staged, mut meta: Meta) -> Result<Meeting> {
        let from = staged.dir().to_path_buf();
        meta.title = clean_title(&meta.title);
        let name = folder_name(&meta.started_at, &meta.title);
        write_atomic(&from.join(META), &serde_json::to_string_pretty(&meta)?)?;
        // Another meeting may take the name between looking and moving: then the next one.
        let mut last = None;
        for _ in 0..5 {
            let dir = free_dir(&self.root, &name, None)?;
            match rename_new(&from, &dir) {
                Ok(()) => {
                    staged.dir = None;
                    let _ = crate::fsx::sync_dir(&self.root);
                    return Ok(Meeting { dir, meta, follow_links: true });
                }
                Err(e) if dir.exists() => last = Some(e),
                Err(e) => return Err(e).with_context(|| format!("moving the new meeting to {}", dir.display())),
            }
        }
        Err(last.map_or_else(|| anyhow::anyhow!("no free name"), anyhow::Error::from))
            .with_context(|| format!("moving the new meeting into {}", self.root.display()))
    }

    /// Whether `dir` already holds a meeting, judged from its first few hundred entries
    /// without reading any of them, so even a home folder answers at once.
    pub fn holds_meetings(dir: &Path) -> bool {
        fs::read_dir(dir).is_ok_and(|entries| entries.take(500).flatten().any(|e| e.path().join(META).is_file()))
    }

    /// Every meeting, newest first. Folders that aren't meetings are skipped, and so is a
    /// meeting whose `meeting.json` can't be read: one damaged folder must not hide the rest.
    /// A link in the library to a folder elsewhere counts: someone put it there on purpose.
    pub fn meetings(&self) -> Result<Vec<Meeting>> {
        Ok(self.meetings_with(true)?.0)
    }

    /// The meetings assistants may see in the library: folders that really sit inside it, with
    /// no link in the library standing for another folder. The library's own root may be a link.
    /// Also says how many meetings' details couldn't be read, without naming any of them.
    pub fn assistant_meetings_with_unreadable(&self) -> Result<(Vec<Meeting>, usize)> {
        self.meetings_with(false)
    }

    pub fn assistant_meetings(&self) -> Result<Vec<Meeting>> {
        Ok(self.assistant_meetings_with_unreadable()?.0)
    }

    fn meetings_with(&self, follow_folder_links: bool) -> Result<(Vec<Meeting>, usize)> {
        let mut dirs = Vec::new();
        for entry in fs::read_dir(&self.root).with_context(|| format!("reading {}", self.root.display()))? {
            dirs.push(entry?.path());
        }
        let root_canon = fs::canonicalize(&self.root).unwrap_or_else(|_| self.root.clone());
        // Every command and every assistant call starts here, so the files are read on all
        // cores at once.
        let load = |part: &[PathBuf]| -> (Vec<Meeting>, usize) {
            let mut meetings = Vec::new();
            let mut unreadable = 0usize;
            for dir in part {
                // A meeting still being put together (see [`Library::stage`]) isn't one yet.
                if dir.file_name().is_some_and(|name| name.to_string_lossy().starts_with(STAGING)) {
                    continue;
                }
                if !follow_folder_links && !real_entry(&root_canon, dir) {
                    continue;
                }
                match Meeting::load_inner(dir, follow_folder_links) {
                    Ok(Some(meeting)) => meetings.push(meeting),
                    Ok(None) => {}
                    Err(e) => {
                        if follow_folder_links {
                            log::warn!("skipping {}: {e:#}", dir.display());
                        } else {
                            // Visibility is in the unreadable file, so even its folder name is
                            // kept from the assistant and its host.
                            unreadable += 1;
                        }
                    }
                }
            }
            (meetings, unreadable)
        };
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let chunk = dirs.len().div_ceil(threads).max(64);
        let (mut meetings, unreadable) = if dirs.len() <= chunk {
            load(&dirs)
        } else {
            std::thread::scope(|scope| {
                let workers: Vec<_> = dirs.chunks(chunk).map(|part| scope.spawn(move || load(part))).collect();
                let mut meetings = Vec::new();
                let mut unreadable = 0;
                for worker in workers {
                    let (found, bad) = worker.join().expect("a thread reading meetings panicked");
                    meetings.extend(found);
                    unreadable += bad;
                }
                (meetings, unreadable)
            })
        };
        meetings.sort_by_key(|m| std::cmp::Reverse(m.meta.started_at.timestamp()));
        if !follow_folder_links && unreadable > 0 {
            log::warn!("{}", unreadable_details_line(unreadable));
        }
        Ok((meetings, unreadable))
    }

    /// Finds a meeting by what people (and assistants) call it: `last` for the newest, its
    /// [`Meeting::uid`], its folder name, or a fragment of the folder name that only one
    /// meeting has. Nothing outside the library is ever reached: a folder name must be a
    /// single plain name, not a path.
    pub fn find(&self, query: &str) -> Result<Meeting> {
        let query = query.trim();
        if query.is_empty() {
            bail!("which meeting? Give its name, part of it, or `last`");
        }
        if is_reserved(query) {
            return self
                .meetings()?
                .into_iter()
                .next()
                .with_context(|| format!("no meetings in {} yet", self.root.display()));
        }
        if let Some(meeting) = self.load_exact(query)? {
            return Ok(meeting);
        }
        resolve_in(&self.meetings()?, query)
    }

    /// Loads the meeting whose folder is exactly `query`, without reading the other folders.
    /// Nothing outside the library is ever reached: the name must be one plain folder name.
    pub fn load_exact(&self, query: &str) -> Result<Option<Meeting>> {
        self.load_exact_with(query, true)
    }

    /// A folder name is only a fast path. Never match a fragment or a similarly named meeting.
    pub fn find_by_uid(&self, uid: &str, hint: &str) -> Result<Meeting> {
        if let Some(meeting) = self.load_exact(hint)?
            && meeting.uid() == uid
        {
            return Ok(meeting);
        }
        let mut matches = self.meetings()?.into_iter().filter(|meeting| meeting.uid() == uid);
        let found = matches.next().ok_or(NotesMeetingGone)?;
        anyhow::ensure!(matches.next().is_none(), "more than one meeting has this uid");
        Ok(found)
    }

    /// Like [`Library::load_exact`], for assistants: a linked folder, or one whose real folder
    /// isn't directly inside the library's real folder, doesn't exist.
    pub fn load_exact_for_assistants(&self, query: &str) -> Result<Option<Meeting>> {
        self.load_exact_with(query, false)
    }

    fn load_exact_with(&self, query: &str, follow_folder_links: bool) -> Result<Option<Meeting>> {
        let query = query.trim();
        if !is_plain_name(query) || is_reserved(query) || query.starts_with(STAGING) {
            return Ok(None);
        }
        let exact = self.root.join(query);
        if follow_folder_links {
            if exact.is_dir() {
                return Meeting::load_inner(exact, true);
            }
            return Ok(None);
        }
        let root_canon = fs::canonicalize(&self.root).unwrap_or_else(|_| self.root.clone());
        if real_entry(&root_canon, &exact) {
            return Meeting::load_inner(exact, false);
        }
        Ok(None)
    }
}

/// Whether `dir` is a real folder directly inside `root_canon`, not a link or something reached
/// through one.
fn real_entry(root_canon: &Path, dir: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(dir) else { return false };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    fs::canonicalize(dir).is_ok_and(|real| real.parent() == Some(root_canon))
}

/// Opens a file directly inside a meeting folder for reading. When `follow_links` is false
/// (an assistant read), a symbolic link is not a file: on Unix it is opened with `O_NOFOLLOW`
/// so the check cannot be raced. Reading never blocks on a FIFO: Unix opens with `O_NONBLOCK`
/// and checks the opened file with `fstat`, and elsewhere a non-regular file is refused before
/// opening. Anything that isn't a regular file is an error, so a FIFO counts as unreadable
/// rather than hanging or looking absent.
pub fn open_inside(dir: &Path, name: &str, follow_links: bool) -> Result<Option<fs::File>> {
    anyhow::ensure!(is_plain_name(name), "expected a file name");
    let path = dir.join(name);
    let context = || format!("reading {}", path.display());
    #[cfg(not(unix))]
    {
        let checked = if follow_links { fs::metadata(&path) } else { fs::symlink_metadata(&path) };
        match checked {
            Ok(meta) if !follow_links && meta.file_type().is_symlink() => return Ok(None),
            Ok(meta) if !meta.is_file() => {
                return Err(anyhow::anyhow!("{} is not a regular file", path.display()));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) if !follow_links => return Err(e.into()),
            Err(e) => return Err(e).with_context(context),
        }
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut flags = libc::O_NONBLOCK;
        if !follow_links {
            flags |= libc::O_NOFOLLOW;
        }
        options.custom_flags(flags);
    }
    let file = match options.open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        #[cfg(unix)]
        Err(e) if !follow_links && e.raw_os_error() == Some(libc::ELOOP) => return Ok(None),
        Err(e) if !follow_links => return Err(e.into()),
        Err(e) => return Err(e).with_context(context),
    };
    match file.metadata() {
        Ok(meta) if meta.is_file() => Ok(Some(file)),
        Ok(_) => Err(anyhow::anyhow!("{} is not a regular file", path.display())),
        Err(e) if !follow_links => Err(e.into()),
        Err(e) => Err(e).with_context(context),
    }
}

/// Picks the meeting `query` means from `meetings` (newest first): `last`, a uid, a folder
/// name, or a fragment of a folder name that only one of them has. Only `meetings` are
/// searched, so whoever chose them chose what can be found.
pub fn resolve_in(meetings: &[Meeting], query: &str) -> Result<Meeting> {
    let query = query.trim();
    if query.is_empty() {
        bail!("which meeting? Give its id, its name, part of it, or `last`");
    }
    if is_reserved(query) {
        return meetings.first().cloned().context("no meetings have been recorded yet");
    }
    if let Some(found) = meetings.iter().find(|m| m.id() == query) {
        return Ok(found.clone());
    }
    // A copied folder shares its original's id, so an id can match more than one.
    let same_id: Vec<&Meeting> = meetings.iter().filter(|m| m.uid() == query).collect();
    let needle = query.to_lowercase();
    let hits: Vec<&Meeting> = match same_id.is_empty() {
        true => meetings.iter().filter(|m| m.id().to_lowercase().contains(&needle)).collect(),
        false => same_id,
    };
    match hits.as_slice() {
        [] => bail!("no meeting matches \"{query}\""),
        [one] => Ok((*one).clone()),
        many => {
            let some: Vec<String> = many.iter().take(5).map(|m| format!("  {}  {}", m.uid(), m.id())).collect();
            let more = if many.len() > 5 { format!("\n  …and {} more", many.len() - 5) } else { String::new() };
            bail!(
                "\"{query}\" matches {} meetings; use more of the name, or an id:\n{}{more}",
                many.len(),
                some.join("\n")
            )
        }
    }
}

/// What a folder a meeting is being put together in starts with. Meeting folders start
/// with a date, so never with this.
const STAGING: &str = ".importing-";

/// A folder a meeting is being put together in: see [`Library::stage`].
#[derive(Debug)]
pub struct Staged {
    dir: Option<PathBuf>,
}

impl Staged {
    pub fn dir(&self) -> &Path {
        self.dir.as_deref().expect("a staged folder is only emptied when adopted")
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(dir) = self.dir.take()
            && let Err(e) = fs::remove_dir_all(&dir)
        {
            log::warn!("couldn't remove {}: {e}", dir.display());
        }
    }
}

/// Renames `from` to `to`, which must not exist. A plain rename would replace an empty
/// folder there; this never replaces anything.
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() {
        return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists));
    }
    fs::rename(from, to)
}

/// A reference the resolver knows: `last`, or another word for the newest meeting.
fn is_reserved(query: &str) -> bool {
    matches!(query.trim().to_lowercase().as_str(), "last" | "latest")
}

/// How an assistant is told, by count only, that some meetings' details couldn't be read.
pub fn unreadable_details_line(count: usize) -> String {
    match count {
        1 => "1 meeting's details couldn't be read".to_string(),
        n => format!("{n} meetings' details couldn't be read"),
    }
}

/// A file name of its own, not a path: no separators, no `.` or `..`.
fn is_plain_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!((parts.next(), parts.next()), (Some(std::path::Component::Normal(part)), None) if part == name)
}

#[cfg(any(test, feature = "test-notes-io"))]
thread_local! {
    /// Makes this thread's next [`Meeting::modify`] fail, as a crash between saving a file and
    /// recording it in `meeting.json` would.
    pub(crate) static FAIL_NEXT_MODIFY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Makes this thread's next audio file deletion fail, as a file the system won't let go
    /// of would.
    #[cfg(test)]
    pub(crate) static FAIL_NEXT_REMOVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(feature = "test-notes-io")]
#[doc(hidden)]
pub fn fail_next_modify() {
    FAIL_NEXT_MODIFY.with(|fail| fail.set(true));
}

#[derive(Debug, Clone)]
pub struct Meeting {
    dir: PathBuf,
    pub meta: Meta,
    /// Whether a linked content file counts as the meeting's own. Assistants read with this off,
    /// so a symlink to another meeting's notes or transcript is simply not there.
    follow_links: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotesFile {
    Pad,
    Finished { edited: bool },
}

pub enum NotesChange<'a> {
    Replace(&'a str),
    Append { text: &'a str, date: &'a str },
}

/// Whether `disk` already ends with `text` as whole lines, so adding it again would only
/// repeat it. "book" does not end with the note "ok".
fn ends_with_lines(disk: &str, text: &str) -> bool {
    let (disk, text) = (disk.trim_end(), text.trim());
    text.is_empty() || disk == text || disk.strip_suffix(text).is_some_and(|before| before.ends_with('\n'))
}

#[derive(Debug)]
pub struct NotesMeetingGone;

impl std::fmt::Display for NotesMeetingGone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the original meeting is no longer in this folder")
    }
}

impl std::error::Error for NotesMeetingGone {}

#[derive(Debug, PartialEq, Eq)]
pub enum NotesWritten {
    Saved,
    AlreadySaved,
    Superseded,
}

/// The new text is visible, but flushing the rename or recording the edit flag failed.
pub struct NotesPublished {
    pub text: String,
    cause: anyhow::Error,
}

impl std::fmt::Debug for NotesPublished {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NotesPublished").field("cause", &self.cause).finish_non_exhaustive()
    }
}

impl std::fmt::Display for NotesPublished {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the notes file was replaced, but the save couldn't finish")
    }
}

impl std::error::Error for NotesPublished {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.cause.as_ref())
    }
}

#[derive(Debug)]
struct NotesSuperseded;

impl std::fmt::Display for NotesSuperseded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a newer draft is waiting")
    }
}

impl std::error::Error for NotesSuperseded {}

impl Meeting {
    pub fn load(dir: impl Into<PathBuf>) -> Result<Self> {
        Self::load_with(dir, true)
    }

    /// A meeting as an assistant's write-up reads it: a linked folder file is absent, never
    /// followed out of the library.
    pub fn load_for_assistants(dir: impl Into<PathBuf>) -> Result<Self> {
        Self::load_with(dir, false)
    }

    /// Whether this meeting was loaded for an assistant, so links out of its folder aren't
    /// followed.
    pub fn reads_for_assistants(&self) -> bool {
        !self.follow_links
    }

    fn load_with(dir: impl Into<PathBuf>, follow_links: bool) -> Result<Self> {
        let dir = dir.into();
        match Self::load_inner(dir.clone(), follow_links)? {
            Some(meeting) => Ok(meeting),
            None if follow_links => Err(anyhow::Error::from(std::io::Error::from(std::io::ErrorKind::NotFound))
                .context(format!("reading {}", dir.join(META).display()))),
            None => bail!("the meeting's details can't be read"),
        }
    }

    fn load_inner(dir: impl Into<PathBuf>, follow_links: bool) -> Result<Option<Self>> {
        let dir = dir.into();
        let path = dir.join(META);
        let unreadable = || anyhow::anyhow!("the meeting's details can't be read");
        let mut file = match open_inside(&dir, META, follow_links) {
            Ok(Some(file)) => file,
            Ok(None) => return Ok(None),
            Err(e) if follow_links => return Err(e),
            Err(_) => return Err(unreadable()),
        };
        let mut json = String::new();
        if let Err(e) = file.read_to_string(&mut json) {
            return Err(if follow_links {
                anyhow::Error::from(e).context(format!("reading {}", path.display()))
            } else {
                unreadable()
            });
        }
        let meta = match serde_json::from_str(&json) {
            Ok(meta) => meta,
            Err(e) if follow_links => {
                return Err(anyhow::Error::from(e).context(format!("parsing {}", path.display())));
            }
            Err(_) => return Err(unreadable()),
        };
        let mut meeting = Self { dir, meta, follow_links };
        // A rewrite never changes these files until the replacement is ready. A crash in
        // that final swap leaves a rollback record for the next reader that can claim it.
        if meeting.has_inside(ROLLBACK)
            && let Ok(_claim) = meeting.claim()
        {
            let _notes = meeting.hold("notes")?;
            meeting.rollback_rewrite()?;
        }
        Ok(Some(meeting))
    }

    /// Why a content file couldn't be read: for assistants, the meeting and the kind of file,
    /// never a path.
    pub(crate) fn file_error(&self, kind: &str, why: anyhow::Error) -> anyhow::Error {
        if self.follow_links {
            why
        } else {
            anyhow::anyhow!("Meeting \"{}\" (id {}): its {kind} can't be read", self.meta.title, self.uid())
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The path to a recording track for the transcriber. A person's linked track is followed
    /// (the path handed on is the real file, so opening it with no-follow still works). For an
    /// assistant a link, FIFO or anything but a readable regular file is refused before any
    /// upload.
    pub(crate) fn recording_track(&self, name: &str) -> Result<PathBuf> {
        let path = self.dir.join(name);
        if self.follow_links {
            return Ok(fs::canonicalize(&path).unwrap_or(path));
        }
        match open_inside(&self.dir, name, false) {
            Ok(Some(_file)) => Ok(path),
            Ok(None) => Err(self.file_error("recording", anyhow::anyhow!("its recording can't be read"))),
            Err(e) => Err(self.file_error("recording", e)),
        }
    }

    /// For recovering a cut-short recording for an assistant: linked or non-regular tracks are
    /// refused before anything opens them.
    pub(crate) fn refuse_linked_tracks(&self) -> Result<()> {
        if self.follow_links {
            return Ok(());
        }
        for name in [MIC_TRACK, SYSTEM_TRACK] {
            let path = self.dir.join(name);
            match fs::symlink_metadata(&path) {
                Ok(meta) if !meta.file_type().is_symlink() && meta.is_file() => {}
                Ok(_) => return Err(self.file_error("recording", anyhow::anyhow!("its recording can't be read"))),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(self.file_error("recording", e.into())),
            }
        }
        Ok(())
    }

    /// Opens a file inside this meeting's folder for reading, without following a link when
    /// this meeting was loaded for assistants ([`open_inside`]).
    fn open_content(&self, name: &str) -> Result<Option<fs::File>> {
        open_inside(&self.dir, name, self.follow_links)
    }

    fn has_inside(&self, name: &str) -> bool {
        self.open_content(name).is_ok_and(|file| file.is_some())
    }

    pub(crate) fn read_inside_bytes(&self, name: &str, kind: &str) -> Result<Option<Vec<u8>>> {
        let Some(mut file) = self.open_content(name).map_err(|e| self.file_error(kind, e))? else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        match file.read_to_end(&mut bytes) {
            Ok(_) => Ok(Some(bytes)),
            Err(e) if self.follow_links => {
                Err(anyhow::Error::from(e).context(format!("reading {}", self.dir.join(name).display())))
            }
            Err(e) => Err(self.file_error(kind, e.into())),
        }
    }

    pub(crate) fn read_inside_string(&self, name: &str, kind: &str) -> Result<Option<String>> {
        let Some(bytes) = self.read_inside_bytes(name, kind)? else { return Ok(None) };
        String::from_utf8(bytes).map(Some).map_err(|e| {
            if self.follow_links {
                anyhow::Error::from(e).context(format!("reading {}", self.dir.join(name).display()))
            } else {
                self.file_error(kind, e.into())
            }
        })
    }

    /// Reads `meeting.json` again.
    pub fn reload(&mut self) -> Result<()> {
        let mut fresh = Meeting::load_with(&self.dir, self.follow_links)?;
        std::mem::swap(self, &mut fresh);
        Ok(())
    }

    /// The folder name, which is how a meeting is addressed.
    pub fn id(&self) -> String {
        self.dir.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    /// An id that survives renaming, unlike the folder name: `m` and the moment the meeting
    /// started, to the nanosecond, in base 32. Derived rather than stored, so every meeting
    /// already has one and reading one never writes.
    pub fn uid(&self) -> String {
        uid_for(&self.meta.started_at)
    }

    pub fn mic_track(&self) -> PathBuf {
        self.dir.join(MIC_TRACK)
    }

    pub fn system_track(&self) -> PathBuf {
        self.dir.join(SYSTEM_TRACK)
    }

    /// The audio files in the folder: both tracks, and any piece of one a write-up cut off to
    /// send in parts and didn't get to remove.
    pub fn audio_files(&self) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(&self.dir) else { return Vec::new() };
        let cut = |name: &str| [".mic.part", ".system.part"].iter().any(|stem| name.starts_with(stem));
        let mut found: Vec<PathBuf> = entries
            .flatten()
            .filter(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                name.ends_with(".ogg") && (name == MIC_TRACK || name == SYSTEM_TRACK || cut(&name))
            })
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.path())
            .collect();
        found.sort();
        found
    }

    /// Deletes the audio, keeping the transcript and notes, and notes that it went. Noted
    /// first, so nothing tries to transcribe the meeting again once a file is gone. If not one
    /// file could be deleted, the note is taken back: the recording is all still there. The
    /// caller holds the [`Claim`]. Returns how many bytes were freed.
    pub fn remove_audio(&mut self, after_days: u32, _claim: &Claim) -> Result<u64> {
        let removed = AudioRemoved { at: jiff::Timestamp::now(), after_days };
        let marked_here = self.meta.audio_removed.is_none();
        if marked_here {
            self.modify(|meta| meta.audio_removed = Some(removed))?;
        }
        let (mut freed, mut deleted) = (0, 0);
        for file in self.audio_files() {
            let size = fs::metadata(&file).map_or(0, |m| m.len());
            #[cfg(test)]
            if FAIL_NEXT_REMOVE.with(|fail| fail.replace(false)) {
                return self.unmark_unless(deleted, marked_here, anyhow::anyhow!("{} is held", file.display()));
            }
            if let Err(e) = remove_if_there(&file) {
                return self.unmark_unless(deleted, marked_here, e);
            }
            freed += size;
            deleted += 1;
        }
        Ok(freed)
    }

    /// After a removal failed: takes back the note that the audio went if none of it did.
    fn unmark_unless(&mut self, deleted: usize, marked_here: bool, why: anyhow::Error) -> Result<u64> {
        if deleted == 0 && marked_here {
            self.modify(|meta| meta.audio_removed = None)?;
        }
        Err(why)
    }

    /// Whether the audio is noted as removed though every track that heard anything is still
    /// here: a removal cut off before it deleted anything.
    pub fn removal_unfinished(&self) -> bool {
        let there = |heard: bool, name: &str| !heard || self.has_inside(name);
        self.meta.audio_removed.is_some()
            && (self.meta.mic.has_audio() || self.meta.system.has_audio())
            && there(self.meta.mic.has_audio(), MIC_TRACK)
            && there(self.meta.system.has_audio(), SYSTEM_TRACK)
    }

    /// Takes back the note that the audio went, after [`Self::removal_unfinished`].
    pub fn unmark_audio_removed(&mut self, _claim: &Claim) -> Result<()> {
        self.modify(|meta| meta.audio_removed = None)
    }

    pub fn save(&self) -> Result<()> {
        let _held = self.hold_meta()?;
        write_atomic(&self.dir.join(META), &serde_json::to_string_pretty(&self.meta)?)
    }

    /// Changes `meeting.json` as it is on disk now, not as it was when this was loaded, so two
    /// changes made at once (a rename here, notes being written there) both land.
    pub fn modify(&mut self, change: impl FnOnce(&mut Meta)) -> Result<()> {
        #[cfg(any(test, feature = "test-notes-io"))]
        if FAIL_NEXT_MODIFY.with(|fail| fail.replace(false)) {
            bail!("a crash, as far as meeting.json is concerned");
        }
        let _held = self.hold_meta()?;
        let path = self.dir.join(META);
        let mut meta = match self.read_inside_string(META, "details")? {
            Some(json) => serde_json::from_str(&json).with_context(|| format!("parsing {}", path.display()))?,
            None => self.meta.clone(),
        };
        change(&mut meta);
        write_atomic(&path, &serde_json::to_string_pretty(&meta)?)?;
        self.meta = meta;
        Ok(())
    }

    /// Held for the moment `meeting.json` is read and written.
    fn hold_meta(&self) -> Result<Option<Held>> {
        self.lock_path("meta").map(|path| Held::wait(&path)).transpose()
    }

    /// Claims the meeting for recording or writing up, which only one Runola may do at once.
    /// Fails straight away if another has it.
    pub fn claim(&self) -> Result<Claim> {
        let library = self.dir.parent().unwrap_or(&self.dir);
        Self::claim_uid(library, &self.uid(), &self.meta.title)
    }

    pub(crate) fn claim_uid(library: &Path, uid: &str, title: &str) -> Result<Claim> {
        let key = Self::lock_name_for(library, uid, "work");
        let mut held_here = claims();
        if held_here.contains(&key) {
            return Err(Busy(format!("\"{title}\" is already being recorded or written up")).into());
        }
        let held = match locks_dir().map(|dir| dir.join(&key)) {
            Some(path) => {
                // Asking whether someone has it ([`Self::claimed_elsewhere`]) holds the lock
                // for an instant, so a claim tries a few times before giving up.
                let mut held = None;
                for _ in 0..5 {
                    held = Held::try_now(&path)?;
                    if held.is_some() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(40));
                }
                match held {
                    Some(held) => Some(held),
                    None => {
                        return Err(
                            Busy(format!("\"{title}\" is being recorded or written up by another Runola")).into()
                        );
                    }
                }
            }
            // No lock folder: this process still keeps to one at a time.
            None => None,
        };
        held_here.insert(key.clone());
        Ok(Claim { held, key })
    }

    /// Whether another process is recording or writing this meeting up right now. Claims this
    /// process holds don't count.
    pub fn claimed_elsewhere(&self) -> bool {
        let Some(path) = self.lock_path("work") else { return false };
        !claims().contains(&self.lock_name("work")) && Held::try_now(&path).is_ok_and(|held| held.is_none())
    }

    /// A lock's name: the library and the meeting's [`uid`](Self::uid), so it follows a meeting
    /// through renames.
    fn lock_name(&self, what: &str) -> String {
        let library = self.dir.parent().unwrap_or(&self.dir);
        Self::lock_name_for(library, &self.uid(), what)
    }

    fn lock_name_for(library: &Path, uid: &str, what: &str) -> String {
        let library = fs::canonicalize(library).unwrap_or_else(|_| library.to_path_buf());
        format!("{:016x}-{uid}.{what}", fnv1a(library.as_os_str().as_encoded_bytes()))
    }

    /// The file another process locks to claim the meeting, for tests that play that process.
    #[cfg(test)]
    pub(crate) fn claim_file(&self) -> Option<PathBuf> {
        self.lock_path("work")
    }

    /// Where a lock lives, in the private runtime folder. `None` when there is no such folder,
    /// which only costs the locking between Runolas, never the saving.
    fn lock_path(&self, what: &str) -> Option<PathBuf> {
        locks_dir().map(|dir| dir.join(self.lock_name(what)))
    }

    /// Renames the meeting and its folder. Open audio files keep recording. Not while another
    /// Runola is writing it up, which would lose track of the folder.
    pub fn set_title(&mut self, title: &str) -> Result<()> {
        let claim =
            self.claim().with_context(|| format!("\"{}\" can't be renamed until that's done", self.meta.title))?;
        self.retitle_claimed(title, &claim)
    }

    /// Renames a meeting the caller has claimed already: the one it is recording, say. Open
    /// audio files keep recording into the moved folder.
    pub fn retitle_claimed(&mut self, title: &str, _claim: &Claim) -> Result<()> {
        let _notes = self.hold("notes")?;
        let title = clean_title(title);
        let parent = self.dir.parent().context("meeting folder has no parent")?;
        let target = free_dir(parent, &folder_name(&self.meta.started_at, &title), Some(&self.dir))?;
        if target != self.dir {
            fs::rename(&self.dir, &target)
                .with_context(|| format!("renaming {} to {}", self.dir.display(), target.display()))?;
            self.dir = target;
        }
        self.modify(|meta| meta.title = title)
    }

    pub fn notes(&self) -> Result<String> {
        Ok(self.read_inside_string(NOTES, "notes")?.unwrap_or_default())
    }

    pub fn set_notes(&self, markdown: &str) -> Result<()> {
        self.write_notes(&self.uid(), NotesFile::Pad, || Some(NotesChange::Replace(markdown))).map(|_| ())
    }

    /// Checks the uid and chooses the current draft after taking the notes lock. A
    /// [`NotesPublished`] error means the text is already in place and needs a retry for
    /// durability or metadata. Other errors leave the text untouched.
    pub fn write_notes<'a>(
        &self,
        uid: &str,
        file: NotesFile,
        current: impl Fn() -> Option<NotesChange<'a>>,
    ) -> Result<NotesWritten> {
        let _notes = self.hold("notes")?.context("the meeting’s notes lock is unavailable")?;
        let Some(change) = current() else { return Ok(NotesWritten::Superseded) };
        let verify = || -> Result<Meta> {
            let details = open_inside(&self.dir, META, self.follow_links)?.ok_or(NotesMeetingGone)?;
            let meta: Meta = serde_json::from_reader(details)?;
            if uid_for(&meta.started_at) != uid {
                return Err(NotesMeetingGone.into());
            }
            Ok(meta)
        };
        verify()?;
        let name = match file {
            NotesFile::Pad => NOTES,
            NotesFile::Finished { .. } => ENHANCED,
        };
        let (disk, appended);
        let mut before = None;
        let (text, already_saved) = match change {
            NotesChange::Replace(text) => (text, false),
            NotesChange::Append { text, date } => {
                disk = self.read_inside_string(name, "notes")?.unwrap_or_default();
                before = Some(disk.as_str());
                if ends_with_lines(&disk, text) {
                    (disk.as_str(), true)
                } else {
                    appended = format!("{disk}\n\nRecovered notes from {date}\n\n{text}");
                    (appended.as_str(), false)
                }
            }
        };
        let path = self.dir.join(name);
        let check_current = || -> Result<()> {
            verify()?;
            if let Some(before) = &before {
                anyhow::ensure!(
                    self.read_inside_string(name, "notes")?.unwrap_or_default() == *before,
                    "the notes changed while adding the recovery; try again"
                );
            }
            if current().is_none() {
                return Err(NotesSuperseded.into());
            }
            Ok(())
        };
        let result = if already_saved {
            check_current()
        } else {
            crate::fsx::replace_checked(&path, text.as_bytes(), false, check_current)
        };
        if result.as_ref().is_err_and(|e| e.is::<NotesSuperseded>()) {
            return Ok(NotesWritten::Superseded);
        }
        result?;
        // A matching append can be the result of a rename whose follow-up failed.
        let finish = || -> Result<()> {
            crate::fsx::sync_replacement(&path)?;
            if let NotesFile::Finished { edited } = file
                && verify()?.notes_edited != edited
            {
                self.clone().modify(|meta| meta.notes_edited = edited)?;
            }
            Ok(())
        };
        finish().map_err(|cause| NotesPublished { text: text.to_string(), cause })?;
        Ok(if already_saved { NotesWritten::AlreadySaved } else { NotesWritten::Saved })
    }

    pub fn enhanced(&self) -> Result<Option<String>> {
        self.read_inside_string(ENHANCED, "finished notes")
    }

    /// Saves finished notes. They were written with the speaker names this was loaded with,
    /// which may no longer be the names on disk if someone renamed a voice meanwhile.
    pub fn set_enhanced(&mut self, markdown: &str, model: &str) -> Result<()> {
        let _held = self.hold("notes")?;
        self.set_enhanced_held(markdown, model)
    }

    /// That this folder still holds the meeting this was loaded as. A folder can be given to
    /// another meeting while a write-up runs, and notes written for one must not land in the
    /// other. Asked under the notes lock, just before publishing.
    fn still_here(&self) -> Result<()> {
        let details = open_inside(&self.dir, META, self.follow_links)?.ok_or(NotesMeetingGone)?;
        let meta: Meta = serde_json::from_reader(details)?;
        if uid_for(&meta.started_at) != self.uid() {
            return Err(NotesMeetingGone.into());
        }
        Ok(())
    }

    fn set_enhanced_held(&mut self, markdown: &str, model: &str) -> Result<()> {
        self.still_here()?;
        write_atomic(&self.dir.join(ENHANCED), markdown)?;
        let written_with = self.meta.speakers.clone();
        self.modify(|meta| {
            meta.notes_edited = false;
            meta.notes_unread = true;
            meta.enhanced_with = Some(model.to_owned());
            meta.enhanced_names = Some(written_with);
            meta.status = Status::Enhanced;
        })?;
        remove_if_there(&self.dir.join(NOTES_PARTS))
    }

    /// Saves notes a model wrote, unless the finished notes changed since `since` was read
    /// ([`Self::enhanced_revision`]): by hand in Runola, or in another editor. Their changes
    /// are kept and the new notes go beside them, in `enhanced.new.md`, with an [`Edited`]
    /// error saying so.
    pub fn set_enhanced_unless_changed(&mut self, markdown: &str, model: &str, since: Option<u64>) -> Result<()> {
        let _held = self.hold("notes")?;
        if self.enhanced_revision()? == since {
            return self.set_enhanced_held(markdown, model);
        }
        self.still_here()?;
        let aside = self.dir.join(ENHANCED_NEW);
        write_atomic(&aside, markdown)?;
        Err(Edited(format!(
            "The finished notes of \"{}\" were changed while new ones were being written, so your changes were kept. The new notes are beside them, in {ENHANCED_NEW}.",
            self.meta.title
        ))
        .into())
    }

    /// Which version of the finished notes is on disk: a hash of the file, `None` for none.
    pub fn enhanced_revision(&self) -> Result<Option<u64>> {
        Ok(self.read_inside_bytes(ENHANCED, "finished notes")?.map(|bytes| fnv1a(&bytes)))
    }

    /// Records that the window opened the meeting, so its notes are no longer new. On disk as it
    /// is now, like every change to `meeting.json`.
    pub fn mark_notes_read(&mut self) -> Result<()> {
        self.modify(|meta| meta.notes_unread = false)
    }

    /// Saves finished notes changed by hand. `edited` is false when putting back the notes
    /// as they were written.
    pub fn edit_enhanced(&mut self, markdown: &str, edited: bool) -> Result<()> {
        self.write_notes(&self.uid(), NotesFile::Finished { edited }, || Some(NotesChange::Replace(markdown)))?;
        self.meta.notes_edited = edited;
        Ok(())
    }

    /// One of the meeting's own locks, waited for. `None` without a lock folder.
    pub(crate) fn hold(&self, what: &str) -> Result<Option<Held>> {
        self.lock_path(what).map(|path| Held::wait(&path)).transpose()
    }

    /// Makes `meeting.json` agree with the files beside it, after a write-up that stopped
    /// between saving a result and recording it: a transcript or finished notes on disk that
    /// the status doesn't know about, or a status claiming files that have gone. Also clears
    /// away temporary files a crash left. Returns whether anything changed. The caller holds
    /// the [`Claim`], so nothing is being written meanwhile.
    pub fn reconcile(&mut self, _claim: &Claim) -> Result<bool> {
        crate::fsx::sweep_temp_files(&self.dir, std::time::Duration::from_secs(10 * 60));
        let transcribed_with = match self.has_transcript() {
            true => Some(self.transcript()?.map(|t| t.engine).unwrap_or_default()),
            false => None,
        };
        let has_notes = self.has_enhanced();
        let (status, known) = (self.meta.status, self.meta.transcribed_with.is_some());
        let wanted = match status {
            // What a cut-short recording holds is for `capture::recover` to say.
            Status::Recording => status,
            _ if has_notes => Status::Enhanced,
            _ if transcribed_with.is_some() => Status::Transcribed,
            _ => Status::Recorded,
        };
        let engine_missing = transcribed_with.is_some() && !known;
        if wanted == status && !engine_missing {
            return Ok(false);
        }
        log::warn!("\"{}\" was {status:?} on disk with files saying {wanted:?}; putting that right", self.meta.title);
        self.modify(|meta| {
            meta.status = wanted;
            if meta.transcribed_with.is_none() {
                meta.transcribed_with = transcribed_with.clone().filter(|engine| !engine.is_empty());
            }
            if transcribed_with.is_none() {
                meta.transcribed_with = None;
            }
        })?;
        Ok(true)
    }

    /// Whether speakers were named, or renamed, after the finished notes were written, so
    /// the notes still call them something else.
    pub fn notes_predate_names(&self) -> bool {
        self.meta.status == Status::Enhanced
            && self.meta.enhanced_names.as_ref().is_some_and(|names| *names != self.meta.speakers)
    }

    pub fn has_transcript(&self) -> bool {
        self.has_inside(TRANSCRIPT)
    }

    pub fn has_enhanced(&self) -> bool {
        self.has_inside(ENHANCED)
    }

    pub fn transcript(&self) -> Result<Option<Transcript>> {
        let Some(json) = self.read_inside_string(TRANSCRIPT, "transcript")? else { return Ok(None) };
        Ok(Some(
            serde_json::from_str(&json)
                .with_context(|| format!("parsing {}", self.dir.join(TRANSCRIPT).display()))
                .map_err(|e| self.file_error("transcript", e))?,
        ))
    }

    pub fn set_transcript(&mut self, transcript: &Transcript) -> Result<()> {
        write_atomic(&self.dir.join(TRANSCRIPT), &serde_json::to_string_pretty(transcript)?)?;
        self.modify(|meta| {
            meta.transcribed_with = Some(transcript.engine.clone());
            // Re-transcribing an enhanced meeting keeps its notes.
            if meta.status != Status::Enhanced {
                meta.status = Status::Transcribed;
            }
        })?;
        self.forget_partials()
    }

    fn partial_path(&self, track: Track) -> PathBuf {
        self.dir.join(format!("{}.{PARTIAL}.json", track.file().trim_end_matches(".ogg")))
    }

    /// Where one part of a long track is kept: `system.part2.partial.json`.
    fn part_path(&self, track: Track, part: usize) -> PathBuf {
        self.dir.join(format!("{}.part{part}.{PARTIAL}.json", track.file().trim_end_matches(".ogg")))
    }

    /// The tracks transcribed so far by a write-up that didn't finish, and their parts.
    fn forget_partials(&self) -> Result<()> {
        for track in [Track::Mic, Track::System] {
            remove_if_there(&self.partial_path(track))?;
            self.forget_parts(track)?;
        }
        Ok(())
    }

    /// What a long track's parts left: the parts kept, and audio cut for them by a run that
    /// stopped before removing it.
    fn forget_parts(&self, track: Track) -> Result<()> {
        let stem = track.file().trim_end_matches(".ogg");
        let (kept, cut) = (format!("{stem}.part"), format!(".{stem}.part"));
        let Ok(entries) = fs::read_dir(&self.dir) else { return Ok(()) };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            // `mic.part2.partial.json` and `.mic.part2.ogg`, never `mic.partial.json`.
            let numbered = |prefix: &str| {
                name.strip_prefix(prefix).is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
            };
            let ours = (numbered(&kept) && name.ends_with(&format!(".{PARTIAL}.json")))
                || (numbered(&cut) && name.ends_with(".ogg"));
            if ours {
                remove_if_there(&entry.path())?;
            }
        }
        Ok(())
    }

    /// The name shown for a speaker id: a rename if there is one, else a default.
    pub fn speaker_name(&self, id: &str) -> String {
        if let Some(name) = self.meta.speakers.get(id) {
            return name.clone();
        }
        match id.strip_prefix('s') {
            Some(n) => format!("Speaker {n}"),
            None => "Me".to_owned(),
        }
    }

    pub fn rename_speaker(&mut self, id: &str, name: &str) -> Result<()> {
        let name = name.trim();
        self.modify(|meta| {
            if name.is_empty() {
                meta.speakers.remove(id);
            } else {
                meta.speakers.insert(id.to_owned(), name.to_owned());
            }
        })
    }

    pub fn set_keep_from_assistants(&mut self, keep: bool) -> Result<()> {
        self.modify(|meta| meta.keep_from_assistants = keep)
    }

    /// Keeps the recording whatever the recording retention setting says, or lets it follow the
    /// setting again. The caller holds the [`Claim`], so a sweep can't be part-way through
    /// deleting the audio when this changes.
    pub fn set_keep_audio(&mut self, keep: bool, _claim: &Claim) -> Result<()> {
        self.modify(|meta| meta.keep_audio = keep)
    }

    /// The notes template for this meeting; `None` follows Settings.
    pub fn set_template(&mut self, template: Option<&str>) -> Result<()> {
        self.modify(|meta| meta.template = template.map(str::to_owned))
    }

    /// Gives a rewrite its own files, leaving the current write-up readable.
    pub(crate) fn stage_rewrite(&self, _claim: &Claim) -> Result<(Staged, Meeting)> {
        if let Some(removed) = self.meta.audio_removed {
            bail!(
                "the recording of \"{}\" was removed after {} days, so it can't be written up again from the start; its notes can still be written again",
                self.meta.title,
                removed.after_days
            );
        }
        let dir = self.dir.join(REWRITE);
        match fs::remove_dir_all(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        fs::create_dir(&dir)?;
        let stage = Staged { dir: Some(dir.clone()) };
        let mut meta = Meta::new(self.meta.title.clone(), self.meta.started_at.clone());
        meta.template = self.meta.template.clone();
        meta.status = Status::Recorded;
        let staged = Meeting { dir, meta, follow_links: self.follow_links };
        staged.save()?;
        staged.set_notes(&self.notes()?)?;
        Ok((stage, staged))
    }

    /// Replaces the old files only after the new transcript and notes are both ready.
    pub(crate) fn publish_rewrite(&mut self, staged: &Meeting, before: Option<u64>, _claim: &Claim) -> Result<()> {
        let _notes = self.hold("notes")?;
        self.still_here()?;
        if self.enhanced_revision()? != before {
            return Err(Edited("The notes were edited while the meeting was being written up again.".into()).into());
        }
        self.save_rollback()?;
        let outcome = (|| {
            for name in [TRANSCRIPT, ENHANCED] {
                let Some(text) = staged.read_inside_string(name, "write-up")? else {
                    bail!("the write-up's {name} is missing");
                };
                write_atomic(&self.dir.join(name), &text)?;
            }
            for name in [ENHANCED_NEW, NOTES_PARTS] {
                remove_if_there(&self.dir.join(name))?;
            }
            self.modify(|meta| copy_write_up(meta, &staged.meta))?;
            remove_if_there(&self.dir.join(ROLLBACK))?;
            crate::fsx::sync_dir(&self.dir)
        })();
        if outcome.is_err() {
            self.rollback_rewrite()?;
        } else if let Err(e) = self.forget_partials() {
            log::warn!("couldn't remove old transcript fragments: {e:#}");
        }
        outcome
    }

    fn save_rollback(&self) -> Result<()> {
        let mut files = Vec::with_capacity(WRITE_UP_FILES.len());
        for name in WRITE_UP_FILES {
            files.push(self.read_inside_bytes(name, "write-up files")?);
        }
        let Some(meta_bytes) = self.read_inside_bytes(META, "details")? else {
            bail!("the meeting's details can't be read");
        };
        let meta = serde_json::from_slice(&meta_bytes)?;
        let backup = WriteUpBackup { meta, files };
        crate::fsx::write_atomic(&self.dir.join(ROLLBACK), &serde_json::to_vec(&backup)?, true)
    }

    fn rollback_rewrite(&mut self) -> Result<()> {
        let Some(bytes) = self.read_inside_bytes(ROLLBACK, "rollback record")? else {
            return Ok(());
        };
        let backup: WriteUpBackup = serde_json::from_slice(&bytes)?;
        for (name, bytes) in WRITE_UP_FILES.into_iter().zip(backup.files) {
            match bytes {
                Some(bytes) => crate::fsx::write_atomic(&self.dir.join(name), &bytes, false)?,
                None => remove_if_there(&self.dir.join(name))?,
            }
        }
        self.modify(|meta| copy_write_up(meta, &backup.meta))?;
        remove_if_there(&self.dir.join(ROLLBACK))?;
        crate::fsx::sync_dir(&self.dir)
    }
}

#[derive(Serialize, Deserialize)]
struct WriteUpBackup {
    meta: Meta,
    files: Vec<Option<Vec<u8>>>,
}

fn copy_write_up(to: &mut Meta, from: &Meta) {
    to.status = from.status;
    to.speakers.clone_from(&from.speakers);
    to.transcribed_with.clone_from(&from.transcribed_with);
    to.enhanced_with.clone_from(&from.enhanced_with);
    to.enhanced_names.clone_from(&from.enhanced_names);
    to.failed.clone_from(&from.failed);
    to.notes_edited = from.notes_edited;
    to.notes_unread = from.notes_unread;
    to.write_up_stopped = from.write_up_stopped;
}

/// One track's transcript as its engine gave it, before the tracks are merged.
#[derive(Serialize, Deserialize)]
struct Partial {
    /// The engine's [`crate::stt::Engine::identity`].
    engine: String,
    diarize: bool,
    /// The audio it was made from ([`crate::stt::fingerprint`]). Ones kept by versions before
    /// it was noted have none, and are never reused: nothing says what they were made from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    audio: Option<String>,
    utterances: Vec<Utterance>,
}

/// One part of a long track, as its engine gave it, and everything that decided it.
#[derive(Serialize, Deserialize)]
struct PartDone {
    key: String,
    utterances: Vec<Utterance>,
}

impl Partials for Meeting {
    fn load(&self, track: Track, engine: &str, diarize: bool, audio: &str) -> Option<Vec<Utterance>> {
        let name = format!("{}.{PARTIAL}.json", track.file().trim_end_matches(".ogg"));
        let json = self.read_inside_string(&name, "partial transcript").ok().flatten()?;
        match serde_json::from_str::<Partial>(&json) {
            // Made by another engine, or for a call where the track was a room, or from other
            // audio: not this one.
            Ok(partial) => (partial.engine == engine
                && partial.diarize == diarize
                && !audio.is_empty()
                && partial.audio.as_deref() == Some(audio))
            .then_some(partial.utterances),
            Err(e) => {
                log::warn!("ignoring the partial transcript: {e}");
                None
            }
        }
    }

    fn save(&self, track: Track, engine: &str, diarize: bool, audio: &str, utterances: &[Utterance]) -> Result<()> {
        let partial = Partial {
            engine: engine.to_owned(),
            diarize,
            audio: Some(audio.to_owned()),
            utterances: utterances.to_vec(),
        };
        write_atomic(&self.partial_path(track), &serde_json::to_string(&partial)?)?;
        // The whole track is kept now; its parts aren't needed.
        self.forget_parts(track)
    }

    fn load_part(&self, track: Track, part: usize, key: &str) -> Option<Vec<Utterance>> {
        let name = format!("{}.part{part}.{PARTIAL}.json", track.file().trim_end_matches(".ogg"));
        let json = self.read_inside_string(&name, "partial transcript").ok().flatten()?;
        serde_json::from_str::<PartDone>(&json).ok().filter(|done| done.key == key).map(|done| done.utterances)
    }

    fn save_part(&self, track: Track, part: usize, key: &str, utterances: &[Utterance]) -> Result<()> {
        let done = PartDone { key: key.to_owned(), utterances: utterances.to_vec() };
        write_atomic(&self.part_path(track, part), &serde_json::to_string(&done)?)
    }
}

fn remove_if_there(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("removing {}", path.display())),
    }
}

/// See [`Meeting::uid`].
pub fn uid_for(started_at: &ZonedDateTime) -> String {
    const DIGITS: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
    let mut n = started_at.timestamp().as_nanosecond().clamp(0, u64::MAX as i128) as u64;
    let mut digits = [b'0'; 13];
    for digit in digits.iter_mut().rev() {
        *digit = DIGITS[(n % 32) as usize];
        n /= 32;
    }
    format!("m{}", std::str::from_utf8(&digits).expect("base 32 digits are ASCII"))
}

use crate::fsx::fnv1a;

use crate::fsx::Lock as Held;

/// Someone else is recording or writing the meeting up.
#[derive(Debug)]
pub struct Busy(pub String);

impl std::fmt::Display for Busy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Busy {}

/// Finished notes were changed by hand while a model was writing new ones.
#[derive(Debug)]
pub struct Edited(pub String);

impl std::fmt::Display for Edited {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Edited {}

/// A meeting claimed for recording or writing up. Dropping it lets go.
pub struct Claim {
    held: Option<Held>,
    key: String,
}

impl Claim {
    pub(crate) fn is_for(&self, meeting: &Meeting) -> bool {
        self.key == meeting.lock_name("work")
    }

    /// Whether this claim is held against other Runola processes, not only inside this one.
    /// Without a usable runtime lock folder it is only process-local.
    pub fn is_cross_process(&self) -> bool {
        self.held.is_some()
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        // The lock goes first and the record of it second, under the same guard, so nobody
        // in this process sees the lock taken but not by us.
        let mut held_here = claims();
        self.held.take();
        held_here.remove(&self.key);
    }
}

/// The claims this process holds, by lock name. A second lock on a file this process already
/// locked would look like someone else's.
fn claims() -> std::sync::MutexGuard<'static, std::collections::BTreeSet<String>> {
    static CLAIMS: std::sync::Mutex<std::collections::BTreeSet<String>> =
        std::sync::Mutex::new(std::collections::BTreeSet::new());
    CLAIMS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The folder locks live in, found once. Without one Runola still saves, unlocked, and says so.
pub(crate) fn locks_dir() -> Option<&'static Path> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        match crate::paths::runtime_dir().and_then(|dir| crate::paths::private_dir(&dir.join("locks"))) {
            Ok(dir) => Some(dir),
            Err(e) => {
                log::warn!("meetings won't be locked against other Runolas: {e:#}");
                None
            }
        }
    })
    .as_deref()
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

fn folder_name(started_at: &ZonedDateTime, title: &str) -> String {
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

/// Replaces a file whole, durably: see [`crate::fsx::write_atomic`]. Meeting files keep the
/// usual permissions, so they open in any editor like files you saved yourself.
fn write_atomic(path: &Path, contents: &str) -> Result<()> {
    crate::fsx::write_atomic(path, contents.as_bytes(), false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stt::{Segment, YOU};

    fn at(text: &str) -> ZonedDateTime {
        text.parse().unwrap()
    }

    fn library() -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(dir.path().join("Runola")).unwrap();
        (dir, library)
    }

    #[test]
    fn notes_written_for_one_meeting_never_land_in_another_that_took_its_folder() {
        let (tmp, library) = library();
        let mut private = library.create("Private", at("2026-11-10T09:00:00[UTC]")).unwrap();
        let since = private.enhanced_revision().unwrap();
        // While the notes are being written, the folder is given to a different meeting.
        let other = library.create("Visible", at("2026-11-11T10:00:00[UTC]")).unwrap();
        let aside = tmp.path().join("aside");
        fs::rename(private.dir(), &aside).unwrap();
        fs::rename(other.dir(), private.dir()).unwrap();

        let refused = private.set_enhanced_unless_changed("private summary", "model", since).unwrap_err();
        assert!(refused.is::<NotesMeetingGone>(), "{refused:#}");
        assert!(private.set_enhanced("private summary", "model").unwrap_err().is::<NotesMeetingGone>());
        let now_there = Meeting::load(private.dir()).unwrap();
        assert_eq!(now_there.meta.title, "Visible");
        assert_eq!(now_there.enhanced().unwrap(), None, "the other meeting got the notes");
        assert!(!private.dir().join(ENHANCED_NEW).exists());
    }

    #[test]
    fn recovered_notes_count_as_saved_only_when_they_end_the_file_as_whole_lines() {
        assert!(!ends_with_lines("book", "ok"), "a word's tail is not the note");
        assert!(!ends_with_lines("- ship friday\n- booked", "ked"));
        assert!(ends_with_lines("- ship friday\n- ok", "- ok"));
        assert!(ends_with_lines("- ship friday\n\nok\n", "ok\n"));
        assert!(ends_with_lines("ok", " ok "));
        assert!(ends_with_lines("anything", "  "), "nothing to add");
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
        assert_eq!(reloaded.speaker_name(YOU), "Me");
    }

    #[test]
    fn reopening_after_an_interrupted_swap_restores_the_previous_write_up() {
        let (_tmp, library) = library();
        let mut meeting = library.create("Call", at("2026-11-10T09:00:00[UTC]")).unwrap();
        meeting.set_notes("- mine").unwrap();
        fs::write(meeting.mic_track(), b"audio").unwrap();
        let said = Segment { speaker: "s1".into(), start_ms: 0, end_ms: 900, text: "Hello".into() };
        meeting.set_transcript(&Transcript { engine: "test".into(), segments: vec![said] }).unwrap();
        meeting.rename_speaker("s1", "Priya").unwrap();
        meeting.set_enhanced("## Notes", "model").unwrap();

        fs::write(meeting.dir().join(ENHANCED_NEW), b"an alternative").unwrap();
        meeting.save_rollback().unwrap();
        fs::write(meeting.dir().join(ENHANCED), b"half a replacement").unwrap();
        fs::remove_file(meeting.dir().join(TRANSCRIPT)).unwrap();
        fs::remove_file(meeting.dir().join(ENHANCED_NEW)).unwrap();
        meeting.modify(|meta| meta.speakers.clear()).unwrap();
        let reloaded = library.find("Call").unwrap();
        assert_eq!(reloaded.meta.status, Status::Enhanced);
        assert_eq!(reloaded.transcript().unwrap().unwrap().segments[0].text, "Hello");
        assert_eq!(reloaded.enhanced().unwrap().as_deref(), Some("## Notes"));
        assert_eq!(reloaded.speaker_name("s1"), "Priya");
        assert_eq!(fs::read(reloaded.dir().join(ENHANCED_NEW)).unwrap(), b"an alternative");
        assert_eq!(reloaded.notes().unwrap(), "- mine");
        assert!(reloaded.mic_track().is_file(), "the recording is untouched");
        assert!(!reloaded.dir().join(ROLLBACK).exists());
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
        meeting.modify(|meta| meta.enhanced_names = None).unwrap();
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

    #[test]
    fn lookups_never_leave_the_library() {
        let (tmp, library) = library();
        library.create("Inside", at("2026-11-10T09:00:00[UTC]")).unwrap();
        // A meeting-shaped folder next to the library, and one far away.
        let outside = tmp.path().join("Outside");
        fs::create_dir(&outside).unwrap();
        let meta = fs::read_to_string(library.find("Inside").unwrap().dir().join(META)).unwrap();
        fs::write(outside.join(META), &meta).unwrap();
        for query in ["../Outside", "..", ".", "/", outside.to_str().unwrap(), "Inside/../../Outside"] {
            if let Ok(found) = library.find(query) {
                assert_eq!(found.dir().parent().unwrap(), library.root(), "{query} escaped");
            }
        }
        // A link someone put in the library is theirs, and counts; it is reached by its own name.
        std::os::unix::fs::symlink(&outside, library.root().join("Linked")).unwrap();
        assert_eq!(library.find("Linked").unwrap().dir(), library.root().join("Linked"));
        assert_eq!(library.meetings().unwrap().len(), 2);
        // It is a copy, so it shares the original's id, and the id alone no longer says which.
        let uid = library.find("Inside").unwrap().uid();
        assert!(format!("{:#}", library.find(&uid).unwrap_err()).contains("matches 2 meetings"));
    }

    #[test]
    fn last_is_the_newest_and_uids_survive_renaming() {
        let (_tmp, library) = library();
        library.create("Old", at("2026-11-01T09:00:00.123456789[UTC]")).unwrap();
        let mut new = library.create("New", at("2026-11-09T09:00:00[UTC]")).unwrap();
        assert_eq!(library.find("last").unwrap().meta.title, "New");
        assert_eq!(library.find(" Latest ").unwrap().meta.title, "New");

        let uid = new.uid();
        assert!(uid.starts_with('m') && uid.len() == 14, "{uid}");
        new.set_title("Renamed").unwrap();
        assert_eq!(new.uid(), uid);
        assert_eq!(library.find(&uid).unwrap().meta.title, "Renamed");
        assert_ne!(library.find("Old").unwrap().uid(), uid);
    }

    #[test]
    fn an_ambiguous_lookup_names_the_candidates() {
        let (_tmp, library) = library();
        let first = library.create("Standup", at("2026-11-09T09:00:00[UTC]")).unwrap();
        library.create("Standup", at("2026-11-10T09:00:00[UTC]")).unwrap();
        let error = format!("{:#}", library.find("standup").unwrap_err());
        assert!(error.contains("matches 2 meetings") && error.contains(&first.uid()), "{error}");
        assert!(!error.contains(library.root().to_str().unwrap()), "no paths in what people read: {error}");
        assert!(library.find("").is_err());
    }

    #[test]
    fn a_rename_made_while_notes_are_written_is_kept() {
        let (_tmp, library) = library();
        let mut writer = library.create("Call", at("2026-11-10T09:00:00[UTC]")).unwrap();
        let said = Segment { speaker: "s1".into(), start_ms: 0, end_ms: 900, text: "Hello".into() };
        writer.set_transcript(&Transcript { engine: "test".into(), segments: vec![said] }).unwrap();
        // Someone else names the voice while the notes are being written from the old copy.
        library.find("Call").unwrap().rename_speaker("s1", "Priya").unwrap();
        writer.set_enhanced("## Notes", "model").unwrap();

        let reloaded = library.find("Call").unwrap();
        assert_eq!(reloaded.speaker_name("s1"), "Priya", "the rename survives");
        assert!(reloaded.notes_predate_names(), "and the notes are known to predate it");
    }

    #[test]
    fn one_claim_at_a_time() {
        let (_tmp, library) = library();
        let meeting = library.create("Call", at("2026-11-10T09:00:00.5[UTC]")).unwrap();
        let claim = meeting.claim().unwrap();
        assert!(meeting.claim().is_err(), "claimed already");
        assert!(!meeting.claimed_elsewhere(), "this process's own claim");
        drop(claim);
        assert!(meeting.claim().is_ok());
    }

    #[test]
    fn a_meeting_being_written_up_is_not_renamed_under_it() {
        let (_tmp, library) = library();
        let mut meeting = library.create("Call", at("2026-11-10T09:00:00.25[UTC]")).unwrap();
        let claim = meeting.claim().unwrap();
        // Another thread of this same process tries to retitle it meanwhile.
        let mut other = library.find("Call").unwrap();
        assert!(other.set_title("Renamed").is_err());
        assert!(meeting.dir().exists(), "the folder stayed where the write-up expects it");
        // Whoever holds the claim may rename it, as the window does while recording.
        meeting.retitle_claimed("Renamed", &claim).unwrap();
        assert_eq!(library.find("Renamed").unwrap().uid(), meeting.uid());
    }

    #[test]
    fn keeping_from_assistants_is_saved_only_when_set() {
        let (_tmp, library) = library();
        let mut meeting = library.create("Call", at("2026-11-10T09:00:00[UTC]")).unwrap();
        assert!(!fs::read_to_string(meeting.dir().join(META)).unwrap().contains("keep_from_assistants"));
        meeting.set_keep_from_assistants(true).unwrap();
        assert!(library.find("Call").unwrap().meta.keep_from_assistants);
    }

    #[test]
    fn keeping_a_recording_is_saved_only_when_set() {
        let (_tmp, library) = library();
        let mut meeting = library.create("Call", at("2026-11-10T09:00:00[UTC]")).unwrap();
        assert!(!meeting.meta.keep_audio);
        assert!(!fs::read_to_string(meeting.dir().join(META)).unwrap().contains("keep_audio"));
        let claim = meeting.claim().unwrap();
        meeting.set_keep_audio(true, &claim).unwrap();
        drop(claim);
        assert!(library.find("Call").unwrap().meta.keep_audio);
        let claim = meeting.claim().unwrap();
        meeting.set_keep_audio(false, &claim).unwrap();
        drop(claim);
        assert!(!fs::read_to_string(meeting.dir().join(META)).unwrap().contains("keep_audio"));
    }

    #[test]
    fn a_track_kept_part_way_is_found_again_and_goes_with_the_transcript() {
        let (_tmp, library) = library();
        let mut meeting = library.create("Call", at("2026-11-10T09:00:00[UTC]")).unwrap();
        let heard = [Utterance { speaker: "2".into(), start_ms: 5, end_ms: 9, text: "Hi.".into() }];
        assert!(meeting.load(Track::System, "soniox:v", true, "a").is_none());
        Partials::save(&meeting, Track::System, "soniox:v", true, "a", &heard).unwrap();
        assert!(meeting.dir().join("system.partial.json").is_file(), "kept in the meeting's folder");

        let reloaded = library.find("Call").unwrap();
        assert_eq!(reloaded.load(Track::System, "soniox:v", true, "a").unwrap(), heard);
        assert!(reloaded.load(Track::System, "local:p", true, "a").is_none(), "another engine's");
        assert!(reloaded.load(Track::System, "soniox:v", false, "a").is_none(), "made for another use");
        assert!(reloaded.load(Track::Mic, "soniox:v", true, "a").is_none(), "another track's");
        assert!(reloaded.load(Track::System, "soniox:v", true, "b").is_none(), "made from other audio");

        meeting.set_transcript(&Transcript { engine: "soniox:v".into(), segments: Vec::new() }).unwrap();
        assert!(!meeting.dir().join("system.partial.json").exists(), "the whole transcript replaces it");
        Partials::save(&meeting, Track::Mic, "soniox:v", false, "a", &heard).unwrap();
        meeting.save_part(Track::Mic, 2, "k", &heard).unwrap();
        assert_eq!(meeting.load_part(Track::Mic, 2, "k").unwrap(), heard);
        assert!(meeting.load_part(Track::Mic, 2, "other").is_none(), "cut or made another way");
        let claim = meeting.claim().unwrap();
        let (_stage, staged) = meeting.stage_rewrite(&claim).unwrap();
        assert!(staged.load(Track::Mic, "soniox:v", false, "a").is_none(), "starting over starts from nothing");
        assert!(staged.load_part(Track::Mic, 2, "k").is_none());
    }

    #[test]
    fn notes_edited_by_hand_are_marked_until_written_again() {
        let (_tmp, library) = library();
        let mut meeting = library.create("Call", at("2026-11-10T09:00:00[UTC]")).unwrap();
        meeting.set_enhanced("## Plan\n- ship", "model").unwrap();
        assert!(!library.find("Call").unwrap().meta.notes_edited);
        meeting.edit_enhanced("## Plan\n- ship **friday**", true).unwrap();
        let read = library.find("Call").unwrap();
        assert!(read.meta.notes_edited);
        assert_eq!(read.enhanced().unwrap().unwrap(), "## Plan\n- ship **friday**");
        meeting.set_enhanced("## Plan\n- new", "model").unwrap();
        assert!(!library.find("Call").unwrap().meta.notes_edited, "written again, they are the model's");
        meeting.edit_enhanced("x", true).unwrap();
    }

    #[test]
    fn notes_saved_from_many_threads_at_once_all_land_whole() {
        // The audit's reproduction: before, 564 of these 800 saves failed.
        let (_tmp, library) = library();
        let m = library.create("Planning", at("2026-11-10T09:00:00[UTC]")).unwrap();
        let payloads: Vec<String> = (0..8).map(|i| format!("writer {i}\n").repeat(10_000)).collect();
        let failures = std::sync::atomic::AtomicUsize::new(0);
        let gate = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for payload in &payloads {
                let (m, gate, failures) = (&m, &gate, &failures);
                scope.spawn(move || {
                    gate.wait();
                    for _ in 0..100 {
                        if m.set_notes(payload).is_err() {
                            failures.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                });
            }
        });
        assert_eq!(failures.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert!(payloads.contains(&m.notes().unwrap()), "one writer's notes, whole");
        let names: Vec<String> =
            fs::read_dir(m.dir()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert!(names.iter().all(|n| !n.ends_with(crate::fsx::TEMP_SUFFIX)), "{names:?}");
    }

    #[test]
    fn notes_written_by_a_model_never_replace_ones_edited_meanwhile() {
        let (_tmp, library) = library();
        let mut writer = library.create("Call", at("2026-11-10T09:00:00[UTC]")).unwrap();
        writer.set_enhanced("## Plan\n- ship", "model").unwrap();
        // A rewrite starts, noting what the notes were...
        let before = writer.enhanced_revision().unwrap();
        // ...and meanwhile they are edited by hand.
        library.find("Call").unwrap().edit_enhanced("## Plan\n- ship **friday**, mine", true).unwrap();

        let error = writer.set_enhanced_unless_changed("## Plan\n- generated", "model", before).unwrap_err();
        assert!(error.is::<Edited>(), "{error:#}");
        let read = library.find("Call").unwrap();
        assert_eq!(read.enhanced().unwrap().unwrap(), "## Plan\n- ship **friday**, mine", "the edit stands");
        assert!(read.meta.notes_edited);
        assert_eq!(fs::read_to_string(read.dir().join(ENHANCED_NEW)).unwrap(), "## Plan\n- generated");

        // Unchanged since, they are replaced as before.
        let now = writer.enhanced_revision().unwrap();
        writer.set_enhanced_unless_changed("## Plan\n- rewritten", "model", now).unwrap();
        let read = library.find("Call").unwrap();
        assert_eq!(read.enhanced().unwrap().unwrap(), "## Plan\n- rewritten");
        assert!(!read.meta.notes_edited);
        // And notes that appear while the first ones are written are someone's too.
        let mut fresh = library.create("Fresh", at("2026-11-10T10:00:00[UTC]")).unwrap();
        fs::write(fresh.dir().join(ENHANCED), "typed in another editor").unwrap();
        assert!(fresh.set_enhanced_unless_changed("## Generated", "model", None).is_err());
        assert_eq!(fresh.enhanced().unwrap().unwrap(), "typed in another editor");
    }

    #[test]
    fn a_crash_between_saving_a_result_and_recording_it_is_put_right() {
        let (_tmp, library) = library();
        let mut m = library.create("Call", at("2026-11-10T09:00:00[UTC]")).unwrap();
        m.modify(|meta| meta.status = Status::Recorded).unwrap();
        let said = Segment { speaker: "s1".into(), start_ms: 0, end_ms: 900, text: "Hello".into() };
        let transcript = Transcript { engine: "soniox:v".into(), segments: vec![said] };

        FAIL_NEXT_MODIFY.with(|fail| fail.set(true));
        assert!(m.set_transcript(&transcript).is_err(), "the crash");
        let mut read = library.find("Call").unwrap();
        assert_eq!((read.meta.status, read.has_transcript()), (Status::Recorded, true), "out of step");
        let claim = read.claim().unwrap();
        assert!(read.reconcile(&claim).unwrap());
        assert_eq!(read.meta.status, Status::Transcribed);
        assert_eq!(read.meta.transcribed_with.as_deref(), Some("soniox:v"));
        assert!(!read.reconcile(&claim).unwrap(), "once is enough");

        FAIL_NEXT_MODIFY.with(|fail| fail.set(true));
        assert!(read.set_enhanced("## Notes", "model").is_err(), "the crash");
        read.reconcile(&claim).unwrap();
        assert_eq!(library.find("Call").unwrap().meta.status, Status::Enhanced);

        // Files gone from under it: the status follows them.
        fs::remove_file(read.dir().join(ENHANCED)).unwrap();
        read.reconcile(&claim).unwrap();
        assert_eq!(read.meta.status, Status::Transcribed);
        fs::remove_file(read.dir().join(TRANSCRIPT)).unwrap();
        read.reconcile(&claim).unwrap();
        assert_eq!((read.meta.status, read.meta.transcribed_with.as_deref()), (Status::Recorded, None));
    }

    fn unread(library: &Library) -> bool {
        library.find("Call").unwrap().meta.notes_unread
    }

    #[test]
    fn notes_a_write_up_finished_are_unread_until_the_window_opens_the_meeting() {
        let (_tmp, library) = library();
        let mut meeting = library.create("Call", at("2026-11-10T09:00:00[UTC]")).unwrap();
        assert!(!unread(&library), "nothing written yet");
        meeting.set_enhanced("## Notes", "model").unwrap();
        assert!(unread(&library));
        assert!(fs::read_to_string(meeting.dir().join(META)).unwrap().contains("notes_unread"));
        // Opening it is what clears it, and read meetings carry no mark at all.
        library.find("Call").unwrap().mark_notes_read().unwrap();
        assert!(!unread(&library));
        assert!(!fs::read_to_string(meeting.dir().join(META)).unwrap().contains("notes_unread"));
    }

    #[test]
    fn a_meeting_json_from_before_the_field_is_the_same_bytes_after_a_change_elsewhere() {
        let (_tmp, library) = library();
        let meeting = library.create("Call", at("2026-11-10T09:00:00[UTC]")).unwrap();
        let path = meeting.dir().join(META);
        let before = fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&before).contains("notes_unread"));
        let mut again = library.find("Call").unwrap();
        again.modify(|_| {}).unwrap();
        again.save().unwrap();
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    #[test]
    fn nothing_but_a_write_up_marks_notes_unread_and_nothing_else_drops_the_mark() {
        let (_tmp, library) = library();
        let mut meeting = library.create("Call", at("2026-11-10T09:00:00[UTC]")).unwrap();
        let said = Segment { speaker: "s1".into(), start_ms: 0, end_ms: 900, text: "Hello".into() };
        meeting.set_transcript(&Transcript { engine: "test".into(), segments: vec![said] }).unwrap();
        // By hand, a rename of a voice and a recovered draft don't mark them.
        meeting.set_notes("- mine").unwrap();
        meeting.edit_enhanced("my own words", true).unwrap();
        meeting.rename_speaker("s1", "Priya").unwrap();
        assert!(!unread(&library));

        meeting.set_enhanced("## Notes", "model").unwrap();
        assert!(unread(&library));
        // Each other change to meeting.json carries it through.
        let mut again = library.find("Call").unwrap();
        again.set_title("Call two").unwrap();
        again.rename_speaker("s1", "Priya R").unwrap();
        again.set_keep_from_assistants(true).unwrap();
        again.set_template(Some("standup")).unwrap();
        again.edit_enhanced("edited after", true).unwrap();
        again.set_notes("- still mine").unwrap();
        let claim = again.claim().unwrap();
        again.set_keep_audio(true, &claim).unwrap();
        again.set_keep_audio(false, &claim).unwrap();
        again
            .modify(|meta| meta.audio_removed = Some(AudioRemoved { at: jiff::Timestamp::UNIX_EPOCH, after_days: 30 }))
            .unwrap();
        again.reconcile(&claim).unwrap();
        drop(claim);
        assert!(library.find("Call two").unwrap().meta.notes_unread);
    }

    #[test]
    fn writing_up_again_marks_them_unread_and_a_rollback_gives_back_what_was_there() {
        let (_tmp, library) = library();
        let mut meeting = library.create("Call", at("2026-11-10T09:00:00[UTC]")).unwrap();
        meeting.set_notes("- mine").unwrap();
        let said = Segment { speaker: "s1".into(), start_ms: 0, end_ms: 900, text: "Hello".into() };
        let transcript = Transcript { engine: "test".into(), segments: vec![said] };
        meeting.set_transcript(&transcript).unwrap();
        meeting.set_enhanced("## Notes", "model").unwrap();
        meeting.mark_notes_read().unwrap();

        let claim = meeting.claim().unwrap();
        let before = meeting.enhanced_revision().unwrap();
        let (_stage, mut staged) = meeting.stage_rewrite(&claim).unwrap();
        staged.set_transcript(&transcript).unwrap();
        staged.set_enhanced("## Newer notes", "model").unwrap();
        meeting.publish_rewrite(&staged, before, &claim).unwrap();
        assert!(unread(&library), "a second write-up is news too");

        // An interrupted swap goes back to the meeting as it was, read.
        meeting.mark_notes_read().unwrap();
        meeting.save_rollback().unwrap();
        meeting.set_enhanced("## Half", "model").unwrap();
        assert!(unread(&library));
        meeting.rollback_rewrite().unwrap();
        assert!(!unread(&library));
    }
}
