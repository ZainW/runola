//! Action items and people across the whole library, for the window. The library is read on a
//! thread of its own, so a large one never holds up a frame: at launch, whenever meetings
//! change, and every few seconds while one of these pages shows, which only reads again the
//! meetings whose files changed.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use rune::{TextEdit, Tx, Waker};
use runola_core::action_items::{self, Item, key};
use runola_core::overview::{At, Overview, Show};
use runola_core::people::{Changed, Person, Renamed};

use crate::app::{App, Meeting, Stage, View};
use crate::ui::action_items::plural;

/// How often an open page looks for changes made outside the window, in seconds.
const LOOK_EVERY: f64 = 5.0;
/// How long a toast with an Undo button stays, in seconds.
const UNDO_FOR: f64 = 6.0;

enum Job {
    /// Read the library. `force` sends what was read even if nothing changed, because the
    /// window changed something itself and drops anything older.
    Scan {
        root: PathBuf,
        seq: u64,
        force: bool,
    },
    Rename {
        root: PathBuf,
        ids: Vec<String>,
        from: String,
        to: String,
    },
    Restore {
        root: PathBuf,
        to: String,
        changed: Vec<Changed>,
    },
}

/// News from the thread reading the library.
pub enum News {
    /// The library as read for request `seq` (and every one before it).
    Scanned {
        overview: Overview,
        seq: u64,
    },
    Failed(String),
    Renamed {
        to: String,
        done: Renamed,
        undoing: bool,
    },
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
                    // Asked several times while busy, it reads once, for the latest request.
                    let (mut scan, mut seq, mut force) = (None, 0, false);
                    for job in std::iter::once(job).chain(inbox.try_iter()) {
                        match job {
                            Job::Scan { root, seq: asked, force: forced } => {
                                (scan, seq, force) = (Some(root), seq.max(asked), force || forced);
                            }
                            Job::Rename { root, ids, from, to } => {
                                let done = runola_core::people::rename(&root, &ids, &from, &to);
                                let _ = tell.send(News::Renamed { to, done, undoing: false });
                                (scan, force) = (Some(root), true);
                            }
                            Job::Restore { root, to, changed } => {
                                let done = runola_core::people::restore(&root, &to, &changed);
                                let _ = tell.send(News::Renamed { to, done, undoing: true });
                                (scan, force) = (Some(root), true);
                            }
                        }
                    }
                    let Some(root) = scan else { continue };
                    let before = last.as_ref().filter(|(at, _)| *at == root).map(|(_, o)| o);
                    match Overview::scan(&root, before) {
                        // Nothing changed: nothing to tell, nothing to draw again.
                        Ok(overview) if !force && before.is_some_and(|b| b.same_files(&overview)) => continue,
                        Ok(overview) => {
                            let _ = tell.send(News::Scanned { overview: overview.clone(), seq });
                            last = Some((root, overview));
                        }
                        Err(e) => {
                            log::warn!("couldn't read the library for action items: {e:#}");
                            let _ = tell.send(News::Failed(format!("{e:#}")));
                        }
                    }
                    waker();
                }
            })
            .expect("starting the thread that reads the library");
        Indexer { jobs, news }
    }

    fn scan(&self, root: &Path, seq: u64, force: bool) {
        let _ = self.jobs.send(Job::Scan { root: root.to_path_buf(), seq, force });
    }

    fn news(&self) -> Vec<News> {
        self.news.try_iter().collect()
    }
}

/// A person being renamed on their page, and whether the change is waiting to be confirmed.
pub struct PersonRename {
    /// Who is renamed, by [`Person::key`]. A merge offered on the page of the person with the
    /// fuller name renames the other one, into this one.
    pub key: String,
    pub edit: TextEdit,
    pub confirming: bool,
}

/// What the toast's Undo button undoes.
pub enum Undo {
    Tick {
        id: String,
        index: usize,
        owner: Option<String>,
        text: String,
        done: bool,
    },
    Rename {
        to: String,
        changed: Vec<Changed>,
    },
    /// A meeting moved to the trash.
    Trash(Box<crate::app::InTrash>),
}

impl App {
    /// Shows the action items or people instead of a meeting.
    pub fn show_view(&mut self, view: View) {
        self.commit_title();
        let _ = self.finish_editing_notes();
        self.close_player();
        self.release_pages(None);
        self.selected = None;
        self.renaming = None;
        self.came_from = None;
        self.lingering.clear();
        if !matches!((&self.view, &view), (View::Person(a), View::Person(b)) if a == b) {
            self.person_rename = None;
        }
        self.view = view;
        self.rescan(false);
    }

    /// Puts away a page just turned off in Settings: shown, or the one a meeting was opened from
    /// and offers to go back to.
    pub fn leave_page(&mut self, off: impl Fn(&View) -> bool) {
        if self.came_from.as_ref().is_some_and(|(view, _)| off(view)) {
            self.came_from = None;
        }
        if off(&self.view) {
            self.view = View::Meetings;
            self.person_rename = None;
            self.lingering.clear();
        }
    }

    /// Opens a meeting from one of the pages, which its page then offers to go back to, to the
    /// row it was opened from.
    pub fn open_from_page(&mut self, id: &str, row: String) {
        let back = self.view.clone();
        self.select(id);
        self.came_from = Some((back, row));
    }

    /// Goes back to the page the open meeting was opened from.
    pub fn back_to_page(&mut self, tx: &mut Tx) {
        let Some((view, row)) = self.came_from.take() else { return };
        self.show_view(view);
        tx.scroll_into_view(row);
    }

    /// Reads the library again in the background, if there is one. `force` is for after a
    /// change made here, which answers from before it must not undo on screen.
    pub fn rescan(&mut self, force: bool) {
        if let (Some(indexer), Some(engine)) = (&self.indexer, &self.engine) {
            self.scan_seq += 1;
            if force {
                self.fresh_from = self.scan_seq;
            }
            indexer.scan(engine.library_root(), self.scan_seq, force);
            self.scanned_at = self.now;
        }
    }

    /// Lands what the thread reading the library found, and asks it to read again when meetings
    /// changed or a page has shown a while. Returns whether anything changed on screen.
    pub fn poll_overview(&mut self, meetings_changed: bool, tx: &mut Tx) -> bool {
        if self.indexer.is_none() {
            return false;
        }
        let changed = self.land_news();
        // Hidden in the tray, the pages can wait to be shown.
        let looking = self.view != View::Meetings && crate::desktop::window_showing();
        if meetings_changed || (looking && self.now - self.scanned_at >= LOOK_EVERY) {
            self.rescan(false);
        }
        if looking {
            tx.wake_at(self.scanned_at + LOOK_EVERY);
        }
        changed
    }

    /// Lands what the indexer has said since it was last asked. Returns whether it said anything.
    fn land_news(&mut self) -> bool {
        let news = self.indexer.as_ref().map(Indexer::news).unwrap_or_default();
        let any = !news.is_empty();
        for news in news {
            self.land(news);
        }
        any
    }

    fn land(&mut self, news: News) {
        match news {
            // Read before a change made here landed: the next answer has it.
            News::Scanned { seq, .. } if seq < self.fresh_from => {}
            News::Scanned { overview, .. } => {
                self.overview = overview;
                (self.indexed, self.overview_problem) = (true, None);
                self.people = self.overview.people();
            }
            News::Failed(why) => (self.indexed, self.overview_problem) = (true, Some(why)),
            News::Renamed { to, done, undoing } => self.renamed(&to, done, undoing),
        }
    }

    /// Ticks an action item off, or back on: the one at `index` in the meeting's notes, for
    /// `owner`, saying `text`, which finds it if the notes have changed since. Offers to undo.
    pub fn mark_item(&mut self, id: &str, index: usize, owner: Option<&str>, text: &str, done: bool) {
        if !self.mark_quietly(id, index, owner, text, done) {
            return;
        }
        if self.view != View::Meetings {
            // Ticked twice, it is back as it was, and no longer out of place.
            let words = (id.to_string(), key(&format!("{} {text}", owner.unwrap_or_default())));
            match self.lingering.iter().position(|w| *w == words) {
                Some(at) => drop(self.lingering.remove(at)),
                None => self.lingering.push(words),
            }
        }
        self.say_undoably(
            if done { "Marked done" } else { "Marked not done" },
            Undo::Tick { id: id.into(), index, owner: owner.map(str::to_string), text: text.into(), done: !done },
        );
    }

    /// [`Self::mark_item`] without the toast. Returns whether it was saved.
    fn mark_quietly(&mut self, id: &str, index: usize, owner: Option<&str>, text: &str, done: bool) -> bool {
        if let Some(Err(e)) = self.engine.as_ref().map(|engine| engine.mark_action_item(id, index, owner, text, done)) {
            self.say(format!("Couldn’t save that: {e:#}"));
            return false;
        }
        // Shown at once; the next read of the library agrees.
        if let Some(entry) = self.overview.entry_mut(id)
            && let Some(at) = action_items::find(&entry.items, index, owner, text)
        {
            entry.mark(at, done);
        }
        self.invalidate_search();
        self.rescan(true);
        true
    }

    /// Whether an item was ticked or unticked on this page since it opened.
    pub fn lingers(&self, at: At) -> bool {
        let entry = &self.overview.entries[at.entry];
        if !self.lingering.iter().any(|(id, _)| *id == entry.id) {
            return false;
        }
        let item = &entry.items[at.item];
        let words = key(&format!("{} {}", item.owner.as_deref().unwrap_or_default(), item.text));
        self.lingering.iter().any(|(id, w)| *id == entry.id && *w == words)
    }

    /// The items a page shows: those `show` asks for, with the ones ticked or unticked since it
    /// opened kept where they were.
    pub fn shown_items(&self, show: Show, all: Vec<At>) -> Vec<At> {
        let shown_done = |at: &At| self.overview.entries[at.entry].is_done(at.item) != self.lingers(*at);
        let mut found: Vec<At> = all
            .into_iter()
            .filter(|at| match show {
                Show::Open => !shown_done(at),
                Show::Done => shown_done(at),
                Show::All => true,
            })
            .collect();
        // The overview already gives us this order until a tick has to stay in place.
        if !self.lingering.is_empty() {
            found.sort_by_key(|at| (shown_done(at), at.entry, at.item));
        }
        found
    }

    /// Shows `message` with an Undo button for `undo`.
    pub fn say_undoably(&mut self, message: &str, undo: Undo) {
        self.say(message);
        self.toast = Some((message.to_string(), self.now + UNDO_FOR));
        self.undo = Some(undo);
    }

    /// Undoes what the toast offers to.
    pub fn undo(&mut self) {
        let Some(undo) = self.undo.take() else { return };
        (self.toast, self.toast_held) = (None, false);
        match undo {
            Undo::Tick { id, index, owner, text, done } => {
                self.mark_quietly(&id, index, owner.as_deref(), &text, done);
            }
            Undo::Trash(meeting) => self.untrash(*meeting),
            Undo::Rename { to, changed } => {
                let back = changed.iter().flat_map(|c| &c.voices).map(|(_, old)| old.clone()).next();
                self.patch_names(&changed, |_, name, old| (key(name) == key(&to)).then(|| old.to_string()));
                match (&self.indexer, &self.engine) {
                    (Some(indexer), Some(engine)) => {
                        let root = engine.library_root().to_path_buf();
                        let _ = indexer.jobs.send(Job::Restore { root, to, changed });
                        self.scan_seq += 1;
                        self.fresh_from = self.scan_seq;
                    }
                    _ => self.renamed(&to, Renamed { changed, failed: Vec::new() }, true),
                }
                if let (Some(back), View::Person(_)) = (back, &self.view) {
                    self.view = View::Person(key(&back));
                }
            }
        }
    }

    /// The person a page is about.
    pub fn person(&self, key: &str) -> Option<&Person> {
        self.people.iter().find(|p| p.key == key)
    }

    /// The meetings a person's rename would change, and how many are left out because they are
    /// being recorded or written up.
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

    /// Renames the person being renamed in every meeting they were in. The pages show the new
    /// name at once; the meetings on disk follow on the indexer's thread.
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
        let from = key(&person.name);
        // Which voices a rename reaches, as far as the window knows, to show it at once.
        let reached: Vec<Changed> = ids
            .iter()
            .filter_map(|id| self.overview.entry(id))
            .map(|entry| Changed {
                id: entry.id.clone(),
                voices: entry
                    .speakers
                    .iter()
                    .filter(|(speaker, name)| *speaker != runola_core::stt::YOU && key(name) == from)
                    .map(|(speaker, name)| (speaker.clone(), name.clone()))
                    .collect(),
                predates: true,
            })
            .collect();
        self.patch_names(&reached, |_, _, _| Some(to.clone()));
        match (&self.indexer, &self.engine) {
            (Some(indexer), Some(engine)) => {
                let job = Job::Rename {
                    root: engine.library_root().to_path_buf(),
                    ids,
                    from: person.name.clone(),
                    to: to.clone(),
                };
                let _ = indexer.jobs.send(job);
                self.scan_seq += 1;
                self.fresh_from = self.scan_seq;
            }
            _ => self.renamed(&to, Renamed { changed: reached, failed: Vec::new() }, false),
        }
        self.view = View::Person(key(&to));
    }

    /// Gives the voices in `changed` the names `name(speaker, now, before)` says, in the pages
    /// and the meetings the window holds, ahead of the files.
    fn patch_names(&mut self, changed: &[Changed], name: impl Fn(&str, &str, &str) -> Option<String>) {
        for meeting in changed {
            for (speaker, before) in &meeting.voices {
                if let Some(entry) = self.overview.entry_mut(&meeting.id)
                    && let Some(now) = entry.speakers.get_mut(speaker)
                    && let Some(new) = name(speaker, now, before)
                {
                    *now = new;
                }
                if let Some(m) = self.meeting_mut(&meeting.id)
                    && let Some(now) = m.speakers.get(speaker).cloned()
                    && let Some(new) = name(speaker, &now, before)
                {
                    if let crate::app::Voice::Other(i) = crate::app::Voice::of(speaker)
                        && let Some(slot) = m.others.get_mut(i)
                    {
                        *slot = new.clone();
                    }
                    m.speakers.insert(speaker.clone(), new);
                }
            }
        }
        self.people = self.overview.people();
    }

    /// Shows a rename across meetings as done: the meetings it changed, read again, and a toast
    /// that offers to undo it.
    fn renamed(&mut self, to: &str, done: Renamed, undoing: bool) {
        for changed in &done.changed {
            let id = &changed.id;
            let reload = self.meeting(id).is_some_and(|m| m.loaded && !m.working());
            let fresh = self.engine.as_ref().filter(|_| reload).and_then(|engine| engine.reload(id).ok());
            if let Some(m) = self.meeting_mut(id) {
                match fresh {
                    Some(fresh) => {
                        let (day, when, unread) = (m.day, m.when.clone(), m.unread);
                        *m = Meeting { day, when, unread, ..fresh };
                    }
                    None => m.names_changed = changed.predates && m.stage == Stage::Done,
                }
            }
            if self.selected.as_deref() == Some(id.as_str()) {
                self.renaming = None;
            }
        }
        self.invalidate_search();
        let count = plural(done.changed.len(), "meeting");
        let line = match (done.changed.len(), done.failed.first(), undoing) {
            (0, Some((_, why)), _) => format!("Couldn’t rename: {why}"),
            (_, Some((_, why)), _) => {
                format!("Renamed in {count}, but not in {}: {why}", plural(done.failed.len(), "meeting"))
            }
            (_, None, true) => format!("Names put back in {count}"),
            (_, None, false) => {
                let undo = Undo::Rename { to: to.to_string(), changed: done.changed };
                return self.say_undoably(&format!("Now {to} in {count}"), undo);
            }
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
pub fn done_in(s: &App, m: &Meeting, items: &[Item]) -> Vec<bool> {
    match s.overview.entry(&m.id) {
        Some(entry) => action_items::done(items, &entry.marks),
        None => items.iter().map(|item| item.ticked).collect(),
    }
}

/// The action items in a meeting's notes and where their sections are, read with the names its
/// voices have, as [`runola_core::store::Meeting::named`] reads them on disk.
pub fn items_of(m: &Meeting) -> action_items::Found {
    let names: Vec<&str> = m.speakers.values().map(String::as_str).collect();
    action_items::read(&m.markdown, &names)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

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
        s.mark_item("roadmap", 1, Some("Marcus"), "dry-run the migration script on staging", true);
        assert_eq!(s.overview.open_count().0, open - 1);
        let m = s.meeting("roadmap").unwrap();
        assert_eq!(done_in(&s, m, &items_of(m).items), [false, true, false]);
        // The notes written again, reordered: the tick stays with its words.
        let m = s.meeting_mut("roadmap").unwrap();
        m.markdown =
            "## Action items\n- Marcus Feld: dry-run the migration script on staging\n- Priya: confirm\n".into();
        let m = s.meeting("roadmap").unwrap();
        assert_eq!(done_in(&s, m, &items_of(m).items), [true, false]);
        assert!(s.open_items_markdown().starts_with("## Q1 roadmap review"));
        // Undo puts it back.
        assert!(s.undo.is_some());
        s.undo();
        assert_eq!(s.overview.open_count().0, open);
    }

    #[test]
    fn a_ticked_item_stays_in_place_on_the_page_until_it_changes() {
        let mut s = library();
        s.show_view(View::ActionItems);
        let before = s.shown_items(Show::Open, s.overview.items(Show::All, false));
        let first = before[0];
        let item = s.overview.entries[first.entry].items[first.item].clone();
        let id = s.overview.entries[first.entry].id.clone();
        s.mark_item(&id, first.item, item.owner.as_deref(), &item.text, true);
        assert_eq!(s.shown_items(Show::Open, s.overview.items(Show::All, false)), before);
        // Ticked again straight away, it is still there, open.
        s.mark_item(&id, first.item, item.owner.as_deref(), &item.text, false);
        assert_eq!(s.shown_items(Show::Open, s.overview.items(Show::All, false)), before);
        s.mark_item(&id, first.item, item.owner.as_deref(), &item.text, true);
        s.show_view(View::ActionItems);
        assert_eq!(s.shown_items(Show::Open, s.overview.items(Show::All, false)), before[1..]);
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
        s.undo();
        assert_eq!(s.meeting("dana").unwrap().others, ["Dana"]);
        assert_eq!(s.view, View::Person("dana".into()));
    }

    #[test]
    fn answers_read_before_a_change_made_here_are_dropped() {
        let mut s = library();
        let stale = s.overview.clone();
        s.mark_item("roadmap", 0, Some("Priya"), "confirm the $12 margin with finance by Thursday", true);
        s.fresh_from = 5;
        s.land(News::Scanned { overview: stale.clone(), seq: 4 });
        assert!(s.overview.entry("roadmap").unwrap().is_done(0), "the tick stays");
        s.land(News::Scanned { overview: stale, seq: 5 });
        assert!(!s.overview.entry("roadmap").unwrap().is_done(0), "a later answer is believed");
        s.land(News::Failed("no such folder".into()));
        assert!(s.indexed && s.overview_problem.is_some());
    }

    /// Lands the indexer's news until `done` says it has what it waited for.
    fn wait(s: &mut App, done: impl Fn(&App) -> bool) {
        let until = Instant::now() + Duration::from_secs(10);
        while !done(s) {
            assert!(Instant::now() < until, "the indexer never answered");
            s.land_news();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn on_a_real_library_a_rename_shows_at_once_lands_on_disk_and_undoes() {
        let dir = tempfile::tempdir().unwrap();
        let library = runola_core::store::Library::open(dir.path()).unwrap();
        for day in [1, 2] {
            let at = format!("2026-11-{day:02}T10:00:00+00:00[UTC]").parse().unwrap();
            let mut m = library.create("Sync", at).unwrap();
            m.rename_speaker("s1", "Dana").unwrap();
            m.rename_speaker("you", "Zain").unwrap();
            m.set_enhanced("## Action items\n- Zain to send the deck\n- Dana: book it\n", "test").unwrap();
        }
        let engine = crate::engine::Engine::on_library(library.clone(), Arc::new(|| {}));
        let mut s = App { meetings: engine.meetings().unwrap(), engine: Some(engine), ..App::default() };
        s.indexer = Some(Indexer::start(Arc::new(|| {})));
        s.rescan(false);
        wait(&mut s, |s| s.indexed);
        assert!(s.overview_problem.is_none());

        // The notes name your own voice; the window reads them with that name, as the disk does.
        let id = s.meetings[0].id.clone();
        s.select(&id);
        let found = items_of(s.meeting(&id).unwrap());
        assert_eq!(found.items[0].owner.as_deref(), Some("Zain"));
        s.mark_item(&id, 0, Some("Zain"), "send the deck", true);
        assert!(!s.toast.as_ref().unwrap().0.starts_with("Couldn’t"), "{:?}", s.toast);
        assert_eq!(s.overview.open_count(), (3, 1));

        s.show_view(View::Person("dana".into()));
        s.person_rename = Some(PersonRename { key: "dana".into(), edit: TextEdit::new("Dana Kim"), confirming: true });
        s.confirm_person_rename();
        assert!(s.person("dana kim").is_some(), "the new name shows before the files change");
        wait(&mut s, |s| s.toast.as_ref().is_some_and(|(said, _)| said.starts_with("Now")));
        assert!(matches!(s.undo, Some(Undo::Rename { .. })));
        let names = |library: &runola_core::store::Library| -> Vec<String> {
            library.meetings().unwrap().iter().map(|m| m.meta.speakers["s1"].clone()).collect()
        };
        assert_eq!(names(&library), ["Dana Kim", "Dana Kim"]);
        assert_eq!(s.toast.as_ref().unwrap().0, "Now Dana Kim in 2 meetings");
        assert!(s.person("dana kim").is_some_and(|p| p.meetings.len() == 2));

        s.undo();
        wait(&mut s, |s| s.toast.as_ref().is_some_and(|(said, _)| said.starts_with("Names put back")));
        assert_eq!(names(&library), ["Dana", "Dana"]);
        assert_eq!(s.view, View::Person("dana".into()));
        wait(&mut s, |s| s.person("dana").is_some());

        // Nothing changed since: asking again tells nothing.
        let settled = Instant::now() + Duration::from_millis(300);
        wait(&mut s, |_| Instant::now() > settled);
        s.rescan(false);
        std::thread::sleep(Duration::from_millis(300));
        assert!(!s.land_news(), "an unchanged library sends no news");
    }

    #[test]
    fn a_library_that_cannot_be_read_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let library = runola_core::store::Library::open(dir.path().join("lib")).unwrap();
        let engine = crate::engine::Engine::on_library(library, Arc::new(|| {}));
        let mut s = App { engine: Some(engine), ..App::default() };
        s.indexer = Some(Indexer::start(Arc::new(|| {})));
        std::fs::remove_dir(dir.path().join("lib")).unwrap();
        s.rescan(false);
        wait(&mut s, |s| s.indexed);
        assert!(s.overview_problem.as_deref().is_some_and(|why| why.contains("lib")));
    }
}
