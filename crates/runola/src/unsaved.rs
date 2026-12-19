//! Notes you typed that the disk wouldn't take. Each is a buffer of its own, kept by the
//! meeting's uid and not on the page of the meeting (which a reload, a refresh or a change of
//! library replaces), so nothing that happens to a meeting can lose it. A buffer goes when it is
//! saved or when you discard it, and not before. At quit, what still can't be saved is written
//! to a recovery file, and read back at the next launch.

use std::io::Read;
use std::path::{Path, PathBuf};

use runola_core::store::NotesFile;
use serde_json::{Value, json};

const LIMIT: u64 = 8 << 20;

#[derive(Clone)]
pub struct Owner {
    pub uid: String,
    pub id: String,
    pub title: String,
    pub hidden: Option<bool>,
}

impl From<&crate::app::Meeting> for Owner {
    fn from(m: &crate::app::Meeting) -> Self {
        Self { uid: m.uid.clone(), id: m.id.clone(), title: m.title.clone(), hidden: Some(m.kept) }
    }
}

#[derive(Clone, Default)]
pub struct Revision(std::sync::Arc<std::sync::atomic::AtomicU64>);

impl Revision {
    pub fn advance(&self) -> u64 {
        self.0.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1
    }

    pub fn is_current(&self, revision: u64) -> bool {
        self.0.load(std::sync::atomic::Ordering::Acquire) == revision
    }
}

/// One meeting's notes that aren't on disk.
#[derive(Clone, Debug, PartialEq)]
pub struct Unsaved {
    /// The meeting's folder name when the save last failed, which is where it is tried again.
    pub id: String,
    pub title: String,
    pub text: String,
    /// Why the last try failed, as the system said it.
    pub why: String,
    /// The meeting's folder no longer exists, so no try can work.
    pub gone: bool,
    pub file: NotesFile,
    pub hidden: Option<bool>,
    /// Present only after launch recovery. Recovered text can be appended, never replaced.
    pub recovered_on: Option<String>,
    pub recovery: Option<RecoveryFile>,
    /// "Discard…" was pressed and the question is on the page.
    pub asking_discard: bool,
}

impl Unsaved {
    pub fn new(id: &str, title: &str, text: &str, why: &str, gone: bool) -> Self {
        Unsaved {
            id: id.into(),
            title: title.into(),
            text: text.into(),
            why: why.into(),
            gone,
            file: NotesFile::Pad,
            hidden: None,
            recovered_on: None,
            recovery: None,
            asking_discard: false,
        }
    }
}

/// What a recovery file holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Recovered {
    pub uid: String,
    pub buffer: Unsaved,
}

/// The exact generation read or written by this window. A different window can replace it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryFile {
    path: PathBuf,
    stamp: Stamp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Stamp {
    modified: std::time::SystemTime,
    len: u64,
    #[cfg(unix)]
    inode: (u64, u64),
}

impl Stamp {
    fn of(meta: std::fs::Metadata) -> std::io::Result<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Ok(Self {
            modified: meta.modified()?,
            len: meta.len(),
            #[cfg(unix)]
            inode: (meta.dev(), meta.ino()),
        })
    }
}

fn file(dir: &Path, uid: &str) -> Option<PathBuf> {
    (!uid.is_empty() && uid.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')))
        .then(|| dir.join(format!("unsaved-{uid}.json")))
}

fn stamp(path: &Path) -> std::io::Result<Stamp> {
    Stamp::of(std::fs::symlink_metadata(path)?)
}

impl RecoveryFile {
    fn is_current(&self, dir: &Path) -> bool {
        self.path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| read(dir, name))
            .is_some_and(|found| found.buffer.recovery.as_ref() == Some(self))
    }
}

fn guard(dir: &Path) -> anyhow::Result<runola_core::fsx::Lock> {
    runola_core::fsx::Lock::wait(&dir.join(".unsaved.lock"))
}

/// Writes a buffer where the next launch will find it, for you alone to read.
pub fn keep(dir: &Path, uid: &str, u: &mut Unsaved) -> anyhow::Result<()> {
    let Some(path) = file(dir, uid) else { anyhow::bail!("no name for the recovery file") };
    // A restored draft needs no new write, even if its state folder is now read-only.
    if u.recovered_on.is_some() && u.recovery.as_ref().is_some_and(|r| r.path == path && r.is_current(dir)) {
        return Ok(());
    }
    let _lock = guard(dir)?;
    match stamp(&path) {
        Ok(found) if u.recovery.as_ref().is_some_and(|r| r.path == path && r.stamp == found && r.is_current(dir)) => {}
        Ok(_) => anyhow::bail!("another copy of these notes is already in recovery"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let edited = match u.file {
        NotesFile::Pad => None,
        NotesFile::Finished { edited } => Some(edited),
    };
    let date = u.recovered_on.clone().unwrap_or_else(|| jiff::ZonedDateTime::now().date().to_string());
    let body = serde_json::to_vec(&json!({
        "uid": uid, "id": u.id, "title": u.title, "text": u.text, "keep_from_assistants": u.hidden,
        "edited": edited, "date": date,
    }))?;
    anyhow::ensure!(body.len() as u64 <= LIMIT, "these notes are too large for a recovery file");
    runola_core::fsx::write_atomic(&path, &body, true)?;
    u.recovery = Some(RecoveryFile { stamp: stamp(&path)?, path });
    Ok(())
}

/// Removes a buffer's recovery file, if it has one.
pub fn forget(recovery: &RecoveryFile) -> anyhow::Result<()> {
    let Some(dir) = recovery.path.parent() else { return Ok(()) };
    let _lock = guard(dir)?;
    match stamp(&recovery.path) {
        Ok(found) if found == recovery.stamp && recovery.is_current(dir) => {
            std::fs::remove_file(&recovery.path)?;
            runola_core::fsx::sync_dir(dir)?;
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

/// Every recovery file left by a Runola that quit with notes unsaved.
pub fn recovered(dir: &Path) -> (Vec<Recovered>, usize) {
    let Ok(entries) = std::fs::read_dir(dir) else { return (Vec::new(), 0) };
    let (mut found, mut unreadable) = (Vec::new(), 0);
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("unsaved-") || !name.ends_with(".json") {
            continue;
        }
        match read(dir, &name) {
            Some(recovery) => found.push(recovery),
            None => unreadable += 1,
        }
    }
    found.sort_by(|a, b| a.uid.cmp(&b.uid));
    (found, unreadable)
}

fn read(dir: &Path, name: &str) -> Option<Recovered> {
    let opened = runola_core::store::open_inside(dir, name, false).ok()??;
    let meta = opened.metadata().ok()?;
    let stamp = Stamp::of(meta).ok()?;
    if stamp.len > LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    opened.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > LIMIT {
        return None;
    }
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    let text = |key: &str| v.get(key).and_then(Value::as_str);
    let uid = text("uid")?;
    let path = file(dir, uid)?;
    if path != dir.join(name) {
        return None;
    }
    let mut buffer = Unsaved::new(text("id")?, text("title")?, text("text")?, "", false);
    buffer.hidden = v.get("keep_from_assistants").and_then(Value::as_bool);
    if let Some(edited) = v.get("edited").and_then(Value::as_bool) {
        buffer.file = NotesFile::Finished { edited };
    }
    buffer.recovered_on = Some(
        text("date")
            .and_then(|date| date.parse::<jiff::civil::Date>().ok())
            .or_else(|| {
                jiff::Timestamp::try_from(stamp.modified)
                    .ok()
                    .map(|at| at.to_zoned_datetime(jiff::tz::TimeZone::system()).date())
            })
            .map(|date| date.to_string())
            .unwrap_or_else(|| jiff::ZonedDateTime::now().date().to_string()),
    );
    buffer.recovery = Some(RecoveryFile { path, stamp });
    Some(Recovered { uid: uid.into(), buffer })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_fifo_and_a_fifty_megabyte_recovery_do_not_hang_startup() {
        let dir = tempfile::tempdir().unwrap();
        let large = dir.path().join("unsaved-large.json");
        std::fs::File::create(&large).unwrap().set_len(50 * 1024 * 1024).unwrap();
        let fifo = dir.path().join("unsaved-pipe.json");
        assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        let path = dir.path().to_owned();
        let (done, loaded) = std::sync::mpsc::channel();
        std::thread::spawn(move || done.send(recovered(&path)).ok());
        let (notes, unreadable) = loaded.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        assert!(notes.is_empty());
        assert_eq!(unreadable, 2);
        assert!(large.exists() && fifo.exists());
    }

    #[test]
    fn a_buffer_is_kept_by_uid_read_back_and_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let mut u = Unsaved::new("2026-11-10 Q1", "Q1 roadmap", "the important point", "disk full", false);
        keep(dir.path(), "u-1", &mut u).unwrap();
        let previous = recovered(dir.path()).0.pop().unwrap().buffer.recovery.unwrap();
        u.text = "later words".into();
        keep(dir.path(), "u-1", &mut u).unwrap();
        keep(dir.path(), "u-2", &mut Unsaved::new("b", "Other", "x", "y", true)).unwrap();
        let (back, unreadable) = recovered(dir.path());
        assert_eq!(unreadable, 0);
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].uid, "u-1");
        assert_eq!(back[0].buffer.text, "later words");
        // Another window may neither replace a file it didn't load nor remove a newer copy.
        assert!(keep(dir.path(), "u-1", &mut Unsaved::new("a", "A", "other", "why", false)).is_err());
        forget(&previous).unwrap();
        assert_eq!(recovered(dir.path()).0.len(), 2);
        forget(u.recovery.as_ref().unwrap()).unwrap();
        forget(u.recovery.as_ref().unwrap()).unwrap();
        assert_eq!(recovered(dir.path()).0.iter().map(|r| r.uid.as_str()).collect::<Vec<_>>(), ["u-2"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(dir.path().join("unsaved-u-2.json")).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "only you can read it");
        }
        // A name that could climb out of the folder is cleaned, and nothing is written for none.
        assert!(keep(dir.path(), "../..", &mut u).is_err());
        assert!(!dir.path().join("..").join("unsaved-.json").exists());
    }
}
