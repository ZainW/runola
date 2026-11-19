//! A meeting as a document to copy or save: its title and date, the notes, and if asked for,
//! the transcript. The window and `runola export` both write it here, so they read the same.
//!
//! The notes keep the moments each point cites, `[12:20]`, as the transcript writes them: they
//! read as times anywhere the Markdown is pasted, and lead back to the transcript when it is
//! included.

use crate::store::Meeting;

/// What a meeting is exported from.
pub struct Export {
    pub title: String,
    /// When it was, as people read it: "Tue 10 Nov 2026 · 14:00".
    pub date: String,
    pub minutes: u64,
    /// The finished notes in Markdown; empty when there are none.
    pub notes: String,
    /// What you typed during the meeting, used when there are no finished notes.
    pub mine: String,
    /// What was said, if it is to be included.
    pub transcript: Option<Vec<Line>>,
}

/// A line of the transcript.
pub struct Line {
    pub at_ms: u64,
    pub name: String,
    pub text: String,
}

impl Export {
    /// A meeting from the library, with its transcript if `transcript`.
    pub fn of(meeting: &Meeting, transcript: bool) -> anyhow::Result<Export> {
        let lines = match transcript {
            true => Some(
                meeting
                    .transcript()?
                    .map(|t| t.segments)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|s| Line { at_ms: s.start_ms, name: meeting.speaker_name(&s.speaker), text: s.text })
                    .collect(),
            ),
            false => None,
        };
        Ok(Export {
            title: meeting.meta.title.clone(),
            date: meeting.meta.started_at.strftime("%a %-d %b %Y · %H:%M").to_string(),
            minutes: meeting.meta.duration_ms.div_ceil(60_000),
            notes: meeting.enhanced()?.unwrap_or_default(),
            mine: meeting.notes()?,
            transcript: lines,
        })
    }

    /// Markdown: the title as a heading, the date under it, then the notes and the transcript.
    pub fn markdown(&self) -> String {
        let mut out = format!("# {}\n\n{}\n", self.title.trim(), self.when());
        let notes = self.notes.trim();
        if !notes.is_empty() {
            out.push_str(&format!("\n{notes}\n"));
        } else if !self.mine.trim().is_empty() {
            out.push_str(&format!("\n## My notes\n\n{}\n", self.mine.trim()));
        }
        if let Some(lines) = self.transcript.as_ref().filter(|lines| !lines.is_empty()) {
            out.push_str("\n## Transcript\n");
            for line in lines {
                out.push_str(&format!(
                    "\n**[{}] {}:** {}\n",
                    crate::api::clock(line.at_ms),
                    line.name,
                    line.text.trim()
                ));
            }
        }
        out
    }

    /// Plain text: the Markdown without its markup, for pasting where it would show.
    pub fn text(&self) -> String {
        let mut out = format!("{}\n{}\n", self.title.trim(), self.when());
        let notes = if self.notes.trim().is_empty() { self.mine.trim() } else { self.notes.trim() };
        if !notes.is_empty() {
            out.push('\n');
            for line in notes.lines() {
                let line = line.replace("**", "");
                match line.trim_start().strip_prefix('#') {
                    Some(heading) => {
                        if !out.ends_with("\n\n") {
                            out.push('\n');
                        }
                        out.push_str(&format!("{}\n", heading.trim_start_matches('#').trim()));
                    }
                    None => out.push_str(&format!("{line}\n")),
                }
            }
        }
        if let Some(lines) = self.transcript.as_ref().filter(|lines| !lines.is_empty()) {
            out.push_str("\nTranscript\n");
            for line in lines {
                out.push_str(&format!("[{}] {}: {}\n", crate::api::clock(line.at_ms), line.name, line.text.trim()));
            }
        }
        out
    }

    /// A file name for it: the title, without characters file systems refuse.
    pub fn file_name(&self, extension: &str) -> String {
        let name: String =
            self.title.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { ' ' } else { c }).collect();
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        format!("{}.{extension}", if name.is_empty() { "Meeting" } else { name.as_str() })
    }

    fn when(&self) -> String {
        match self.minutes {
            0 => self.date.clone(),
            m if m >= 60 => format!("{} · {} h {} min", self.date, m / 60, m % 60),
            m => format!("{} · {m} min", self.date),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn export(transcript: bool) -> Export {
        Export {
            title: "Pricing call".into(),
            date: "Tue 10 Nov 2026 · 14:00".into(),
            minutes: 47,
            notes: "## Pricing\n- **$12 per seat**, annual only [00:42]\n".into(),
            mine: "12/seat?".into(),
            transcript: transcript.then(|| {
                vec![
                    Line { at_ms: 42_000, name: "Priya".into(), text: "Twelve a seat.".into() },
                    Line { at_ms: 3_725_000, name: "You".into(), text: " Agreed. ".into() },
                ]
            }),
        }
    }

    #[test]
    fn markdown_has_a_header_the_notes_and_the_transcript_if_asked() {
        assert_eq!(
            export(false).markdown(),
            "# Pricing call\n\nTue 10 Nov 2026 · 14:00 · 47 min\n\n## Pricing\n- **$12 per seat**, annual only [00:42]\n"
        );
        let both = export(true).markdown();
        assert!(
            both.ends_with("## Transcript\n\n**[00:42] Priya:** Twelve a seat.\n\n**[1:02:05] You:** Agreed.\n"),
            "{both}"
        );
        // Without finished notes, your own stand in.
        let mine = Export { notes: String::new(), ..export(false) }.markdown();
        assert!(mine.ends_with("\n## My notes\n\n12/seat?\n"), "{mine}");
    }

    #[test]
    fn text_has_no_markup() {
        assert_eq!(
            export(true).text(),
            "Pricing call\nTue 10 Nov 2026 · 14:00 · 47 min\n\nPricing\n- $12 per seat, annual only [00:42]\n\nTranscript\n[00:42] Priya: Twelve a seat.\n[1:02:05] You: Agreed.\n"
        );
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(export(false).file_name("md"), "Pricing call.md");
        let odd = Export { title: "Q1: a/b  review?".into(), ..export(false) };
        assert_eq!(odd.file_name("md"), "Q1 a b review.md");
        assert_eq!(Export { title: " / ".into(), ..export(false) }.file_name("txt"), "Meeting.txt");
    }
}
