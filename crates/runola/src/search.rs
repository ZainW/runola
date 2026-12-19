//! The window sends only meeting locations and queries here. Reading and matching never
//! touch the window's meeting details, apart from preparing the one the filter can open.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use rune::Waker;
use runola_core::jobs::Cancel;
use runola_core::search::{Index, Needle, Place, Snippet};

use crate::app::{Match, Meeting, Turn, Voice, people_label};

pub const PER_MEETING: usize = 3;
const MOST_FOUND: usize = 30;
const CACHE_BYTES: usize = 24 * 1024 * 1024;
const CACHE_MEETINGS: usize = 128;
const BATCH: usize = 48;

#[derive(Clone, Copy)]
pub enum Surface {
    Sidebar,
    Palette,
}

impl Surface {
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

impl Pending {
    pub fn take(&self) -> Option<Results> {
        match self.result.try_recv() {
            Ok(results) => Some(results),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Results::default()),
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

enum Work {
    Search { entries: Arc<[Entry]>, text: String, surface: Surface, cancel: Cancel, reply: Sender<Results> },
    Clear,
}

pub struct Worker(Sender<Work>);

impl Worker {
    pub fn start(wake: Waker) -> Self {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut cache = Cache::default();
            while let Ok(work) = rx.recv() {
                match work {
                    Work::Search { entries, text, surface, cancel, reply } => {
                        let needle = Needle::new(&text);
                        let results = cache.search(&entries, &needle, surface, &cancel);
                        if !cancel.is_cancelled() && reply.send(results).is_ok() {
                            wake();
                        }
                    }
                    Work::Clear => cache = Cache::default(),
                }
            }
        });
        Self(tx)
    }

    pub fn request(&self, entries: Arc<[Entry]>, text: String, surface: Surface) -> Pending {
        let (reply, result) = channel();
        let cancel = Cancel::default();
        let _ = self.0.send(Work::Search { entries, text: text.clone(), surface, cancel: cancel.clone(), reply });
        Pending { text, cancel, result }
    }

    pub fn clear(&self) {
        let _ = self.0.send(Work::Clear);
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
    fn read(dir: &Path, needle: &Needle) -> anyhow::Result<Option<Self>> {
        let Some(text) = runola_core::search::read_for_search(dir, needle)? else {
            return Ok(None);
        };
        let runola_core::search::SearchTexts { notes, enhanced: markdown, transcript } = text;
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
            let all = &Needle::new("");
            let found = std::thread::scope(|scope| {
                let workers: Vec<_> = batch
                    .chunks(batch.len().div_ceil(threads))
                    .map(|part| {
                        scope.spawn(move || {
                            part.iter()
                                .take_while(|_| !cancel.is_cancelled())
                                .map(|entry| {
                                    let cached = cache.get(&entry.dir);
                                    let read_for = if per_meeting == 1 && title_matches(&entry.title, needle) {
                                        all
                                    } else {
                                        needle
                                    };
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
