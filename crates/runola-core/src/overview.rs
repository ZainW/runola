//! The library seen whole: every meeting's action items and the people named in it, read from
//! the few small files that say them (`meeting.json`, `enhanced.md`, `action-items.json`),
//! never the transcripts. Scanning again reads only the meetings whose files changed since, so
//! keeping it current is cheap even for a library of hundreds.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result};
use jiff::ZonedDateTime;

use crate::action_items::{self, Item, Mark};
use crate::store::Meeting;

/// What a meeting's files looked like when read: each one's length and when it last changed.
type Stamp = [Option<(u64, SystemTime)>; 3];

/// One meeting, as far as the overview needs it.
#[derive(Clone, Debug)]
pub struct Entry {
    /// The meeting's folder name.
    pub id: String,
    pub title: String,
    pub started_at: ZonedDateTime,
    pub duration_ms: u64,
    /// The names given to its voices, by speaker id.
    pub speakers: BTreeMap<String, String>,
    pub items: Vec<Item>,
    /// Whether each of `items` is done.
    pub done: Vec<bool>,
    pub marks: Vec<Mark>,
    stamp: Stamp,
}

impl Entry {
    /// A meeting known only in memory, for made-up libraries.
    pub fn new(
        id: &str,
        title: &str,
        started_at: ZonedDateTime,
        duration_ms: u64,
        speakers: BTreeMap<String, String>,
        notes: &str,
    ) -> Entry {
        let names: Vec<&str> = speakers.values().map(String::as_str).collect();
        let items = action_items::parse(notes, &names);
        let done = vec![false; items.len()];
        Entry {
            id: id.into(),
            title: title.into(),
            started_at,
            duration_ms,
            speakers,
            items,
            done,
            marks: Vec::new(),
            stamp: [None; 3],
        }
    }

    /// Whether item `index` is done.
    pub fn is_done(&self, index: usize) -> bool {
        self.done.get(index).copied().unwrap_or(false)
    }

    /// Marks item `index` done or not, as [`Meeting::mark_action_item`] does on disk.
    pub fn mark(&mut self, index: usize, done: bool) {
        self.marks = action_items::marked(&self.items, &self.marks, index, done);
        self.done = action_items::done(&self.items, &self.marks);
    }

    /// Reads one meeting already loaded from disk: its items and ticks. A damaged file of
    /// ticks costs the ticks, not the meeting; ticking one sets it aside.
    pub fn of(meeting: &Meeting) -> Result<Entry> {
        let items = meeting.action_items()?;
        let marks = meeting.action_marks().unwrap_or_else(|e| {
            log::warn!("{e:#}");
            Vec::new()
        });
        Ok(Self::with(meeting, items, marks))
    }

    /// Reads one meeting for an assistant, where an unreadable meeting or file means the
    /// meeting couldn't be read rather than an empty list of items.
    pub fn of_readable(meeting: &Meeting) -> Result<Entry> {
        let items = meeting.action_items()?;
        let marks = meeting.action_marks()?;
        Ok(Self::with(meeting, items, marks))
    }

    fn with(meeting: &Meeting, items: Vec<Item>, marks: Vec<Mark>) -> Entry {
        Entry {
            id: meeting.id(),
            title: meeting.meta.title.clone(),
            started_at: meeting.meta.started_at.clone(),
            duration_ms: meeting.meta.duration_ms,
            done: action_items::done(&items, &marks),
            speakers: meeting.meta.speakers.clone(),
            items,
            marks,
            stamp: [None; 3],
        }
    }

    fn read(dir: &Path, stamp: Stamp) -> Result<Entry> {
        let meeting = Meeting::load(dir)?;
        let mut entry = Entry::of(&meeting)?;
        entry.stamp = stamp;
        Ok(entry)
    }
}

fn stamp(dir: &Path) -> Stamp {
    let of = |name: &str| {
        fs::metadata(dir.join(name)).ok().map(|m| (m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH)))
    };
    [of("meeting.json"), of("enhanced.md"), of(action_items::FILE)]
}

/// Which action items to show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Show {
    #[default]
    Open,
    Done,
    All,
}

/// An action item in the overview: the meeting, by position, and the item in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct At {
    pub entry: usize,
    pub item: usize,
}

/// Every meeting, newest first.
#[derive(Clone, Debug, Default)]
pub struct Overview {
    pub entries: Vec<Entry>,
    /// The names you go by besides "Me": what you named your own voice, and your account's name.
    pub yours: BTreeSet<String>,
    account: BTreeSet<String>,
}

impl Overview {
    /// Reads the library at `root`, reusing what `before` read of meetings whose files haven't
    /// changed since. A meeting that can't be read is left out, as the library leaves it out.
    pub fn scan(root: &Path, before: Option<&Overview>) -> Result<Overview> {
        let mut known: HashMap<&str, &Entry> = HashMap::new();
        for entry in before.map_or(&[][..], |b| &b.entries) {
            known.insert(&entry.id, entry);
        }
        let mut dirs: Vec<PathBuf> = Vec::new();
        for entry in fs::read_dir(root).with_context(|| format!("reading {}", root.display()))? {
            dirs.push(entry?.path());
        }
        let read = |part: &[PathBuf]| -> Vec<Entry> {
            part.iter()
                .filter_map(|dir| {
                    let stamp = stamp(dir);
                    stamp[0]?;
                    let id = dir.file_name()?.to_string_lossy();
                    if let Some(entry) = known.get(id.as_ref()).filter(|e| e.stamp == stamp) {
                        return Some((*entry).clone());
                    }
                    Entry::read(dir, stamp).inspect_err(|e| log::warn!("skipping {}: {e:#}", dir.display())).ok()
                })
                .collect()
        };
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let chunk = dirs.len().div_ceil(threads).max(64);
        let mut entries: Vec<Entry> = if dirs.len() <= chunk {
            read(&dirs)
        } else {
            std::thread::scope(|scope| {
                let read = &read;
                let workers: Vec<_> = dirs.chunks(chunk).map(|part| scope.spawn(move || read(part))).collect();
                let mut entries = Vec::new();
                for worker in workers {
                    match worker.join() {
                        Ok(part) => entries.extend(part),
                        Err(_) => anyhow::bail!("a thread reading meetings for their action items panicked"),
                    }
                }
                Ok(entries)
            })?
        };
        entries.sort_by_key(|e| std::cmp::Reverse(e.started_at.timestamp()));
        let account = before.map(|b| b.account.clone()).unwrap_or_else(account_names);
        Ok(Overview::new(entries, account))
    }

    /// The overview of just `meetings`, newest first, without reading any others. Whoever
    /// chose them chose what is counted and whose names are yours. Also gives the titles of the
    /// meetings whose action items couldn't be read, so the caller can say the list is short.
    pub fn from_meetings(meetings: &[Meeting]) -> (Overview, Vec<String>) {
        let mut entries = Vec::new();
        let mut unreadable = Vec::new();
        for meeting in meetings {
            match Entry::of_readable(meeting) {
                Ok(entry) => entries.push(entry),
                Err(_) => unreadable.push(meeting.meta.title.clone()),
            }
        }
        entries.sort_by_key(|e| std::cmp::Reverse(e.started_at.timestamp()));
        (Overview::new(entries, account_names()), unreadable)
    }

    /// An overview of meetings already read. `account` holds your account's names (lowercase
    /// words), which with the names you gave your own voice are [`Overview::yours`].
    pub fn new(entries: Vec<Entry>, account: BTreeSet<String>) -> Overview {
        let mut yours = account.clone();
        for entry in &entries {
            if let Some(name) = entry.speakers.get(crate::stt::YOU) {
                yours.insert(action_items::key(name));
            }
        }
        yours.retain(|name| !name.is_empty());
        Overview { entries, yours, account }
    }

    /// Whether `other` was read from the same files, unchanged: then it shows nothing new.
    pub fn same_files(&self, other: &Overview) -> bool {
        self.entries.len() == other.entries.len()
            && self.entries.iter().zip(&other.entries).all(|(a, b)| a.id == b.id && a.stamp == b.stamp)
    }

    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn entry_mut(&mut self, id: &str) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.id == id)
    }

    /// Whether an item is yours: its owner is "Me", "You", or one of your names.
    pub fn is_yours(&self, item: &Item) -> bool {
        item.owner.as_deref().is_some_and(|owner| action_items::is_yours(owner, &self.yours))
    }

    /// The action items to show: open ones before done ones, each by meeting, newest first,
    /// in the order the notes give them. `mine` keeps only yours.
    pub fn items(&self, show: Show, mine: bool) -> Vec<At> {
        let mut open = Vec::new();
        let mut done = Vec::new();
        for (e, entry) in self.entries.iter().enumerate() {
            for (i, item) in entry.items.iter().enumerate() {
                if mine && !self.is_yours(item) {
                    continue;
                }
                let at = At { entry: e, item: i };
                match (entry.is_done(i), show) {
                    (false, Show::Open | Show::All) => open.push(at),
                    (true, Show::Done | Show::All) => done.push(at),
                    _ => {}
                }
            }
        }
        open.extend(done);
        open
    }

    /// How many items are still open, and how many of those are yours.
    pub fn open_count(&self) -> (usize, usize) {
        let mut counts = (0, 0);
        for entry in &self.entries {
            for (item, done) in entry.items.iter().zip(&entry.done) {
                if !done {
                    counts.0 += 1;
                    counts.1 += self.is_yours(item) as usize;
                }
            }
        }
        counts
    }

    /// The open items at `found`, as a Markdown checklist under a heading per meeting.
    pub fn checklist(&self, found: &[At], date: impl Fn(&ZonedDateTime) -> String) -> String {
        let mut out = String::new();
        let mut last = None;
        for at in found {
            let entry = &self.entries[at.entry];
            if entry.is_done(at.item) {
                continue;
            }
            if last != Some(at.entry) {
                if last.is_some() {
                    out.push('\n');
                }
                out.push_str(&format!("## {} · {}\n", entry.title, date(&entry.started_at)));
                last = Some(at.entry);
            }
            out.push_str(&format!("- [ ] {}\n", entry.items[at.item].line()));
        }
        out
    }
}

/// Your account's full name and first name, lowercase, where the system knows them.
fn account_names() -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    if let Some(full) = account_name() {
        let full = action_items::key(&full);
        if let Some(first) = full.split(' ').next().filter(|first| first.len() > 1 && *first != full) {
            names.insert(first.to_string());
        }
        names.insert(full);
    }
    names
}

/// The full name on this user's account: the first part of the GECOS field, which macOS fills
/// with the name you gave when making the account.
#[cfg(unix)]
pub fn account_name() -> Option<String> {
    let mut buffer = vec![0u8; 16 * 1024];
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: every pointer is to memory of the size given, kept alive for the call, and the
    // strings read after it point into `buffer`, which outlives them.
    let status =
        unsafe { libc::getpwuid_r(libc::getuid(), &mut entry, buffer.as_mut_ptr().cast(), buffer.len(), &mut found) };
    if status != 0 || found.is_null() || entry.pw_gecos.is_null() {
        return None;
    }
    let gecos = unsafe { std::ffi::CStr::from_ptr(entry.pw_gecos) }.to_string_lossy().into_owned();
    let name = gecos.split(',').next().unwrap_or_default().trim().to_string();
    (!name.is_empty()).then_some(name)
}

#[cfg(not(unix))]
pub fn account_name() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> ZonedDateTime {
        text.parse().unwrap()
    }

    #[test]
    fn items_are_open_first_then_by_meeting_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let library = crate::store::Library::open(dir.path()).unwrap();
        let mut old = library.create("Old", at("2026-11-01T10:00:00+00:00[UTC]")).unwrap();
        old.set_enhanced("## Action items\n- Me: old one\n- Priya: old two\n", "test").unwrap();
        let mut new = library.create("New", at("2026-11-08T10:00:00+00:00[UTC]")).unwrap();
        new.set_enhanced("## Notes\n- nothing\n\n## Action items\n- Marcus: new one\n", "test").unwrap();
        library.create("No notes", at("2026-11-09T10:00:00+00:00[UTC]")).unwrap();
        old.mark_action_item(0, Some("Me"), "old one", true).unwrap();

        let overview = Overview::scan(dir.path(), None).unwrap();
        let lines = |found: Vec<At>| -> Vec<String> {
            found.iter().map(|at| overview.entries[at.entry].items[at.item].line()).collect()
        };
        assert_eq!(lines(overview.items(Show::Open, false)), ["Marcus: new one", "Priya: old two"]);
        assert_eq!(lines(overview.items(Show::All, false)), ["Marcus: new one", "Priya: old two", "Me: old one"]);
        assert_eq!(lines(overview.items(Show::Done, false)), ["Me: old one"]);
        assert_eq!(lines(overview.items(Show::All, true)), ["Me: old one"]);
        assert_eq!(overview.open_count(), (2, 0));
        let list = overview.checklist(&overview.items(Show::All, false), |z| z.strftime("%-d %b").to_string());
        assert_eq!(list, "## New · 8 Nov\n- [ ] Marcus: new one\n\n## Old · 1 Nov\n- [ ] Priya: old two\n");

        // Scanning again reads only what changed.
        new.mark_action_item(0, Some("Marcus"), "new one", true).unwrap();
        let again = Overview::scan(dir.path(), Some(&overview)).unwrap();
        assert_eq!(again.open_count(), (1, 0));
    }

    #[test]
    fn the_name_you_gave_your_own_voice_makes_items_yours() {
        let mut speakers = BTreeMap::new();
        speakers.insert("you".to_string(), "Zain".to_string());
        let entry = Entry::new(
            "m",
            "Sync",
            at("2026-11-01T10:00:00+00:00[UTC]"),
            0,
            speakers,
            "## Action items\n- Zain: ship it\n- Priya: check\n",
        );
        let overview = Overview::new(vec![entry], BTreeSet::new());
        assert_eq!(overview.open_count(), (2, 1));
        // Renaming your voice back drops the old name from yours on the next read.
        let mut renamed = overview.entries[0].clone();
        renamed.speakers.insert("you".into(), "Z".into());
        let overview = Overview::new(vec![renamed], overview.account.clone());
        assert!(!overview.yours.contains("zain"));
    }
}
