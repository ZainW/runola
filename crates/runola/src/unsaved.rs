//! Notes you typed that the disk wouldn't take. Each is a buffer of its own, kept by the
//! meeting's uid and not on the page of the meeting (which a reload, a refresh or a change of
//! library replaces), so nothing that happens to a meeting can lose it. A buffer goes when it is
//! saved or when you discard it, and not before. At quit, what still can't be saved is written
//! to a recovery file, and read back at the next launch.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// How long to wait, in seconds, after the nth failed try in a row before the next: 2, 5, 15,
/// then every 30.
pub fn backoff(failed: u32) -> f64 {
    match failed {
        0 | 1 => 2.0,
        2 => 5.0,
        3 => 15.0,
        _ => 30.0,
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
    /// Changes whenever [`Unsaved::text`] does, so a result for older text never marks newer
    /// text as saved.
    pub revision: u64,
    /// A try is under way in the background.
    pub trying: bool,
    /// How many tries in a row have failed.
    pub failed: u32,
    /// The window clock after which the next try is made.
    pub next_try: f64,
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
            revision: 1,
            trying: false,
            failed: 1,
            next_try: 0.0,
            asking_discard: false,
        }
    }

    /// Puts newer text in the buffer.
    pub fn set_text(&mut self, text: &str) {
        if self.text != text {
            self.text = text.into();
            self.revision += 1;
        }
    }
}

/// What a recovery file holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Recovered {
    pub uid: String,
    pub id: String,
    pub title: String,
    pub text: String,
}

fn file(dir: &Path, uid: &str) -> Option<PathBuf> {
    let safe: String = uid.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect();
    if safe.is_empty() {
        return None;
    }
    Some(dir.join(format!("unsaved-{safe}.json")))
}

/// Writes a buffer where the next launch will find it, for you alone to read.
pub fn keep(dir: &Path, uid: &str, u: &Unsaved) -> anyhow::Result<()> {
    let Some(path) = file(dir, uid) else { anyhow::bail!("no name for the recovery file") };
    let body = json!({ "uid": uid, "id": u.id, "title": u.title, "text": u.text });
    runola_core::fsx::write_atomic(&path, body.to_string().as_bytes(), true)
}

/// Removes a buffer's recovery file, if it has one.
pub fn forget(dir: &Path, uid: &str) {
    if let Some(path) = file(dir, uid) {
        let _ = std::fs::remove_file(path);
    }
}

/// Every recovery file left by a Runola that quit with notes unsaved.
pub fn recovered(dir: &Path) -> Vec<Recovered> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut found: Vec<Recovered> = entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("unsaved-"))
        .filter_map(|e| {
            let bytes = std::fs::read(e.path()).ok().filter(|b| b.len() < 8 << 20)?;
            let v: Value = serde_json::from_slice(&bytes).ok()?;
            let text = |key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
            Some(Recovered { uid: text("uid")?, id: text("id")?, title: text("title")?, text: text("text")? })
        })
        .collect();
    found.sort_by(|a, b| a.uid.cmp(&b.uid));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_buffer_is_kept_by_uid_read_back_and_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let mut u = Unsaved::new("2026-11-10 Q1", "Q1 roadmap", "the important point", "disk full", false);
        keep(dir.path(), "u-1", &u).unwrap();
        u.set_text("later words");
        keep(dir.path(), "u-1", &u).unwrap();
        keep(dir.path(), "u-2", &Unsaved::new("b", "Other", "x", "y", true)).unwrap();
        let back = recovered(dir.path());
        assert_eq!(back.len(), 2);
        assert_eq!(
            back[0],
            Recovered {
                uid: "u-1".into(),
                id: "2026-11-10 Q1".into(),
                title: "Q1 roadmap".into(),
                text: "later words".into()
            }
        );
        forget(dir.path(), "u-1");
        forget(dir.path(), "u-1");
        assert_eq!(recovered(dir.path()).iter().map(|r| r.uid.as_str()).collect::<Vec<_>>(), ["u-2"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(dir.path().join("unsaved-u-2.json")).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "only you can read it");
        }
        // A name that could climb out of the folder is cleaned, and nothing is written for none.
        assert!(keep(dir.path(), "../..", &u).is_err());
        assert!(!dir.path().join("..").join("unsaved-.json").exists());
    }

    #[test]
    fn tries_back_off_two_five_fifteen_then_every_thirty() {
        assert_eq!([1, 2, 3, 4, 9].map(backoff), [2.0, 5.0, 15.0, 30.0, 30.0]);
    }

    #[test]
    fn newer_text_is_a_new_revision_and_the_same_text_is_not() {
        let mut u = Unsaved::new("a", "A", "one", "why", false);
        let first = u.revision;
        u.set_text("one");
        assert_eq!(u.revision, first);
        u.set_text("two");
        assert_eq!(u.revision, first + 1);
    }
}
