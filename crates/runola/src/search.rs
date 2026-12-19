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
const BATCH: usize = 48;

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

#[derive(Default)]
pub struct Results {
    pub hits: Vec<(String, Match)>,
    pub first: Option<Meeting>,
}

pub struct Pending {
    pub text: String,
    cancel: Cancel,
    result: Receiver<Results>,
}

#[derive(Debug)]
pub struct Interrupted;

impl Pending {
    pub fn take(&self) -> Option<Result<Results, Interrupted>> {
        match self.result.try_recv() {
            Ok(results) => Some(Ok(results)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(Interrupted)),
        }
    }
}

impl Drop for Pending {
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

#[derive(Default)]
struct Queue {
    queries: [Option<Query>; 2],
    next: usize,
    clear: bool,
    stopped: bool,
    #[cfg(test)]
    fail_next: bool,
}

impl Queue {
    fn replace(&mut self, query: Query) {
        let slot = query.surface.slot();
        if let Some(old) = self.queries[slot].replace(query) {
            old.cancel.cancel();
        }
    }

    fn pop(&mut self) -> Option<Query> {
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
            }
            let Some(query) = query else { continue };
            let results = catch_unwind(AssertUnwindSafe(|| {
                #[cfg(test)]
                assert!(!fail, "search worker failed in the test");
                let needle = Needle::new(&query.text);
                cache.search(&query.entries, &needle, query.surface, &query.cancel)
            }));
            let Ok(results) = results else {
                self.stop();
                drop(query);
                wake();
                break;
            };
            if !query.cancel.is_cancelled() && query.reply.send(results).is_ok() {
                wake();
            }
        }
    }
}

pub struct Worker(Arc<Inbox>);

impl Worker {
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
        let mut queue = self.0.lock();
        if !queue.stopped {
            queue.replace(Query { entries, text: text.clone(), surface, cancel: cancel.clone(), reply });
            self.0.available.notify_one();
        }
        Pending { text, cancel, result }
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
    has_you: bool,
    others: usize,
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
        Ok(Some(Self { notes, markdown, turns, speakers, index, bytes, has_you, others }))
    }

    fn people(&self) -> String {
        people_label(self.has_you, self.others, self.speakers.get("s1").map(String::as_str))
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
    files: HashMap<PathBuf, Texts>,
    oldest: VecDeque<PathBuf>,
    bytes: usize,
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
        self.files.insert(path, texts);
    }

    fn search(&mut self, entries: &[Entry], needle: &Needle, surface: Surface, cancel: &Cancel) -> Results {
        let (per_meeting, total) = surface.limits();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(12));
        let mut results = Results::default();
        let mut first = None;
        for batch in entries.chunks(BATCH) {
            if cancel.is_cancelled() || results.hits.len() >= total {
                break;
            }
            let cache = &self.files;
            let found = std::thread::scope(|scope| {
                let workers: Vec<_> = batch
                    .chunks(batch.len().div_ceil(threads))
                    .map(|part| {
                        scope.spawn(move || {
                            part.iter()
                                .take_while(|_| !cancel.is_cancelled())
                                .map(|entry| {
                                    let cached = cache.get(&entry.dir);
                                    let read_for =
                                        (!(per_meeting == 1 && title_matches(&entry.title, needle))).then_some(needle);
                                    let read = cached
                                        .is_none()
                                        .then(|| Texts::read(&entry.dir, read_for).ok().flatten())
                                        .flatten();
                                    let texts = cached.or(read.as_ref());
                                    let mut hits = texts.map_or_else(
                                        || title_match(&entry.title, needle).into_iter().collect(),
                                        |texts| texts.find(&entry.title, needle, per_meeting),
                                    );
                                    if let Some(hit) = hits.first_mut().filter(|_| per_meeting == 1) {
                                        hit.people = texts.map(Texts::people);
                                    }
                                    (entry, hits, read)
                                })
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();
                workers.into_iter().flat_map(|w| w.join().expect("the search batch finished")).collect::<Vec<_>>()
            });
            for (entry, hits, read) in found {
                if let Some(read) = read {
                    self.insert(entry.dir.clone(), read);
                }
                if !hits.is_empty() {
                    first.get_or_insert(entry);
                    results
                        .hits
                        .extend(hits.into_iter().take(total - results.hits.len()).map(|m| (entry.id.clone(), m)));
                }
            }
        }
        if matches!(surface, Surface::Sidebar) && !cancel.is_cancelled() {
            results.first = first.and_then(|entry| crate::engine::search_details(&entry.dir));
        }
        results
    }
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
            queue.replace(Query { entries: Arc::new([]), text: text.into(), surface, cancel: cancel.clone(), reply });
            cancel
        };
        let old_sidebar = request("de", Surface::Sidebar);
        let old_palette = request("hamb", Surface::Palette);
        request("design", Surface::Sidebar);
        request("hamburg", Surface::Palette);
        assert!(old_sidebar.is_cancelled() && old_palette.is_cancelled());
        assert_eq!(queue.pop().unwrap().text, "design");
        assert_eq!(queue.pop().unwrap().text, "hamburg");
        assert!(queue.pop().is_none());
    }
}
