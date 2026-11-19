//! Action items and people across the whole library, for the window. The library is read on a
//! thread of its own, so a large one never holds up a frame: at launch, whenever meetings
//! change, and every few seconds while one of these pages is open, which only reads again the
//! meetings whose files changed.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use rune::{TextEdit, Waker};
use runola_core::action_items::{self, key};
use runola_core::overview::{Overview, Show};
use runola_core::people::{Person, Renamed};

use crate::app::{App, Meeting, Stage, View};

/// How often an open page looks for changes made outside the window, in seconds.
const LOOK_EVERY: f64 = 5.0;

enum Job {
    Scan(PathBuf),
    Rename { root: PathBuf, ids: Vec<String>, from: String, to: String },
}

/// News from the thread reading the library.
pub enum News {
    Scanned(Overview),
    Renamed { to: String, done: Renamed },
}

/// The thread that reads the library, and how to reach it.
pub struct Indexer {
    jobs: Sender<Job>,
    news: Receiver<News>,
}

impl Indexer {
    pub fn start(waker: Waker) -> Indexer {
        let (jobs, inbox) = channel::<Job>();
        let (tell, news) = channel();
        std::thread::Builder::new()
            .name("runola-overview".into())
            .spawn(move || {
                let mut last: Option<(PathBuf, Overview)> = None;
                while let Ok(job) = inbox.recv() {
                    // Asked several times while busy, it reads once.
                    let mut scan = None;
                    for job in std::iter::once(job).chain(inbox.try_iter()) {
                        match job {
                            Job::Scan(root) => scan = Some(root),
                            Job::Rename { root, ids, from, to } => {
                                let done = runola_core::people::rename(&root, &ids, &from, &to);
                                let _ = tell.send(News::Renamed { to, done });
                                scan = Some(root);
                            }
                        }
                    }
                    let Some(root) = scan else { continue };
                    let before = last.as_ref().filter(|(at, _)| *at == root).map(|(_, o)| o);
                    match Overview::scan(&root, before) {
                        Ok(overview) => {
                            let _ = tell.send(News::Scanned(overview.clone()));
                            last = Some((root, overview));
                        }
                        Err(e) => log::warn!("couldn't read the library for action items: {e:#}"),
                    }
                    waker();
                }
            })
            .expect("starting the thread that reads the library");
        Indexer { jobs, news }
    }

    pub fn scan(&self, root: &Path) {
        let _ = self.jobs.send(Job::Scan(root.to_path_buf()));
    }

    fn rename(&self, root: &Path, ids: Vec<String>, from: &str, to: &str) {
        let _ = self.jobs.send(Job::Rename { root: root.to_path_buf(), ids, from: from.into(), to: to.into() });
    }

    fn news(&self) -> Vec<News> {
        self.news.try_iter().collect()
    }
}

/// A person being renamed on their page, and whether the change is waiting to be confirmed.
pub struct PersonRename {
    /// Who, by [`Person::key`].
    pub key: String,
    pub edit: TextEdit,
    pub confirming: bool,
}

impl App {
    /// Shows the action items or people instead of a meeting.
    pub fn show_view(&mut self, view: View) {
        self.commit_title();
        self.finish_editing_notes();
        self.close_player();
        self.selected = None;
        self.renaming = None;
        if !matches!((&self.view, &view), (View::Person(a), View::Person(b)) if a == b) {
            self.person_rename = None;
        }
        self.view = view;
        self.rescan();
    }

    /// Reads the library again in the background, if there is one.
    pub fn rescan(&mut self) {
        if let (Some(indexer), Some(engine)) = (&self.indexer, &self.engine) {
            indexer.scan(engine.library_root());
            self.scanned_at = self.now;
        }
    }

    /// Lands what the thread reading the library found, and asks it to read again when meetings
    /// changed or a page has been open a while. Returns whether anything changed on screen.
    pub fn poll_overview(&mut self, meetings_changed: bool, tx: &mut rune::Tx) -> bool {
        let Some(indexer) = &self.indexer else { return false };
        let mut changed = false;
        for news in indexer.news() {
            changed = true;
            match news {
                News::Scanned(overview) => {
                    self.overview = overview;
                    self.indexed = true;
                    self.people = self.overview.people();
                }
                News::Renamed { to, done } => self.renamed(&to, done),
            }
        }
        let open = self.view != View::Meetings;
        if meetings_changed || (open && self.now - self.scanned_at >= LOOK_EVERY) {
            self.rescan();
        }
        if open {
            tx.wake_at(self.scanned_at + LOOK_EVERY);
        }
        changed
    }

    /// Ticks an action item off, or back on. `index` is where it sits in the meeting's notes and
    /// `text` what it says, which finds it if the notes have changed since.
    pub fn mark_item(&mut self, id: &str, index: usize, text: &str, done: bool) {
        if let Some(Err(e)) = self.engine.as_ref().map(|engine| engine.mark_action_item(id, index, text, done)) {
            return self.say(format!("Couldn’t save that: {e:#}"));
        }
        // Shown at once; the next read of the library agrees.
        if let Some(entry) = self.overview.entry_mut(id) {
            let wanted = key(text);
            let at = Some(index)
                .filter(|i| entry.items.get(*i).is_some_and(|item| key(&item.text) == wanted))
                .or_else(|| entry.items.iter().position(|item| key(&item.text) == wanted));
            if let Some(at) = at {
                entry.mark(at, done);
            }
        }
        self.rescan();
    }

    /// The person a page is about.
    pub fn person(&self, key: &str) -> Option<&Person> {
        self.people.iter().find(|p| p.key == key)
    }

    /// The meetings a person's rename would change, and those left out because they are being
    /// recorded or written up.
    pub fn rename_reach(&self, person: &Person) -> (Vec<String>, usize) {
        let mut ids = Vec::new();
        let mut busy = 0;
        for &e in &person.meetings {
            let id = &self.overview.entries[e].id;
            if self.is_recording(id) || self.meeting(id).is_some_and(Meeting::working) {
                busy += 1;
            } else {
                ids.push(id.clone());
            }
        }
        (ids, busy)
    }

    /// Renames the person being renamed in every meeting they were in.
    pub fn confirm_person_rename(&mut self) {
        let Some(rename) = self.person_rename.take() else { return };
        let Some(person) = self.person(&rename.key).cloned() else { return };
        let to = rename.edit.text.trim().to_string();
        if to.is_empty() || to == person.name {
            return;
        }
        let (ids, _) = self.rename_reach(&person);
        if ids.is_empty() {
            return self.say("Those meetings are being written up. Try again once they’re done.");
        }
        match (&self.indexer, &self.engine) {
            (Some(indexer), Some(engine)) => indexer.rename(engine.library_root(), ids, &person.name, &to),
            _ => {
                // Made-up meetings change in memory.
                let from = key(&person.name);
                let mut changed = Vec::new();
                for id in ids {
                    if let Some(entry) = self.overview.entry_mut(&id) {
                        for name in entry.speakers.values_mut().filter(|name| key(name) == from) {
                            *name = to.clone();
                        }
                    }
                    if let Some(m) = self.meeting_mut(&id) {
                        for name in m.others.iter_mut().filter(|name| key(name) == from) {
                            *name = to.clone();
                        }
                        m.names_changed = m.stage == Stage::Done;
                    }
                    changed.push((id, true));
                }
                self.people = self.overview.people();
                self.renamed(&to, Renamed { changed, failed: Vec::new() });
            }
        }
        self.view = View::Person(key(&to));
    }

    /// Shows a rename across meetings as done: the meetings it changed, read again.
    fn renamed(&mut self, to: &str, done: Renamed) {
        for (id, predates) in &done.changed {
            let reload = self.meeting(id).is_some_and(|m| m.loaded && !m.working());
            let fresh = self.engine.as_ref().filter(|_| reload).and_then(|engine| engine.reload(id).ok());
            if let Some(m) = self.meeting_mut(id) {
                match fresh {
                    Some(fresh) => {
                        let (day, when, unread) = (m.day, m.when.clone(), m.unread);
                        *m = Meeting { day, when, unread, ..fresh };
                    }
                    None => m.names_changed = *predates && m.stage == Stage::Done,
                }
            }
            if self.selected.as_deref() == Some(id.as_str()) {
                self.renaming = None;
            }
        }
        self.filtered_for = None;
        let count = done.changed.len();
        let line = match (count, done.failed.first()) {
            (_, Some((_, why))) => format!("Renamed in {count} meetings, but not in {}: {why}", done.failed.len()),
            (1, None) => format!("Now {to} in 1 meeting"),
            (n, None) => format!("Now {to} in {n} meetings"),
        };
        self.say(line);
    }

    /// The open action items as a Markdown checklist, by meeting.
    pub fn open_items_markdown(&self) -> String {
        let found = self.overview.items(Show::Open, self.mine);
        self.overview.checklist(&found, |at| at.strftime("%a %-d %b").to_string())
    }
}

/// Whether the action items in `m`'s notes are done, as the library says: by their words.
pub fn done_in(s: &App, m: &Meeting, items: &[action_items::Item]) -> Vec<bool> {
    match s.overview.entry(&m.id) {
        Some(entry) => action_items::done(items, &entry.marks),
        None => items.iter().map(|item| item.ticked).collect(),
    }
}

/// The action items in a meeting's notes as the window has them.
pub fn items_of(m: &Meeting) -> Vec<action_items::Item> {
    let names: Vec<&str> = m.others.iter().filter(|n| !n.is_empty()).map(String::as_str).collect();
    action_items::parse(&m.markdown, &names)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library() -> App {
        let mut s = App { meetings: crate::fixtures::library(), ..App::default() };
        s.overview = crate::fixtures::overview(&s.meetings);
        s.people = s.overview.people();
        s
    }

    #[test]
    fn a_tick_on_the_page_is_a_tick_in_the_notes() {
        let mut s = library();
        let open = s.overview.open_count().0;
        s.mark_item("roadmap", 1, "dry-run the migration script on staging", true);
        assert_eq!(s.overview.open_count().0, open - 1);
        let m = s.meeting("roadmap").unwrap();
        assert_eq!(done_in(&s, m, &items_of(m)), [false, true, false]);
        // The notes written again, reordered: the tick stays with its words.
        let m = s.meeting_mut("roadmap").unwrap();
        m.markdown =
            "## Action items\n- Marcus Feld: dry-run the migration script on staging\n- Priya: confirm\n".into();
        let m = s.meeting("roadmap").unwrap();
        assert_eq!(done_in(&s, m, &items_of(m)), [true, false]);
        assert!(s.open_items_markdown().starts_with("## Q1 roadmap review"));
    }

    #[test]
    fn renaming_someone_reaches_their_meetings_and_follows_them_to_their_new_page() {
        let mut s = library();
        s.show_view(View::Person("dana".into()));
        s.person_rename = Some(PersonRename { key: "dana".into(), edit: TextEdit::new("Dana K."), confirming: true });
        s.confirm_person_rename();
        assert_eq!(s.view, View::Person("dana k".into()));
        let dana = s.person("dana k").unwrap();
        assert_eq!(dana.meetings.len(), 2);
        assert_eq!(s.meeting("dana").unwrap().others, ["Dana K."]);
        assert!(s.meeting("dana").unwrap().names_changed);
        assert_eq!(s.overview.open_items_of(dana).len(), 2);
    }
}
