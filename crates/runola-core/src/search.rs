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
        // Bold markup isn't shown, so it's taken out before searching: then no `**` can sit
        // half inside a match and leave the match pointing past the end of the text.
        let text = text.replace("**", "");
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
