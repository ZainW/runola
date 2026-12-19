//! Meetings as the command line's `--json` and assistants see them: one set of shapes, so the
//! two never drift apart. No paths and no audio, only what a reader needs.

use std::collections::BTreeSet;

use anyhow::Result;
use serde::Serialize;

use crate::search::{Hit, Place};
use crate::store::{Meeting, Status};
use crate::stt::{Transcript, YOU};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    /// Stays the same when the meeting is renamed. Use it to come back to a meeting.
    pub id: String,
    /// The folder name, which is also accepted wherever a meeting is asked for.
    pub folder: String,
    pub title: String,
    /// When it started, with the offset it was recorded in: `2026-11-10T21:56:04-05:00`.
    pub started_at: String,
    pub duration_seconds: u64,
    /// `recording` (or cut short), `recorded`, `transcribed` or `enhanced` (notes written).
    pub status: Status,
    pub has_transcript: bool,
    pub has_notes: bool,
    /// Speakers were renamed after the notes were written, so the notes use the old names.
    pub notes_out_of_date: bool,
    /// The recording is kept whatever the recording retention setting says.
    pub keep_audio: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transcribed_with: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes_written_with: Option<String>,
    /// The notes were written and the window hasn't opened the meeting since. Only the command
    /// line's own `--json` carries it ([`summary_for_person`]): it is the window's state, and
    /// an assistant reading a meeting doesn't see or change it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unread: bool,
}

/// [`summary`], with whether the notes are still unopened, for a person's own scripts.
pub fn summary_for_person(m: &Meeting) -> Summary {
    Summary { unread: m.meta.notes_unread, ..summary(m) }
}

/// [`detail`], with whether the notes are still unopened, for a person's own scripts.
pub fn detail_for_person(m: &Meeting) -> Result<Detail> {
    let mut d = detail(m)?;
    d.summary.unread = m.meta.notes_unread;
    Ok(d)
}

/// A meeting as an assistant sees it: never says whether the window has been to it.
pub fn summary(m: &Meeting) -> Summary {
    Summary {
        id: m.uid(),
        folder: m.id(),
        title: m.meta.title.clone(),
        started_at: m.meta.started_at.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string(),
        duration_seconds: m.meta.duration_ms / 1000,
        status: m.meta.status,
        has_transcript: m.has_transcript(),
        has_notes: m.has_enhanced(),
        notes_out_of_date: m.notes_predate_names(),
        keep_audio: m.meta.keep_audio,
        transcribed_with: m.meta.transcribed_with.clone(),
        notes_written_with: m.meta.enhanced_with.clone(),
        unread: false,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Detail {
    #[serde(flatten)]
    pub summary: Summary,
    /// What you typed during the meeting.
    pub my_notes: String,
    /// The finished notes, in Markdown. Words from your own notes are in **bold**.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub speakers: Vec<Speaker>,
    pub transcript_lines: usize,
    pub transcript_characters: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Speaker {
    /// `you`, or `s1`, `s2`, … in the order they first spoke.
    pub id: String,
    pub name: String,
    /// Whether someone gave this voice its name, as opposed to "Speaker 2".
    pub named: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggested: Option<Suggestion>,
}

/// Who an unnamed voice might be, from what was said on the call.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Suggestion {
    pub name: String,
    /// The line that suggested it, and who said it.
    pub line: String,
    pub said_by: String,
}

pub fn detail(m: &Meeting) -> Result<Detail> {
    let transcript = m.transcript()?;
    let segments = transcript.as_ref().map(|t| t.segments.as_slice()).unwrap_or_default();
    let mut guesses = crate::speakers::guess_names(segments, &m.meta.speakers);
    let ids = transcript.as_ref().map(Transcript::speaker_ids).unwrap_or_default();
    // Named voices that no longer speak (after a fresh transcript) aren't listed.
    let speakers = ids
        .into_iter()
        .map(|id| Speaker {
            name: m.speaker_name(&id),
            named: id == YOU || m.meta.speakers.contains_key(&id),
            suggested: guesses.remove(&id).map(|guess| Suggestion {
                name: guess.name,
                line: guess.line,
                said_by: m.speaker_name(&guess.said_by),
            }),
            id,
        })
        .collect();
    Ok(Detail {
        summary: summary(m),
        my_notes: m.notes()?,
        notes: m.enhanced()?,
        speakers,
        transcript_lines: segments.len(),
        transcript_characters: segments.iter().map(|s| s.text.chars().count()).sum(),
    })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SearchHit {
    pub id: String,
    pub folder: String,
    pub title: String,
    pub started_at: String,
    pub found_in: Place,
    /// The words around the match. Absent for a title match.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// For the transcript: who said it, and when, as `12:04` into the meeting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<u64>,
}

pub fn search_hit(m: &Meeting, hit: Hit) -> SearchHit {
    SearchHit {
        id: m.uid(),
        folder: m.id(),
        title: m.meta.title.clone(),
        started_at: m.meta.started_at.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string(),
        found_in: hit.place,
        text: hit.snippet.map(|s| s.text),
        speaker: hit.speaker.as_deref().map(|id| m.speaker_name(id)),
        at: hit.at_ms.map(clock),
        at_ms: hit.at_ms,
    }
}

/// A stretch of a transcript, as `[12:04] Priya: …` lines.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TranscriptPage {
    pub id: String,
    pub title: String,
    pub lines: String,
    /// How many lines this page holds, and the transcript in all.
    pub line_count: usize,
    pub total_lines: usize,
    /// Where the next page starts, when there is more: its first line, by position in the
    /// transcript, and when that line was said.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_from_ms: Option<u64>,
}

/// Which lines of a transcript to give.
#[derive(Debug, Clone, Default)]
pub struct Range {
    /// Lines before this one, by position in the transcript, are skipped: how pages go on.
    pub from_line: usize,
    pub from_ms: u64,
    pub to_ms: Option<u64>,
    /// Speaker ids or names, any case. Empty means everyone.
    pub speakers: Vec<String>,
    /// Stop before the page grows past this many characters. At least one line is given.
    pub max_chars: usize,
}

pub fn transcript_page(m: &Meeting, transcript: &Transcript, range: &Range) -> TranscriptPage {
    let wanted: BTreeSet<String> = range.speakers.iter().map(|s| s.trim().to_lowercase()).collect();
    let matches = |id: &str| {
        wanted.is_empty() || wanted.contains(&id.to_lowercase()) || wanted.contains(&m.speaker_name(id).to_lowercase())
    };
    let mut lines = String::new();
    let mut count = 0;
    let (mut next_line, mut next_from_ms) = (None, None);
    let candidates = transcript
        .segments
        .iter()
        .enumerate()
        .skip(range.from_line)
        .filter(|(_, s)| s.start_ms >= range.from_ms && range.to_ms.is_none_or(|to| s.start_ms < to))
        .filter(|(_, s)| matches(&s.speaker));
    for (at, segment) in candidates {
        let line = format!("[{}] {}: {}\n", clock(segment.start_ms), m.speaker_name(&segment.speaker), segment.text);
        // Every page holds at least one line, so the next one always starts further on.
        if count > 0 && lines.len() + line.len() > range.max_chars.max(1) {
            (next_line, next_from_ms) = (Some(at), Some(segment.start_ms));
            break;
        }
        lines.push_str(&line);
        count += 1;
    }
    TranscriptPage {
        id: m.uid(),
        title: m.meta.title.clone(),
        lines,
        line_count: count,
        total_lines: transcript.segments.len(),
        next_line,
        next_from_ms,
    }
}

/// `12:04`, or `1:02:04` past an hour.
pub fn clock(ms: u64) -> String {
    let seconds = ms / 1000;
    match seconds / 3600 {
        0 => format!("{:02}:{:02}", seconds / 60, seconds % 60),
        hours => format!("{hours}:{:02}:{:02}", seconds / 60 % 60, seconds % 60),
    }
}

/// Reads `12:04`, `1:02:04` or a number of seconds, as people write a moment in a meeting.
pub fn parse_clock(text: &str) -> Option<u64> {
    let parts: Vec<u64> = text.trim().split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let seconds = match parts.as_slice() {
        [s] => *s,
        [m, s] if *s < 60 => m.checked_mul(60)?.checked_add(*s)?,
        [h, m, s] if *m < 60 && *s < 60 => h.checked_mul(3600)?.checked_add(m * 60 + s)?,
        _ => return None,
    };
    seconds.checked_mul(1000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Library;
    use crate::stt::Segment;

    fn meeting() -> (tempfile::TempDir, Meeting) {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path().join("Runola")).unwrap();
        let mut m = library.create("Pricing", "2026-11-10T09:00:00-05:00[America/Toronto]".parse().unwrap()).unwrap();
        let said = |speaker: &str, start_ms, text: &str| Segment {
            speaker: speaker.into(),
            start_ms,
            end_ms: start_ms + 500,
            text: text.into(),
        };
        let segments = vec![
            said("s1", 0, "Hi, I'm Priya."),
            said(YOU, 4_000, "Thanks Priya. Twelve dollars?"),
            said("s2", 3_700_000, "Agreed."),
        ];
        m.set_transcript(&Transcript { engine: "soniox:stt-async-v6".into(), segments }).unwrap();
        m.set_notes("- $12?").unwrap();
        (tmp, m)
    }

    #[test]
    fn a_summary_has_no_paths() {
        let (tmp, m) = meeting();
        let json = serde_json::to_string(&summary(&m)).unwrap();
        assert!(!json.contains(tmp.path().to_str().unwrap()), "{json}");
        let s = summary(&m);
        assert_eq!(
            (s.folder.as_str(), s.started_at.as_str()),
            ("2026-11-10 09.00 Pricing", "2026-11-10T09:00:00-05:00")
        );
        assert!(s.has_transcript && !s.has_notes);
        assert!(json.contains("\"status\":\"transcribed\""), "{json}");
    }

    #[test]
    fn detail_lists_speakers_with_suggestions() {
        let (_tmp, m) = meeting();
        let d = detail(&m).unwrap();
        let ids: Vec<&str> = d.speakers.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["s1", "you", "s2"]);
        assert_eq!(d.speakers[0].suggested.as_ref().map(|s| s.name.as_str()), Some("Priya"));
        assert!(d.speakers[1].named && !d.speakers[0].named);
        assert_eq!((d.my_notes.as_str(), d.transcript_lines), ("- $12?", 3));
    }

    #[test]
    fn pages_stop_at_the_size_and_say_where_to_go_on() {
        let (_tmp, m) = meeting();
        let t = m.transcript().unwrap().unwrap();
        let first = transcript_page(&m, &t, &Range { max_chars: 30, ..Range::default() });
        assert_eq!((first.line_count, first.next_line, first.next_from_ms), (1, Some(1), Some(4_000)));
        assert_eq!(first.lines, "[00:00] Speaker 1: Hi, I'm Priya.\n");
        let rest = transcript_page(&m, &t, &Range { from_line: 1, max_chars: 10_000, ..Range::default() });
        assert_eq!((rest.line_count, rest.next_line), (2, None));
        assert!(rest.lines.ends_with("[1:01:40] Speaker 2: Agreed.\n"), "{}", rest.lines);
        let you =
            transcript_page(&m, &t, &Range { speakers: vec!["YOU".into()], max_chars: 10_000, ..Range::default() });
        assert_eq!(you.line_count, 1);
        // Lines said at the same moment, each too long to share a page, still each get one.
        let mut same = t.clone();
        same.segments.iter_mut().for_each(|s| s.start_ms = 5_000);
        let (mut seen, mut from_line) = (0, 0);
        loop {
            let page = transcript_page(&m, &same, &Range { from_line, max_chars: 1, ..Range::default() });
            seen += page.line_count;
            assert!(seen <= 3, "pages go on");
            match page.next_line {
                Some(next) => from_line = next,
                None => break,
            }
        }
        assert_eq!(seen, 3);
    }

    #[test]
    fn clocks_read_both_ways() {
        assert_eq!((clock(64_000), clock(3_724_000)), ("01:04".to_string(), "1:02:04".to_string()));
        assert_eq!(parse_clock("1:02:04"), Some(3_724_000));
        assert_eq!(parse_clock("12:04"), Some(724_000));
        assert_eq!(parse_clock("90"), Some(90_000));
        assert_eq!(parse_clock("1:75"), None);
        assert_eq!(parse_clock("soon"), None);
        assert_eq!(parse_clock("99999999999999999:00:00"), None, "too far to be a moment");
    }
}
