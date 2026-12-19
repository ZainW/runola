//! The window sends only meeting locations and queries here. Reading and matching never
//! touch the window's meeting details, apart from preparing the one the filter can open.

use std::collections::{HashMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use rune::Waker;
use runola_core::jobs::Cancel;
use runola_core::search::{Index, Needle, Place, Snippet};

use crate::app::{Match, Meeting, Turn, Voice, people_label};

pub const PER_MEETING: usize = 3;
const MOST_FOUND: usize = 30;
const CACHE_BYTES: usize = 24 * 1024 * 1024;
const CACHE_MEETINGS: usize = 128;
const BATCH: usize = 64;
const HISTORY_BYTES: usize = 1024 * 1024;
const HISTORY_QUERIES: usize = 24;

pub const STOPPED: &str = "Search stopped working. Try again.";

#[derive(Clone, Copy)]
pub enum Surface {
    Sidebar,
    Palette,
}

impl Surface {
    fn slot(self) -> usize {
        match self {
            Self::Sidebar => 0,
            Self::Palette => 1,
        }
    }

    fn limits(self) -> (usize, usize) {
        match self {
            Self::Sidebar => (1, usize::MAX),
            Self::Palette => (PER_MEETING, MOST_FOUND),
        }
    }
}

pub struct Entry {
    pub id: String,
    pub title: String,
    pub dir: PathBuf,
}

#[derive(Clone, Default)]
pub struct Results {
    pub hits: Vec<(String, Match)>,
}

pub struct Pending<T = Results> {
    pub text: String,
    cancel: Cancel,
    result: Receiver<T>,
}

#[derive(Debug)]
pub struct Interrupted;

impl<T> Pending<T> {
    pub fn take(&self) -> Option<Result<T, Interrupted>> {
        match self.result.try_recv() {
            Ok(results) => Some(Ok(results)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(Interrupted)),
        }
    }
}

impl<T> Drop for Pending<T> {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

struct Query {
    entries: Arc<[Entry]>,
    text: String,
    surface: Surface,
    cancel: Cancel,
    reply: Sender<Results>,
}

enum Work {
    Search(Query),
    Details { dir: PathBuf, cancel: Cancel, reply: Sender<Option<Meeting>> },
}

impl Work {
    fn surface(&self) -> Surface {
        match self {
            Self::Search(query) => query.surface,
            Self::Details { .. } => Surface::Sidebar,
        }
    }

    fn cancel(&self) -> &Cancel {
        match self {
            Self::Search(query) => &query.cancel,
            Self::Details { cancel, .. } => cancel,
        }
    }
}

#[derive(Default)]
struct Queue {
    queries: [Option<Work>; 2],
    next: usize,
    clear: bool,
    stopped: bool,
    #[cfg(test)]
    fail_next: bool,
}

impl Queue {
    fn replace(&mut self, work: Work) {
        let slot = work.surface().slot();
        if let Some(old) = self.queries[slot].replace(work) {
            old.cancel().cancel();
        }
    }

    fn pop(&mut self) -> Option<Work> {
        for slot in [self.next, 1 - self.next] {
            if let Some(query) = self.queries[slot].take() {
                self.next = 1 - slot;
                return Some(query);
            }
        }
        None
    }
}

#[derive(Default)]
struct Inbox {
    queue: Mutex<Queue>,
    available: Condvar,
}

impl Inbox {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn stop(&self) {
        let mut queue = self.lock();
        queue.stopped = true;
        queue.queries = Default::default();
        self.available.notify_one();
    }

    fn run(&self, wake: &Waker) {
        let mut cache = Cache::default();
        let mut previous: [History; 2] = Default::default();
        let pool = Pool::start();
        loop {
            let mut queue = self
                .available
                .wait_while(self.lock(), |q| !q.stopped && !q.clear && q.queries.iter().all(Option::is_none))
                .unwrap_or_else(|e| e.into_inner());
            if queue.stopped {
                break;
            }
            let clear = std::mem::take(&mut queue.clear);
            let query = queue.pop();
            #[cfg(test)]
            let fail = query.is_some() && std::mem::take(&mut queue.fail_next);
            drop(queue);
            if clear {
                cache = Cache::default();
                previous = Default::default();
            }
            let Some(query) = query else { continue };
            let result = catch_unwind(AssertUnwindSafe(|| {
                #[cfg(test)]
                assert!(!fail, "search worker failed in the test");
                if query.cancel().is_cancelled() {
                    return;
                }
                match &query {
                    Work::Search(query) => {
                        let results = cache.search(&pool, query, &mut previous[query.surface.slot()]);
                        if !query.cancel.is_cancelled() && query.reply.send(results).is_ok() {
                            wake();
                        }
                    }
                    Work::Details { dir, cancel, reply } => {
                        let details = crate::engine::search_details(dir);
                        if !cancel.is_cancelled() && reply.send(details).is_ok() {
                            wake();
                        }
                    }
                }
            }));
            if result.is_err() {
                query.cancel().cancel();
                self.stop();
                drop(query);
                wake();
                break;
            }
        }
    }
}

pub struct Worker(Arc<Inbox>);

impl Worker {
    #[cfg(test)]
    pub fn held() -> Self {
        Self(Arc::new(Inbox::default()))
    }

    #[cfg(test)]
    pub fn answer_sidebar(&self, results: Results) {
        let Some(Work::Search(query)) = self.0.lock().pop() else { panic!("the sidebar requested results") };
        assert!(matches!(query.surface, Surface::Sidebar));
        assert!(query.reply.send(results).is_ok());
    }

    #[cfg(test)]
    pub fn answer_details(&self, meeting: Meeting) {
        let Some(Work::Details { reply, .. }) = self.0.lock().pop() else { panic!("the sidebar requested details") };
        assert!(reply.send(Some(meeting)).is_ok());
    }

    pub fn start(wake: Waker) -> Self {
        let inbox = Arc::new(Inbox::default());
        let work = inbox.clone();
        std::thread::spawn(move || {
            if catch_unwind(AssertUnwindSafe(|| work.run(&wake))).is_err() {
                work.stop();
                wake();
            }
        });
        Self(inbox)
    }

    pub fn alive(&self) -> bool {
        !self.0.lock().stopped
    }

    pub fn request(&self, entries: Arc<[Entry]>, text: String, surface: Surface) -> Pending {
        let (reply, result) = channel();
        let cancel = Cancel::default();
        self.send(Work::Search(Query { entries, text: text.clone(), surface, cancel: cancel.clone(), reply }));
        Pending { text, cancel, result }
    }

    pub fn details(&self, dir: PathBuf, text: String) -> Pending<Option<Meeting>> {
        let (reply, result) = channel();
        let cancel = Cancel::default();
        self.send(Work::Details { dir, cancel: cancel.clone(), reply });
        Pending { text, cancel, result }
    }

    fn send(&self, work: Work) {
        let mut queue = self.0.lock();
        if !queue.stopped {
            queue.replace(work);
            self.0.available.notify_one();
        }
    }

    pub fn clear(&self) {
        let mut queue = self.0.lock();
        queue.queries = Default::default();
        queue.clear = true;
        self.0.available.notify_one();
    }

    #[cfg(test)]
    pub fn fail_next(&self) {
        self.0.lock().fail_next = true;
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.0.stop();
    }
}

struct Texts {
    notes: String,
    markdown: String,
    turns: Vec<Turn>,
    speakers: std::collections::BTreeMap<String, String>,
    index: Index,
    bytes: usize,
    people: People,
}

/// What the sidebar needs from a transcript after its text has left the cache.
#[derive(Clone, Copy)]
struct People {
    has_you: bool,
    others: usize,
}

impl People {
    fn named_pair(self) -> bool {
        self.has_you && self.others == 1
    }

    fn label(self, first: Option<&str>) -> String {
        people_label(self.has_you, self.others, first)
    }
}

impl Texts {
    fn read(dir: &Path, needle: Option<&Needle>) -> anyhow::Result<Option<Self>> {
        let Some(text) = runola_core::search::read_for_search(dir, needle) else {
            return Ok(None);
        };
        let runola_core::search::SearchTexts { notes, enhanced: markdown, transcript, .. } = text;
        let on_disk = runola_core::store::Meeting::load(dir.to_path_buf())?;
        let (mut has_you, mut others) = (false, 0);
        let turns: Vec<_> = transcript
            .into_iter()
            .flat_map(|transcript| transcript.segments)
            .map(|s| {
                let voice = Voice::of(&s.speaker);
                has_you |= s.speaker == runola_core::stt::YOU;
                if let Voice::Other(i) = voice {
                    others = others.max(i + 1);
                }
                Turn { at: (s.start_ms / 1000) as u32, voice, text: s.text }
            })
            .collect();
        let index = index(&notes, &markdown, &turns);
        let speakers = on_disk.meta.speakers;
        let bytes = notes.capacity()
            + markdown.capacity()
            + turns.capacity() * std::mem::size_of::<Turn>()
            + turns.iter().map(|turn| turn.text.capacity()).sum::<usize>()
            + speakers.iter().map(|(id, name)| id.capacity() + name.capacity()).sum::<usize>()
            + index.capacity();
        Ok(Some(Self { notes, markdown, turns, speakers, index, bytes, people: People { has_you, others } }))
    }

    fn people(&self) -> String {
        self.people.label(self.speakers.get("s1").map(String::as_str))
    }

    fn find(&self, title: &str, needle: &Needle, limit: usize) -> Vec<Match> {
        let name = |voice: Voice| match voice {
            Voice::You => "Me".to_string(),
            Voice::Other(i) => self
                .speakers
                .get(&voice.id())
                .filter(|name| !name.is_empty())
                .cloned()
                .unwrap_or_else(|| format!("Speaker {}", i + 1)),
        };
        Content { index: &self.index, notes: &self.notes, markdown: &self.markdown, turns: &self.turns }
            .find(title, needle, limit, name)
    }
}

#[derive(Default)]
struct Cache {
    files: HashMap<PathBuf, Arc<Texts>>,
    oldest: VecDeque<PathBuf>,
    bytes: usize,
    people: Vec<Option<People>>,
}

impl Cache {
    fn insert(&mut self, path: PathBuf, texts: Texts) {
        if texts.bytes > CACHE_BYTES {
            return;
        }
        while self.bytes + texts.bytes > CACHE_BYTES || self.files.len() == CACHE_MEETINGS {
            let oldest = self.oldest.pop_front().expect("a cache at its limit has an oldest entry");
            self.bytes -= self.files.remove(&oldest).expect("the oldest entry is cached").bytes;
        }
        self.bytes += texts.bytes;
        self.oldest.push_back(path.clone());
        self.files.insert(path, Arc::new(texts));
    }

    fn search(&mut self, pool: &Pool, query: &Query, previous: &mut History) -> Results {
        if let Some(results) = previous.exact(&query.text) {
            return results.clone();
        }
        let (per_meeting, total) = query.surface.limits();
        let needle = Arc::new(Needle::new(&query.text));
        let entries = &query.entries;
        self.people.resize(entries.len(), None);
        let candidates = previous.candidates(&query.text, entries.len());
        let continuing =
            previous.recent.back().filter(|(prior, _, _)| per_meeting == 1 && query.text.starts_with(&prior.text));
        let mut earlier = continuing.into_iter().flat_map(|(_, result, _)| &result.hits).peekable();
        let mut results = Results::default();
        let mut matched = Vec::new();
        let mut scanned = 0;
        for batch in candidates.chunks(BATCH) {
            if query.cancel.is_cancelled() || results.hits.len() >= total {
                break;
            }
            let mut replies = Vec::new();
            for part in batch.chunks(batch.len().div_ceil(pool.0.len())) {
                let work: Vec<_> = part
                    .iter()
                    .map(|&at| {
                        let entry = &entries[at];
                        let same = earlier.next_if(|(id, _)| *id == entry.id).and_then(|(_, hit)| {
                            let snippet = hit.snippet.as_ref()?.extended(&needle.text)?;
                            Some(Match { snippet: Some(snippet), ..hit.clone() })
                        });
                        (at, self.files.get(&entry.dir).cloned(), self.people[at], same)
                    })
                    .collect();
                let (entries, needle, cancel) = (entries.clone(), needle.clone(), query.cancel.clone());
                replies.push(pool.send(replies.len(), move || {
                    work.into_iter()
                        .take_while(|_| !cancel.is_cancelled())
                        .map(|(at, cached, people, same)| {
                            if let Some(hit) = same {
                                return (at, (vec![hit], true, None));
                            }
                            (at, search_entry(&entries[at], &needle, per_meeting, cached.as_deref(), people))
                        })
                        .collect::<Vec<_>>()
                }));
            }
            for (at, (hits, possible, read)) in replies.into_iter().flat_map(Pool::receive) {
                let entry = &entries[at];
                if let Some(read) = read {
                    self.people[at] = Some(read.people);
                    self.insert(entry.dir.clone(), read);
                }
                if possible {
                    matched.push(at);
                }
                results.hits.extend(hits.into_iter().take(total - results.hits.len()).map(|m| (entry.id.clone(), m)));
                scanned = at + 1;
            }
        }
        if !query.cancel.is_cancelled() {
            let examined = if candidates.last().is_none_or(|&last| last < scanned) { entries.len() } else { scanned };
            previous.remember(Prior { text: query.text.clone(), examined, matched }, &results);
        }
        results
    }
}

/// The palette can stop once its rows are full. Positions it never examined must still be
/// searched next time, even when some of the earlier positions can be ruled out.
#[derive(Default)]
struct Prior {
    text: String,
    examined: usize,
    matched: Vec<usize>,
}

impl Prior {
    fn count(&self, len: usize) -> usize {
        self.matched.len() + len - self.examined
    }
}

/// Repeated text (including backspacing to something already typed) needs no file reads.
/// Keep the result history under a separate, small budget from the searchable text cache.
#[derive(Default)]
struct History {
    last: Prior,
    recent: VecDeque<(Prior, Results, usize)>,
    bytes: usize,
}

impl History {
    fn exact(&self, text: &str) -> Option<&Results> {
        self.recent.iter().rev().find(|(prior, _, _)| prior.text == text).map(|(_, result, _)| result)
    }

    fn candidates(&self, text: &str, len: usize) -> Vec<usize> {
        let narrowest = std::iter::once(&self.last)
            .chain(self.recent.iter().map(|(prior, _, _)| prior))
            .filter(|prior| !prior.text.is_empty() && text.contains(&prior.text))
            .min_by_key(|prior| prior.count(len));
        match narrowest {
            Some(prior) => prior.matched.iter().copied().chain(prior.examined..len).collect(),
            None => (0..len).collect(),
        }
    }

    fn remember(&mut self, prior: Prior, results: &Results) {
        let bytes = prior.text.capacity()
            + prior.matched.capacity() * std::mem::size_of::<usize>()
            + results.hits.capacity() * std::mem::size_of::<(String, Match)>()
            + results
                .hits
                .iter()
                .map(|(id, hit)| {
                    id.capacity()
                        + hit.snippet.as_ref().map_or(0, |s| s.text.capacity())
                        + hit.people.as_ref().map_or(0, String::capacity)
                })
                .sum::<usize>();
        self.last = Prior::default();
        if bytes > HISTORY_BYTES {
            // Large result sets still narrow the next query; don't hold their snippets.
            self.last = prior;
            return;
        }
        while self.bytes + bytes > HISTORY_BYTES || self.recent.len() == HISTORY_QUERIES {
            let (_, _, removed) = self.recent.pop_front().expect("the history budget is occupied");
            self.bytes -= removed;
        }
        self.recent.push_back((prior, results.clone(), bytes));
        self.bytes += bytes;
    }
}

type Task = Box<dyn FnOnce() + Send>;
type TaskResult<T> = std::thread::Result<T>;

struct Pool(Vec<Sender<Task>>);

impl Pool {
    fn start() -> Self {
        let n = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
        Self(
            (0..n)
                .map(|_| {
                    let (tx, rx) = channel::<Task>();
                    std::thread::spawn(move || {
                        while let Ok(task) = rx.recv() {
                            task();
                        }
                    });
                    tx
                })
                .collect(),
        )
    }

    fn send<T: Send + 'static>(
        &self,
        lane: usize,
        task: impl FnOnce() -> T + Send + 'static,
    ) -> Receiver<TaskResult<T>> {
        let (tx, rx) = channel();
        let _ = self.0[lane].send(Box::new(move || {
            let _ = tx.send(catch_unwind(AssertUnwindSafe(task)));
        }));
        rx
    }

    fn receive<T>(reply: Receiver<TaskResult<T>>) -> T {
        match reply.recv().expect("a search helper stopped") {
            Ok(result) => result,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }
}

fn search_entry(
    entry: &Entry,
    needle: &Needle,
    limit: usize,
    cached: Option<&Texts>,
    people: Option<People>,
) -> (Vec<Match>, bool, Option<Texts>) {
    let title = title_matches(&entry.title, needle);
    if limit == 1
        && cached.is_none()
        && let Some(people) = people
        && let Some(mut hits) = sidebar_without_transcript(entry, needle, title)
    {
        if let Some(hit) = hits.first_mut() {
            let name = people
                .named_pair()
                .then(|| runola_core::store::Meeting::load(entry.dir.clone()).ok())
                .flatten()
                .and_then(|m| m.meta.speakers.get("s1").cloned());
            hit.people = Some(people.label(name.as_deref()));
        }
        return (hits, true, None);
    }
    let read_for = (!(limit == 1 && title)).then_some(needle);
    let read = cached.is_none().then(|| Texts::read(&entry.dir, read_for).ok().flatten()).flatten();
    let texts = cached.or(read.as_ref());
    let mut hits = texts.map_or_else(
        || title_match(&entry.title, needle).into_iter().collect(),
        |texts| texts.find(&entry.title, needle, limit),
    );
    if let Some(hit) = hits.first_mut().filter(|_| limit == 1) {
        hit.people = texts.map(Texts::people);
    }
    // A match in markup can have no visible snippet. Keep its meeting eligible because a
    // longer query can instead match a different source that does have a snippet.
    let possible = title || texts.is_some_and(|text| text.index.find(needle).is_some());
    (hits, possible, read)
}

/// A title or notes match outranks every turn. An indexed notes match can lack a snippet,
/// and in that case the sidebar's first-source rule still doesn't move on to the transcript.
fn sidebar_without_transcript(entry: &Entry, needle: &Needle, title: bool) -> Option<Vec<Match>> {
    if title {
        return Some(title_match(&entry.title, needle).into_iter().collect());
    }
    let [notes, markdown] = runola_core::search::notes_for_search(&entry.dir);
    let index = index(&notes, &markdown, &[]);
    index.find(needle)?;
    Some(Content { index: &index, notes: &notes, markdown: &markdown, turns: &[] }.find(
        &entry.title,
        needle,
        1,
        |_| unreachable!("no transcript was read"),
    ))
}

/// Headless scenes have their meeting text in memory and replay on a simulated clock.
pub fn in_fixtures(meetings: &[Meeting], needle: &Needle, surface: Surface) -> Results {
    let (per_meeting, total) = surface.limits();
    let mut results = Results::default();
    for meeting in meetings {
        let index = index(&meeting.notes, &meeting.markdown, &meeting.transcript);
        let text =
            Content { index: &index, notes: &meeting.notes, markdown: &meeting.markdown, turns: &meeting.transcript };
        let hits = text.find(&meeting.title, needle, per_meeting, |voice| meeting.voice_name(voice));
        results.hits.extend(hits.into_iter().take(total - results.hits.len()).map(|m| (meeting.id.clone(), m)));
        if results.hits.len() >= total {
            break;
        }
    }
    results
}

fn index(notes: &str, markdown: &str, turns: &[Turn]) -> Index {
    Index::new([notes, markdown].into_iter().chain(turns.iter().map(|turn| turn.text.as_str())))
}

fn title_matches(title: &str, needle: &Needle) -> bool {
    needle.is_in(&title.to_lowercase())
}

fn title_match(title: &str, needle: &Needle) -> Option<Match> {
    title_matches(title, needle).then_some(Match {
        place: Place::Title,
        snippet: None,
        line: None,
        at_seconds: None,
        people: None,
    })
}

struct Content<'a> {
    index: &'a Index,
    notes: &'a str,
    markdown: &'a str,
    turns: &'a [Turn],
}

impl Content<'_> {
    fn find(&self, title: &str, needle: &Needle, limit: usize, voice_name: impl Fn(Voice) -> String) -> Vec<Match> {
        let mut found: Vec<_> = title_match(title, needle).into_iter().collect();
        let in_lines = |text: &str| {
            text.lines().find_map(|line| {
                Snippet::around(line.trim_start_matches(['#', '-', '*', '•', ' ']), &needle.text, None)
            })
        };
        found.extend(self.index.find_all(needle, limit - found.len()).into_iter().filter_map(|at| {
            let (place, snippet, line, at_seconds) = match at {
                0 => (Place::MyNotes, in_lines(self.notes), None, None),
                1 => (Place::Notes, in_lines(self.markdown), None, None),
                n => {
                    let t = self.turns.get(n - 2)?;
                    (
                        Place::Transcript,
                        Snippet::around(&t.text, &needle.text, Some(&voice_name(t.voice))),
                        Some(n - 2),
                        Some(t.at),
                    )
                }
            };
            Some(Match { place, snippet: Some(snippet?), line, at_seconds, people: None })
        }));
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_search_surface_keeps_only_its_latest_queued_request() {
        let mut queue = Queue::default();
        let mut request = |text: &str, surface| {
            let (reply, _) = channel();
            let cancel = Cancel::default();
            queue.replace(Work::Search(Query {
                entries: Arc::new([]),
                text: text.into(),
                surface,
                cancel: cancel.clone(),
                reply,
            }));
            cancel
        };
        let old_sidebar = request("de", Surface::Sidebar);
        let old_palette = request("hamb", Surface::Palette);
        request("design", Surface::Sidebar);
        request("hamburg", Surface::Palette);
        assert!(old_sidebar.is_cancelled() && old_palette.is_cancelled());
        assert!(matches!(queue.pop(), Some(Work::Search(query)) if query.text == "design"));
        assert!(matches!(queue.pop(), Some(Work::Search(query)) if query.text == "hamburg"));
        assert!(queue.pop().is_none());
    }

    #[test]
    fn typing_on_keeps_the_previous_matches_and_the_unexamined_tail() {
        let mut history = History::default();
        history.remember(Prior { text: "hamb".into(), examined: 6, matched: vec![1, 4] }, &Results::default());
        assert_eq!(history.candidates("hamburg", 8), [1, 4, 6, 7]);
        assert_eq!(history.candidates("ham", 8), (0..8).collect::<Vec<_>>());
        history.remember(Prior { text: "hamburg".into(), examined: 8, matched: vec![4] }, &Results::default());
        assert!(history.exact("hamb").is_some(), "backspacing reuses the exact prior result");
        assert_eq!(history.candidates("hamburg needs", 8), [4]);
    }

    #[test]
    fn extending_sidebar_previews_keeps_the_same_top_hit_as_a_full_search() {
        let tmp = tempfile::tempdir().unwrap();
        let library = runola_core::store::Library::open(tmp.path()).unwrap();
        let entries: Arc<[Entry]> = ["Pilot review", "Pilot pricing", "Pilot pricing"]
            .into_iter()
            .enumerate()
            .map(|(i, note)| {
                let meeting = library.create("Call", format!("2026-11-1{i}T09:00:00[UTC]").parse().unwrap()).unwrap();
                meeting.set_notes(note).unwrap();
                Entry { id: meeting.id(), title: meeting.meta.title.clone(), dir: meeting.dir().to_path_buf() }
            })
            .collect();
        let query = |text: &str| Query {
            entries: entries.clone(),
            text: text.into(),
            surface: Surface::Sidebar,
            cancel: Cancel::default(),
            reply: channel().0,
        };
        let pool = Pool::start();
        let mut history = History::default();
        let short = Cache::default().search(&pool, &query("pilot"), &mut history);
        assert_eq!(short.hits[0].0, entries[0].id);

        let mut warm = Cache::default();
        let extended = warm.search(&pool, &query("pilot pricing"), &mut history);
        let full = Cache::default().search(&pool, &query("pilot pricing"), &mut History::default());
        assert_eq!(extended.hits, full.hits);
        assert_eq!(extended.hits[0].0, entries[1].id);
        assert!(!warm.files.contains_key(&entries[1].dir), "the promoted hit came from its preview");
    }
}
