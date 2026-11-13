//! Meetings on disk: one folder each, every file readable without Runola.
//!
//! ```text
//! ~/Documents/Runola/
//!   2026-11-10 21.56 Weekly sync/
//!     meeting.json     title, times, speaker names, what produced what
//!     notes.md         what you typed during the meeting
//!     enhanced.md      the notes Runola wrote from yours plus the transcript
//!     transcript.json  who said what, when
//!     mic.partial.json one track's transcript, while a write-up that failed part-way waits
//!     mic.ogg          your microphone
//!     system.ogg       everything the computer played
//! ```

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use jiff::Zoned;
use serde::{Deserialize, Serialize};

use crate::stt::{Partials, Track, Transcript, Utterance};

const META: &str = "meeting.json";
const NOTES: &str = "notes.md";
const ENHANCED: &str = "enhanced.md";
const TRANSCRIPT: &str = "transcript.json";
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
    /// The finished notes were changed by hand since they were written.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub notes_edited: bool,
    /// Left out of everything assistants can see, search included.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_from_assistants: bool,
    /// What went wrong while recording without ending it, such as a track that couldn't be
    /// read back after a crash.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
    /// Why the last write-up failed, until one gets through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<Failure>,
    /// The kind of meeting the notes are written for, when it isn't the one Settings chooses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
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
                notes_edited: false,
                keep_from_assistants: false,
                problems: Vec::new(),
                failed: None,
                template: None,
            },
        };
        meeting.save()?;
        Ok(meeting)
    }

    /// Every meeting, newest first. Folders that aren't meetings are skipped, and so is a
    /// meeting whose `meeting.json` can't be read: one damaged folder must not hide the rest.
    /// A link in the library to a folder elsewhere counts: someone put it there on purpose.
    pub fn meetings(&self) -> Result<Vec<Meeting>> {
        let mut dirs = Vec::new();
        for entry in fs::read_dir(&self.root).with_context(|| format!("reading {}", self.root.display()))? {
            dirs.push(entry?.path());
        }
        // Every command and every assistant call starts here, so the files are read on all
        // cores at once.
        let load = |part: &[PathBuf]| -> Vec<Meeting> {
            part.iter()
                .filter(|dir| dir.join(META).is_file())
                .filter_map(|dir| match Meeting::load(dir) {
                    Ok(meeting) => Some(meeting),
                    Err(e) => {
                        log::warn!("skipping {}: {e:#}", dir.display());
                        None
                    }
                })
                .collect()
        };
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let chunk = dirs.len().div_ceil(threads).max(64);
        let mut meetings: Vec<Meeting> = if dirs.len() <= chunk {
            load(&dirs)
        } else {
            std::thread::scope(|scope| {
                let workers: Vec<_> = dirs.chunks(chunk).map(|part| scope.spawn(move || load(part))).collect();
                workers.into_iter().flat_map(|w| w.join().expect("a thread reading meetings panicked")).collect()
            })
        };
        meetings.sort_by_key(|m| std::cmp::Reverse(m.meta.started_at.timestamp()));
        Ok(meetings)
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
        if matches!(query.to_lowercase().as_str(), "last" | "latest") {
            return self
                .meetings()?
                .into_iter()
                .next()
                .with_context(|| format!("no meetings in {} yet", self.root.display()));
        }
        if is_plain_name(query) {
            let exact = self.root.join(query);
            if exact.is_dir() && exact.join(META).is_file() {
                return Meeting::load(exact);
            }
        }
        resolve_in(&self.meetings()?, query)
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
    if matches!(query.to_lowercase().as_str(), "last" | "latest") {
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

/// A file name of its own, not a path: no separators, no `.` or `..`.
fn is_plain_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!((parts.next(), parts.next()), (Some(std::path::Component::Normal(part)), None) if part == name)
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

    /// Reads `meeting.json` again.
    pub fn reload(&mut self) -> Result<()> {
        *self = Meeting::load(&self.dir)?;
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

    pub fn save(&self) -> Result<()> {
        let _held = self.hold_meta()?;
        write_atomic(&self.dir.join(META), &serde_json::to_string_pretty(&self.meta)?)
    }

    /// Changes `meeting.json` as it is on disk now, not as it was when this was loaded, so two
    /// changes made at once (a rename here, notes being written there) both land.
    pub fn modify(&mut self, change: impl FnOnce(&mut Meta)) -> Result<()> {
        let _held = self.hold_meta()?;
        let path = self.dir.join(META);
        let mut meta = match fs::read_to_string(&path) {
            Ok(json) => serde_json::from_str(&json).with_context(|| format!("parsing {}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.meta.clone(),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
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
        let key = self.lock_name("work");
        let mut held_here = claims();
        if held_here.contains(&key) {
            return Err(Busy(format!("\"{}\" is already being recorded or written up", self.meta.title)).into());
        }
        let held = match self.lock_path("work") {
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
                        let title = &self.meta.title;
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
        let library = fs::canonicalize(library).unwrap_or_else(|_| library.to_path_buf());
        format!("{:016x}-{}.{what}", fnv1a(library.as_os_str().as_encoded_bytes()), self.uid())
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

    /// Saves finished notes. They were written with the speaker names this was loaded with,
    /// which may no longer be the names on disk if someone renamed a voice meanwhile.
    pub fn set_enhanced(&mut self, markdown: &str, model: &str) -> Result<()> {
        write_atomic(&self.dir.join(ENHANCED), markdown)?;
        let written_with = self.meta.speakers.clone();
        self.modify(|meta| {
            meta.notes_edited = false;
            meta.enhanced_with = Some(model.to_owned());
            meta.enhanced_names = Some(written_with);
            meta.status = Status::Enhanced;
        })
    }

    /// Saves finished notes changed by hand. `edited` is false when putting back the notes
    /// as they were written.
    pub fn edit_enhanced(&mut self, markdown: &str, edited: bool) -> Result<()> {
        write_atomic(&self.dir.join(ENHANCED), markdown)?;
        self.modify(|meta| meta.notes_edited = edited)
    }

    /// Whether speakers were named, or renamed, after the finished notes were written, so
    /// the notes still call them something else.
    pub fn notes_predate_names(&self) -> bool {
        self.meta.status == Status::Enhanced
            && self.meta.enhanced_names.as_ref().is_some_and(|names| *names != self.meta.speakers)
    }

    pub fn has_transcript(&self) -> bool {
        self.dir.join(TRANSCRIPT).is_file()
    }

    pub fn has_enhanced(&self) -> bool {
        self.dir.join(ENHANCED).is_file()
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

    /// The tracks transcribed so far by a write-up that didn't finish.
    fn forget_partials(&self) -> Result<()> {
        for track in [Track::Mic, Track::System] {
            remove_if_there(&self.partial_path(track))?;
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
            None => "You".to_owned(),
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

    /// The notes template for this meeting; `None` follows Settings.
    pub fn set_template(&mut self, template: Option<&str>) -> Result<()> {
        self.modify(|meta| meta.template = template.map(str::to_owned))
    }

    /// Throws away the transcript and the finished notes, leaving the recording and your own
    /// notes, so the meeting can be written up afresh (with another engine, say). Speaker
    /// names go too: a new transcript numbers its voices anew.
    pub fn forget_write_up(&mut self) -> Result<()> {
        for name in [TRANSCRIPT, ENHANCED] {
            remove_if_there(&self.dir.join(name))?;
        }
        self.forget_partials()?;
        self.modify(|meta| {
            meta.speakers.clear();
            (meta.transcribed_with, meta.enhanced_with) = (None, None);
            meta.enhanced_names = None;
            meta.failed = None;
            meta.notes_edited = false;
            if meta.status != Status::Recording {
                meta.status = Status::Recorded;
            }
        })
    }
}

/// One track's transcript as its engine gave it, before the tracks are merged.
#[derive(Serialize, Deserialize)]
struct Partial {
    engine: String,
    diarize: bool,
    utterances: Vec<Utterance>,
}

impl Partials for Meeting {
    fn load(&self, track: Track, engine: &str, diarize: bool) -> Option<Vec<Utterance>> {
        let path = self.partial_path(track);
        let json = fs::read_to_string(&path).ok()?;
        match serde_json::from_str::<Partial>(&json) {
            // Made by another engine, or for a call where the track was a room: not this one.
            Ok(partial) => (partial.engine == engine && partial.diarize == diarize).then_some(partial.utterances),
            Err(e) => {
                log::warn!("ignoring {}: {e}", path.display());
                None
            }
        }
    }

    fn save(&self, track: Track, engine: &str, diarize: bool, utterances: &[Utterance]) -> Result<()> {
        let partial = Partial { engine: engine.to_owned(), diarize, utterances: utterances.to_vec() };
        write_atomic(&self.partial_path(track), &serde_json::to_string(&partial)?)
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
pub fn uid_for(started_at: &Zoned) -> String {
    const DIGITS: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
    let mut n = started_at.timestamp().as_nanosecond().clamp(0, u64::MAX as i128) as u64;
    let mut digits = [b'0'; 13];
    for digit in digits.iter_mut().rev() {
        *digit = DIGITS[(n % 32) as usize];
        n /= 32;
    }
    format!("m{}", std::str::from_utf8(&digits).expect("base 32 digits are ASCII"))
}

/// FNV-1a: a hash that is the same in every build, so the app and the command line agree on
/// lock names.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3))
}

/// An exclusive lock on a file, let go when dropped.
struct Held(#[allow(dead_code)] fs::File);

impl Held {
    fn open(path: &Path) -> Result<fs::File> {
        fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .with_context(|| format!("opening {}", path.display()))
    }

    fn wait(path: &Path) -> Result<Held> {
        let file = Self::open(path)?;
        file.lock().with_context(|| format!("locking {}", path.display()))?;
        Ok(Held(file))
    }

    fn try_now(path: &Path) -> Result<Option<Held>> {
        let file = Self::open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Held(file))),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(e)) => Err(e).with_context(|| format!("locking {}", path.display())),
        }
    }
}

/// Someone else is recording or writing the meeting up.
#[derive(Debug)]
pub struct Busy(pub String);

impl std::fmt::Display for Busy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Busy {}

/// A meeting claimed for recording or writing up. Dropping it lets go.
pub struct Claim {
    held: Option<Held>,
    key: String,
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
fn locks_dir() -> Option<&'static Path> {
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
    fn a_track_kept_part_way_is_found_again_and_goes_with_the_transcript() {
        let (_tmp, library) = library();
        let mut meeting = library.create("Call", at("2026-11-10T09:00:00[UTC]")).unwrap();
        let heard = [Utterance { speaker: "2".into(), start_ms: 5, end_ms: 9, text: "Hi.".into() }];
        assert!(meeting.load(Track::System, "soniox:v", true).is_none());
        Partials::save(&meeting, Track::System, "soniox:v", true, &heard).unwrap();
        assert!(meeting.dir().join("system.partial.json").is_file(), "kept in the meeting's folder");

        let reloaded = library.find("Call").unwrap();
        assert_eq!(reloaded.load(Track::System, "soniox:v", true).unwrap(), heard);
        assert!(reloaded.load(Track::System, "local:p", true).is_none(), "another engine's");
        assert!(reloaded.load(Track::System, "soniox:v", false).is_none(), "made for another use");
        assert!(reloaded.load(Track::Mic, "soniox:v", true).is_none(), "another track's");

        meeting.set_transcript(&Transcript { engine: "soniox:v".into(), segments: Vec::new() }).unwrap();
        assert!(!meeting.dir().join("system.partial.json").exists(), "the whole transcript replaces it");
        Partials::save(&meeting, Track::Mic, "soniox:v", false, &heard).unwrap();
        meeting.forget_write_up().unwrap();
        assert!(meeting.load(Track::Mic, "soniox:v", false).is_none(), "starting over starts from nothing");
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
        meeting.forget_write_up().unwrap();
        assert!(!library.find("Call").unwrap().meta.notes_edited);
    }
}
