//! Finding words in meetings: titles, your notes, the finished notes and what was said.
//! The window searches what it has in memory with [`Snippet`]; the command line and assistants
//! search the library on disk with [`find_in`].

use anyhow::Result;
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
fn unbold(text: &str) -> std::borrow::Cow<'_, str> {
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

    /// How much text it holds, in bytes.
    pub fn len(&self) -> usize {
        self.lower.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lower.is_empty()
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
    if !might_contain(meeting, &needle) {
        return Ok(hits);
    }
    let enhanced = meeting.enhanced()?.unwrap_or_default();
    for (place, text) in [(Place::MyNotes, meeting.notes()?), (Place::Notes, enhanced)] {
        for line in text.lines() {
            if hits.len() >= limit {
                return Ok(hits);
            }
            if let Some(snippet) = Snippet::around(line, &needle, None) {
                hits.push(Hit { place, snippet: Some(snippet), speaker: None, at_ms: None });
            }
        }
    }
    for segment in meeting.transcript()?.map(|t| t.segments).unwrap_or_default() {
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
    Ok(hits)
}

/// Whether `needle` (lowercase) may be in a meeting's notes, finished notes or transcript,
/// judged from the raw files without parsing them. No means certainly not; yes means look
/// properly. Most searches find nothing in most meetings, and parsing every transcript to learn
/// that was nearly all of their time.
///
/// It is exact for plain ASCII needles: JSON writes such text unchanged, and lowering ASCII
/// bytes lowers exactly the letters `to_lowercase` would. Two letters lower into ASCII from
/// outside it (İ to "i̇", the Kelvin sign to "k"); a file with either is always looked at.
pub fn might_contain(meeting: &Meeting, needle: &str) -> bool {
    if !needle.is_ascii() || needle.bytes().any(|b| b == b'"' || b == b'\\' || b < 0x20) {
        return true;
    }
    let finder = memchr::memmem::Finder::new(needle.as_bytes());
    let lowers_into_ascii = |bytes: &[u8]| {
        memchr::memmem::find(bytes, "İ".as_bytes()).is_some()
            || memchr::memmem::find(bytes, "\u{212A}".as_bytes()).is_some()
    };
    ["notes.md", "enhanced.md", "transcript.json"].iter().any(|file| match std::fs::read(meeting.dir().join(file)) {
        Ok(mut bytes) => {
            if !bytes.is_ascii() && lowers_into_ascii(&bytes) {
                return true;
            }
            bytes.make_ascii_lowercase();
            finder.find(&bytes).is_some()
        }
        // Not there is nothing to find; unreadable is for the real search to report.
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    })
}

/// Searches `meetings` in order until `limit` hits, at most `per_meeting` from each. A few
/// meetings at a time and in parallel, more at a time the longer it goes: a common word stops
/// after the first few, and a rare one reads the library on every core.
pub fn find_in_all(meetings: &[Meeting], query: &str, limit: usize, per_meeting: usize) -> Result<Vec<(usize, Hit)>> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut hits = Vec::new();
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
            for hit in found? {
                if hits.len() < limit {
                    hits.push((at + offset, hit));
                }
            }
        }
        at += these.len();
        batch *= 4;
    }
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Library;
    use crate::stt::{Segment, Transcript};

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
}
