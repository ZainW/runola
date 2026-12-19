//! Finding words in meetings: titles, your notes, the finished notes and what was said.
//! The window searches what it has in memory with [`Snippet`]; the command line and assistants
//! search the library on disk with [`find_in`].

use anyhow::{Context, Result};
use serde::Serialize;

use crate::store::Meeting;

/// A few words around a search match, and where the match sits in them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snippet {
    pub text: String,
    /// The byte range of the match within `text`.
    pub hit: (usize, usize),
}

impl Snippet {
    /// How much is shown before the match, in characters.
    const LEAD: usize = 18;
    const LENGTH: usize = 90;

    /// A longer needle can only move the first match forward. If it still starts here and
    /// the preview includes the rest of the line, only the highlight changes.
    pub fn extended(&self, needle: &str) -> Option<Self> {
        let (start, end) = self.hit;
        if !needle.is_ascii() || self.text[end..].chars().count() >= Self::LENGTH {
            return None;
        }
        let next = start + needle.len();
        self.text
            .get(start..next)?
            .eq_ignore_ascii_case(needle)
            .then(|| Self { text: self.text.clone(), hit: (start, next) })
    }

    /// The words around the first place `needle` (lowercase) appears in `text`, on the line it
    /// is on, with `who:` before them when it is something a speaker said.
    pub fn around(text: &str, needle: &str, who: Option<&str>) -> Option<Snippet> {
        // Most text doesn't have the words: plain ASCII is ruled out without copying it.
        if text.is_ascii() && needle.is_ascii() && !text.contains("**") && !contains_ascii_lowered(text, needle) {
            return None;
        }
        // Bold markup isn't shown, so it's taken out before searching: then no `**` can sit
        // half inside a match and leave the match pointing past the end of the text.
        let text = unbold(text);
        let lower = text.to_lowercase();
        let at = lower.find(needle)?;
        let chars: Vec<char> = text.chars().collect();
        // Lowercasing can change how many bytes a letter takes, and even how many letters it is
        // ("İ" becomes two), so the match is located by where each character ends once lowered.
        let mut lowered = 0;
        let ends: Vec<usize> = chars
            .iter()
            .map(|c| {
                lowered += c.to_lowercase().map(char::len_utf8).sum::<usize>();
                lowered
            })
            .collect();
        let start = ends.partition_point(|end| *end <= at);
        let end = (ends.partition_point(|end| *end < at + needle.len()) + 1).min(chars.len());
        // The words shown stay on the line the match is on.
        let line_start = chars[..start].iter().rposition(|c| *c == '\n').map_or(0, |newline| newline + 1);
        let line_end = chars[end..].iter().position(|c| *c == '\n').map_or(chars.len(), |newline| end + newline);
        let from = match start.saturating_sub(Self::LEAD) {
            cut if cut <= line_start => line_start,
            // Start on a word, not in the middle of one.
            cut => chars[cut..start].iter().position(|c| c.is_whitespace()).map_or(cut, |space| cut + space + 1),
        };
        let lead = if from > line_start { "…" } else { "" };
        let before = format!(
            "{}{lead}{}",
            who.map(|w| format!("{w}: ")).unwrap_or_default(),
            chars[from..start].iter().collect::<String>()
        );
        let hit: String = chars[start..end].iter().collect();
        let after: String = chars[end..line_end].iter().take(Self::LENGTH).collect();
        Some(Snippet { hit: (before.len(), before.len() + hit.len()), text: format!("{before}{hit}{after}") })
    }
}

/// `text` without its `**` bold markers, copied only when it has some.
pub(crate) fn unbold(text: &str) -> std::borrow::Cow<'_, str> {
    if text.contains("**") { text.replace("**", "").into() } else { text.into() }
}

/// Whether ASCII `text` holds `needle` (lowercase) in any case.
fn contains_ascii_lowered(text: &str, needle: &str) -> bool {
    let (text, needle) = (text.as_bytes(), needle.as_bytes());
    needle.is_empty() || text.windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle))
}

/// Some texts of one meeting, lowercased once and without bold markers, to look for words in
/// on every keystroke. A match says which text it is in; [`Snippet::around`] then shows it.
#[derive(Clone, Debug, Default)]
pub struct Index {
    /// The texts one after another, each ended by a newline, which no needle holds.
    lower: String,
    /// Where each text ends in `lower`.
    ends: Vec<usize>,
}

impl Index {
    pub fn new<'a>(texts: impl IntoIterator<Item = &'a str>) -> Index {
        let mut index = Index::default();
        for text in texts {
            index.lower.push_str(&unbold(text).to_lowercase());
            index.lower.push('\n');
            index.ends.push(index.lower.len());
        }
        index
    }

    /// Which text, by position, has the first match of `needle`.
    pub fn find(&self, needle: &Needle) -> Option<usize> {
        let at = needle.finder.find(self.lower.as_bytes())?;
        Some(self.ends.partition_point(|end| *end <= at))
    }

    /// Every text, by position and in order, that holds `needle`, up to `limit` of them.
    pub fn find_all(&self, needle: &Needle, limit: usize) -> Vec<usize> {
        let mut found: Vec<usize> = Vec::new();
        for at in needle.finder.find_iter(self.lower.as_bytes()) {
            let text = self.ends.partition_point(|end| *end <= at);
            if found.last() != Some(&text) {
                if found.len() == limit {
                    break;
                }
                found.push(text);
            }
        }
        found
    }

    /// How much text it holds, in bytes.
    pub fn len(&self) -> usize {
        self.lower.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lower.is_empty()
    }

    /// Allocated bytes, for callers that keep indexes under a memory budget.
    pub fn capacity(&self) -> usize {
        self.lower.capacity() + self.ends.capacity() * std::mem::size_of::<usize>()
    }
}

/// What a search looks for, prepared once for every [`Index`] it is run against.
pub struct Needle {
    pub text: String,
    finder: memchr::memmem::Finder<'static>,
}

impl Needle {
    /// `text` as typed: it is trimmed and lowercased here.
    pub fn new(text: &str) -> Needle {
        let text = text.trim().to_lowercase();
        let finder = memchr::memmem::Finder::new(text.as_bytes()).into_owned();
        Needle { text, finder }
    }

    /// Whether lowercase `text` holds it.
    pub fn is_in(&self, text: &str) -> bool {
        self.finder.find(text.as_bytes()).is_some()
    }
}

/// Where in a meeting a match was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    Title,
    /// What you typed during the meeting.
    MyNotes,
    /// The finished notes.
    Notes,
    Transcript,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub place: Place,
    /// The words around the match; none for a title, which is short enough to show whole.
    pub snippet: Option<Snippet>,
    /// For the transcript: who said it, by speaker id, and when.
    pub speaker: Option<String>,
    pub at_ms: Option<u64>,
}

/// Every place `query` appears in a meeting, ignoring case, up to `limit`: the title, then your
/// notes, the finished notes and what was said, each line once.
pub fn find_in(meeting: &Meeting, query: &str, limit: usize) -> Result<Vec<Hit>> {
    let needle = query.trim().to_lowercase();
    let mut hits = Vec::new();
    if needle.is_empty() || limit == 0 {
        return Ok(hits);
    }
    if meeting.meta.title.to_lowercase().contains(&needle) {
        hits.push(Hit { place: Place::Title, snippet: None, speaker: None, at_ms: None });
    }
    // Each file is read once: looked at quickly, and only parsed when it may hold the words.
    let files = Files::read(meeting);
    if !files.might_contain(&needle) {
        return Ok(hits);
    }
    let (notes, enhanced, transcript, problem) = files.into_parts(meeting);
    for (place, text) in [(Place::MyNotes, notes), (Place::Notes, enhanced)] {
        for line in text.lines() {
            if hits.len() >= limit {
                return Ok(hits);
            }
            if let Some(snippet) = Snippet::around(line, &needle, None) {
                hits.push(Hit { place, snippet: Some(snippet), speaker: None, at_ms: None });
            }
        }
    }
    for segment in transcript.map(|t| t.segments).unwrap_or_default() {
        if hits.len() >= limit {
            break;
        }
        let who = meeting.speaker_name(&segment.speaker);
        if let Some(snippet) = Snippet::around(&segment.text, &needle, Some(&who)) {
            let (speaker, at_ms) = (Some(segment.speaker.clone()), Some(segment.start_ms));
            hits.push(Hit { place: Place::Transcript, snippet: Some(snippet), speaker, at_ms });
        }
    }
    hits.truncate(limit);
    if hits.is_empty()
        && let Some(problem) = problem
    {
        return Err(problem);
    }
    Ok(hits)
}

/// A meeting's searchable files. Keep each read independent so an error cannot hide good hits.
struct Files {
    bytes: [Result<Option<Vec<u8>>>; 3],
}

const SEARCHED: [&str; 3] = ["notes.md", "enhanced.md", "transcript.json"];

fn read_file(dir: &std::path::Path, name: &str) -> Result<Option<Vec<u8>>> {
    let path = dir.join(name);
    match std::fs::read(&path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

impl Files {
    fn read(meeting: &Meeting) -> Files {
        let read = |name: &str, kind: &str| -> Result<Option<Vec<u8>>> {
            let Some(path) = meeting.content_file(name) else { return Ok(None) };
            match std::fs::read(&path) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e)
                    .with_context(|| format!("reading {}", path.display()))
                    .map_err(|e| meeting.file_error(kind, e)),
            }
        };
        Files {
            bytes: [read(SEARCHED[0], "notes"), read(SEARCHED[1], "finished notes"), read(SEARCHED[2], "transcript")],
        }
    }

    fn might_contain(&self, needle: &str) -> bool {
        self.bytes.iter().enumerate().any(|(i, file)| match file {
            Ok(bytes) => bytes.as_deref().is_some_and(|b| bytes_might_contain(b, needle, i == 2)),
            Err(_) => true,
        })
    }

    /// The notes and finished notes as text, and the transcript parsed, from the bytes read.
    fn into_parts(self, meeting: &Meeting) -> (String, String, Option<crate::stt::Transcript>, Option<anyhow::Error>) {
        let dir = meeting.dir();
        let [notes, enhanced, transcript] = self.bytes;
        let notes = read_note(dir, notes, SEARCHED[0]).map_err(|e| meeting.file_error("notes", e));
        let enhanced = read_note(dir, enhanced, SEARCHED[1]).map_err(|e| meeting.file_error("finished notes", e));
        let transcript = transcript
            .and_then(|file| {
                file.map(|bytes| {
                    serde_json::from_slice(&bytes)
                        .with_context(|| format!("parsing {}", dir.join(SEARCHED[2]).display()))
                })
                .transpose()
            })
            .map_err(|e| meeting.file_error("transcript", e));
        let mut problem = None;
        (
            keep_readable(notes, &mut problem),
            keep_readable(enhanced, &mut problem),
            keep_readable(transcript, &mut problem),
            problem,
        )
    }
}

fn keep_readable<T: Default>(result: Result<T>, problem: &mut Option<anyhow::Error>) -> T {
    result.unwrap_or_else(|e| {
        problem.get_or_insert(e);
        T::default()
    })
}

/// The window's search texts, without building the meeting page. The quick look and the
/// index use the same bytes; a damaged transcript needn't hide notes that can still be read.
pub struct SearchTexts {
    pub notes: String,
    pub enhanced: String,
    pub transcript: Option<crate::stt::Transcript>,
    pub problem: Option<String>,
}

fn read_note(dir: &std::path::Path, file: Result<Option<Vec<u8>>>, name: &str) -> Result<String> {
    String::from_utf8(file?.unwrap_or_default()).with_context(|| format!("reading {}", dir.join(name).display()))
}

/// The sidebar can stop at a notes hit without reading the transcript again.
pub fn notes_for_search(dir: &std::path::Path) -> [String; 2] {
    [SEARCHED[0], SEARCHED[1]].map(|name| read_note(dir, read_file(dir, name), name).unwrap_or_default())
}

/// With no needle, the window needs the files to open the meeting. In either case, read what
/// is available even if one file can't be read, and keep the error for the meeting page.
pub fn read_for_search(dir: &std::path::Path, needle: Option<&Needle>) -> Option<SearchTexts> {
    let files = SEARCHED.map(|name| read_file(dir, name));
    if needle.is_some_and(|needle| {
        !files.iter().enumerate().any(|(i, file)| {
            file.as_ref().ok().and_then(|b| b.as_deref()).is_some_and(|b| bytes_might_contain(b, &needle.text, i == 2))
        })
    }) {
        return None;
    }
    let [notes, enhanced, transcript] = files;
    let notes = read_note(dir, notes, SEARCHED[0]);
    let enhanced = read_note(dir, enhanced, SEARCHED[1]);
    let transcript = transcript.and_then(|file| {
        file.map(|bytes| {
            serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", dir.join(SEARCHED[2]).display()))
        })
        .transpose()
    });
    let problem = [notes.as_ref().err(), enhanced.as_ref().err(), transcript.as_ref().err()]
        .into_iter()
        .flatten()
        .next()
        .map(|e| format!("{e:#}"));
    Some(SearchTexts {
        notes: notes.unwrap_or_default(),
        enhanced: enhanced.unwrap_or_default(),
        transcript: transcript.unwrap_or_default(),
        problem,
    })
}

/// Whether `needle` (lowercase) may be in a meeting's notes, finished notes or transcript,
/// judged from the raw files without parsing them. No means certainly not; yes means look
/// properly. Most searches find nothing in most meetings, and parsing every transcript to learn
/// that was nearly all of their time.
pub fn might_contain(meeting: &Meeting, needle: &str) -> bool {
    SEARCHED.iter().enumerate().any(|(i, file)| {
        let Some(path) = meeting.content_file(file) else { return false };
        match std::fs::read(path) {
            Ok(bytes) => bytes_might_contain(&bytes, needle, i == 2),
            // Not there is nothing to find; unreadable is for the real search to report.
            Err(e) => e.kind() != std::io::ErrorKind::NotFound,
        }
    })
}

/// [`might_contain`] for one file's bytes. It does to the bytes what the real search does to
/// the text ([`Snippet::around`]): takes out `**` bold markers, then lowers the case.
///
/// It is exact for plain ASCII needles: JSON writes such text unchanged, and lowering ASCII
/// bytes lowers exactly the letters `to_lowercase` would. It says yes, to be safe, whenever the
/// bytes may not mean what they look like: a needle with characters JSON escapes, a JSON file
/// with escapes that hide letters (`A`, `\/`), and the two letters that lower into ASCII
/// from outside it (İ to "i̇", the Kelvin sign to "k"). A needle that isn't ASCII is always
/// looked for properly: what Unicode lowercasing does to it isn't worth guessing at here.
fn bytes_might_contain(bytes: &[u8], needle: &str, json: bool) -> bool {
    use memchr::memmem;
    if !needle.is_ascii() || needle.bytes().any(|b| b == b'"' || b == b'\\' || b < 0x20) {
        return true;
    }
    if !bytes.is_ascii()
        && (memmem::find(bytes, "İ".as_bytes()).is_some() || memmem::find(bytes, "\u{212A}".as_bytes()).is_some())
    {
        return true;
    }
    if json && (memmem::find(bytes, b"\\u").is_some() || memmem::find(bytes, b"\\/").is_some()) {
        return true;
    }
    // Most files (every transcript) have no bold: looked through as they are, without a copy.
    match memmem::find(bytes, b"**") {
        Some(_) => contains_ignoring_ascii_case(&unbold_bytes(bytes), needle.as_bytes()),
        None => contains_ignoring_ascii_case(bytes, needle.as_bytes()),
    }
}

/// Whether `haystack` holds `needle` (lowercase ASCII) in any case: candidates are found by
/// the needle's first letter in either case, and only those compared.
fn contains_ignoring_ascii_case(haystack: &[u8], needle: &[u8]) -> bool {
    let Some((&first, _)) = needle.split_first() else { return true };
    let at = |i: usize| haystack.get(i..i + needle.len()).is_some_and(|window| window.eq_ignore_ascii_case(needle));
    let upper = first.to_ascii_uppercase();
    if upper == first {
        memchr::memchr_iter(first, haystack).any(at)
    } else {
        memchr::memchr2_iter(first, upper, haystack).any(at)
    }
}

/// `bytes` without `**`, taken out left to right as `str::replace` does, so it matches what
/// [`unbold`] does to each line (a line end is never part of a marker).
fn unbold_bytes(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    for found in memchr::memmem::find_iter(bytes, b"**") {
        if found < at {
            continue;
        }
        out.extend_from_slice(&bytes[at..found]);
        at = found + 2;
    }
    out.extend_from_slice(&bytes[at..]);
    out
}

/// Searches `meetings` in order until `limit` hits, at most `per_meeting` from each. A few
/// meetings at a time and in parallel, more at a time the longer it goes: a common word stops
/// after the first few, and a rare one reads the library on every core.
pub fn find_in_all(meetings: &[Meeting], query: &str, limit: usize, per_meeting: usize) -> Result<Vec<(usize, Hit)>> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut hits = Vec::new();
    let mut problem = None;
    let (mut at, mut batch) = (0, threads.min(8));
    while at < meetings.len() && hits.len() < limit {
        let these = &meetings[at..(at + batch).min(meetings.len())];
        let chunk = these.len().div_ceil(threads).max(1);
        let found: Vec<Result<Vec<Hit>>> = std::thread::scope(|scope| {
            let workers: Vec<_> = these
                .chunks(chunk)
                .map(|part| {
                    scope.spawn(move || part.iter().map(|m| find_in(m, query, per_meeting)).collect::<Vec<_>>())
                })
                .collect();
            workers.into_iter().flat_map(|w| w.join().expect("a search thread panicked")).collect()
        });
        for (offset, found) in found.into_iter().enumerate() {
            for hit in keep_readable(found, &mut problem) {
                if hits.len() < limit {
                    hits.push((at + offset, hit));
                }
            }
        }
        at += these.len();
        batch *= 4;
    }
    if hits.is_empty()
        && let Some(problem) = problem
    {
        return Err(problem);
    }
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Library;
    use crate::stt::{Segment, Transcript};

    #[test]
    fn an_unreadable_search_file_does_not_hide_the_other_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("notes.md"), "pricing").unwrap();
        std::fs::write(dir.path().join("enhanced.md"), "launch").unwrap();
        std::fs::create_dir(dir.path().join("transcript.json")).unwrap();
        let texts = read_for_search(dir.path(), Some(&Needle::new("pricing"))).unwrap();
        assert_eq!(texts.notes, "pricing");
        assert_eq!(texts.enhanced, "launch");
        assert!(texts.transcript.is_none());
        assert!(texts.problem.unwrap().contains("transcript.json"));
    }

    #[test]
    fn assistant_search_keeps_readable_hits_and_sanitizes_unreadable_files() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(dir.path()).unwrap();
        let meeting = library.create("Call", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
        meeting.set_notes("pricing").unwrap();
        std::fs::write(meeting.dir().join("transcript.json"), b"{ invalid transcript").unwrap();
        let meeting = library.load_exact_for_assistants(&meeting.id()).unwrap().unwrap();
        let hits = find_in(&meeting, "pricing", 10).unwrap();
        assert_eq!(hits[0].place, Place::MyNotes);
        let problem = find_in(&meeting, "invalid transcript", 10).unwrap_err();
        assert!(problem.to_string().contains("its transcript can't be read"));
        assert!(!format!("{problem:#}").contains(dir.path().to_str().unwrap()));
    }

    #[test]
    fn a_snippet_survives_markup_accents_and_case() {
        let found =
            Snippet::around("## Pricing\n- **$12 per seat** für Müller, ANNUAL only\n- next", "müller", None).unwrap();
        assert_eq!(&found.text[found.hit.0..found.hit.1], "Müller");
        assert_eq!(found.text, "…$12 per seat für Müller, ANNUAL only");
        assert_eq!(Snippet::around("nothing here", "absent", None), None);
        // Markup half inside the match.
        let found = Snippet::around("a **b", "*b", None);
        assert!(found.is_none_or(|s| s.hit.1 <= s.text.len()));
        let found = Snippet::around("a **bold** word", "bold", None).unwrap();
        assert_eq!(&found.text[found.hit.0..found.hit.1], "bold");
        // "İ" is two characters once lowercased, which must not push the match off the end.
        let found = Snippet::around("İşte bu İstanbul", "l", None).unwrap();
        assert_eq!((found.text.as_str(), &found.text[found.hit.0..found.hit.1]), ("İşte bu İstanbul", "l"));
    }

    #[test]
    fn extending_a_highlight_needs_the_same_match_and_a_complete_tail() {
        let line = "We chose **Friday** for the review";
        let hit = Snippet::around(line, "fri", Some("Dana")).unwrap();
        assert_eq!(hit.extended("friday"), Snippet::around(line, "friday", Some("Dana")));
        assert_eq!(hit.extended("friend"), None);
        let clipped = Snippet::around(&format!("{line} {}", "x".repeat(100)), "fri", None).unwrap();
        assert_eq!(clipped.extended("friday"), None);
    }

    #[test]
    fn an_index_finds_what_a_snippet_finds_and_says_where() {
        let texts = ["- **Ship** it on FRIDAY", "", "Straße und Müller", "nothing", "İstanbul office"];
        let index = Index::new(texts);
        let find = |words: &str| index.find(&Needle::new(words));
        assert_eq!(find("  friday "), Some(0), "trimmed and in any case");
        assert_eq!(find("ship it"), Some(0), "bold markers are not in the way");
        assert_eq!(find("**"), None, "and are not text");
        assert_eq!(find("müller"), Some(2));
        assert_eq!(find("i\u{307}stanbul"), Some(4), "lowercased as to_lowercase does");
        assert_eq!(find("friday\nstraße"), None, "never across two texts");
        assert_eq!(find("zebra"), None);
        // Whatever the index finds, a snippet of that text shows.
        for words in ["friday", "ship it", "müller", "office", "nothing"] {
            let needle = Needle::new(words);
            let at = index.find(&needle).unwrap();
            let snippet = Snippet::around(texts[at], &needle.text, None).unwrap();
            assert_eq!(snippet.text[snippet.hit.0..snippet.hit.1].to_lowercase(), needle.text);
        }
        assert!(Index::new([]).find(&Needle::new("a")).is_none());
        assert_eq!(index.find_all(&Needle::new("i"), 10), [0, 3, 4], "each text once, in order");
        assert_eq!(index.find_all(&Needle::new("i"), 2), [0, 3]);
        assert!(index.find_all(&Needle::new("zebra"), 10).is_empty());
    }

    #[test]
    fn plain_text_without_the_words_is_ruled_out_the_same() {
        for (text, needle) in [("Ship IT", "ship it"), ("ship", "ships"), ("a **b**c", "bc"), ("", "x"), ("x", "")] {
            let quick = contains_ascii_lowered(text, needle) || text.contains("**");
            let slow = unbold(text).to_lowercase().contains(needle);
            assert!(quick || !slow, "{text:?} holds {needle:?}");
        }
    }

    #[test]
    fn the_quick_look_never_misses_what_the_real_search_finds() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut m = library.create("Call", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
        let said = |text: &str| Segment { speaker: "s1".into(), start_ms: 0, end_ms: 900, text: text.into() };
        let lines = ["He said \"SHIP IT\" twice.", "Straße and Müller.", "The \u{212A}elvin sign.", "İstanbul office."];
        m.set_transcript(&Transcript { engine: "test".into(), segments: lines.iter().map(|l| said(l)).collect() })
            .unwrap();
        m.set_notes("- **Bold** move").unwrap();
        for needle in
            ["ship it", "\"ship", "müller", "kelvin", "i\u{307}stanbul", "istanbul", "bold", "** move", "zebra"]
        {
            let found = !find_in(&m, needle, 10).unwrap().is_empty();
            // The quick look may say yes when there is nothing; never no when there is something.
            assert!(!found || might_contain(&m, needle), "{needle} was found but the quick look said no");
        }
        // Those two letters make it look at everything; a plain meeting is ruled out quickly.
        assert!(might_contain(&m, "zebra"));
        let mut plain = library.create("Plain", "2026-11-11T09:00:00[UTC]".parse().unwrap()).unwrap();
        plain
            .set_transcript(&Transcript { engine: "test".into(), segments: vec![said("Ship it on Friday.")] })
            .unwrap();
        assert!(!might_contain(&plain, "zebra") && might_contain(&plain, "friday"));
    }

    #[test]
    fn searching_many_keeps_their_order_and_the_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        for day in 1..=40 {
            let m = library
                .create(&format!("Day {day}"), format!("2026-10-{:02}T09:00:00[UTC]", day.min(28)).parse().unwrap())
                .unwrap();
            m.set_notes(if day % 3 == 0 { "- pricing again" } else { "- nothing" }).unwrap();
        }
        let all = library.meetings().unwrap();
        let hits = find_in_all(&all, "pricing", 5, 1).unwrap();
        assert_eq!(hits.len(), 5);
        assert!(hits.windows(2).all(|w| w[0].0 < w[1].0), "in the meetings' order");
        let one_by_one: Vec<usize> = all
            .iter()
            .enumerate()
            .filter(|(_, m)| !find_in(m, "pricing", 1).unwrap().is_empty())
            .map(|(i, _)| i)
            .take(5)
            .collect();
        assert_eq!(hits.iter().map(|h| h.0).collect::<Vec<_>>(), one_by_one, "the same as searching one at a time");
    }

    #[test]
    fn a_meeting_is_searched_everywhere_in_order() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut m = library.create("Pricing call", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
        m.set_notes("- pricing: $12?\n- other\n- PRICING again").unwrap();
        let said =
            Segment { speaker: "s1".into(), start_ms: 61_000, end_ms: 62_000, text: "The pricing is fine.".into() };
        m.set_transcript(&Transcript { engine: "test".into(), segments: vec![said] }).unwrap();
        m.rename_speaker("s1", "Priya").unwrap();

        let hits = find_in(&m, " Pricing ", 10).unwrap();
        let places: Vec<Place> = hits.iter().map(|h| h.place).collect();
        assert_eq!(places, [Place::Title, Place::MyNotes, Place::MyNotes, Place::Transcript]);
        let said = &hits[3];
        assert_eq!((said.speaker.as_deref(), said.at_ms), (Some("s1"), Some(61_000)));
        assert!(said.snippet.as_ref().unwrap().text.starts_with("Priya: "));
        assert_eq!(find_in(&m, "pricing", 2).unwrap().len(), 2, "the limit holds");
        assert!(find_in(&m, "  ", 10).unwrap().is_empty(), "nothing is not a search");
    }

    #[test]
    fn words_split_by_bold_markers_are_found_on_disk_as_on_screen() {
        // The audit's reproduction: the quick look said no, and the search found nothing.
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut m = library.create("Planning", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
        m.set_notes("ship **Friday** morning").unwrap();
        assert!(Snippet::around("ship **Friday** morning", "ship friday", None).is_some());
        assert!(!find_in(&m, "ship friday", 5).unwrap().is_empty());
        m.set_enhanced("- **we ship** on **Fri**day", "model").unwrap();
        let said = Segment { speaker: "s1".into(), start_ms: 0, end_ms: 900, text: "Pay **Mon**day.".into() };
        m.set_transcript(&Transcript { engine: "test".into(), segments: vec![said] }).unwrap();
        for needle in ["ship on friday", "pay monday", "ship friday morning"] {
            assert!(might_contain(&m, needle), "{needle}");
            assert!(!find_in(&m, needle, 5).unwrap().is_empty(), "{needle}");
        }
    }

    #[test]
    fn the_quick_look_agrees_with_the_real_search_on_awkward_text() {
        // Every line the real search could match, and needles cut from them every way: the quick
        // look may say yes too often, never no when the search finds something.
        let lines = [
            "a ***b*** c",
            "x****y",
            "**",
            "*a**b*",
            "Mixed CASE **Bold** text",
            "tab\there",
            "quote \"it\" now",
            "back\\slash",
            "İstanbul and \u{212A}elvin",
            "Straße",
            "emoji 🎉 party",
            "a/b/c",
            "end**",
        ];
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        for (n, line) in lines.iter().enumerate() {
            let mut m =
                library.create(&format!("M{n}"), format!("2026-11-10T09:{n:02}:00[UTC]").parse().unwrap()).unwrap();
            m.set_notes(line).unwrap();
            let said = Segment { speaker: "s1".into(), start_ms: 0, end_ms: 900, text: line.to_string() };
            m.set_transcript(&Transcript { engine: "test".into(), segments: vec![said] }).unwrap();
            let shown = unbold(line).to_lowercase();
            let chars: Vec<char> = shown.chars().collect();
            for from in 0..chars.len() {
                for to in from + 1..=chars.len().min(from + 8) {
                    let needle: String = chars[from..to].iter().collect();
                    if needle.trim().is_empty() || needle.trim() != needle {
                        continue;
                    }
                    let found = !find_in(&m, &needle, 5).unwrap().iter().all(|h| h.place == Place::Title);
                    assert!(!found || might_contain(&m, &needle), "{line:?} holds {needle:?}");
                    assert!(found, "{line:?} should hold {needle:?}");
                }
            }
        }
        // A transcript edited by hand with escapes still can't hide anything.
        let m = library.create("Escaped", "2026-11-10T10:00:00[UTC]".parse().unwrap()).unwrap();
        std::fs::write(
            m.dir().join("transcript.json"),
            r#"{"engine":"x","segments":[{"speaker":"s1","start_ms":0,"end_ms":1,"text":"ship \u0046riday a\/b"}]}"#,
        )
        .unwrap();
        for needle in ["ship friday", "a/b"] {
            assert!(!find_in(&m, needle, 5).unwrap().is_empty() && might_contain(&m, needle), "{needle}");
        }
    }
}
