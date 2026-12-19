//! A meeting as a document to copy or save: its title and date, the notes, and if asked for,
//! the transcript. The window and `runola export` both write it here, so they read the same.
//!
//! The notes keep the moments each point cites, `[12:20]`, as the transcript writes them: they
//! read as times anywhere the Markdown is pasted, and lead back to the transcript when it is
//! included.

use crate::action_items;
use crate::doc::{self, Doc, Kind};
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

    /// The finished notes as a recap to paste into an email or a chat: the title and date, the
    /// headings as plain lines, the points as "• …", with no times, no bold, no transcript and
    /// none of your own notes. Action items are "• Owner: task", those done left out; `done`
    /// says which of them are, in the order the notes have them, and without it the ticks in
    /// the notes decide. `length_ms` and `names` are as for [`doc::parse`] and
    /// [`action_items::read`]. `None` when there are no finished notes.
    pub fn recap(&self, length_ms: Option<u64>, names: &[&str], done: Option<&[bool]>) -> Option<String> {
        let notes = self.notes.trim();
        if notes.is_empty() {
            return None;
        }
        let found = action_items::read_within(notes, names, length_ms);
        let lines: Vec<&str> = notes.lines().collect();
        let part = |range: std::ops::Range<usize>| doc::parse(&lines[range].join("\n"), length_ms);
        let mut out = format!("{}\n{}\n", self.title.trim(), self.when());
        if found.items.is_empty() {
            write_doc(&mut out, &part(0..lines.len()));
            return Some(out);
        }
        let ticked =
            |i: usize, item: &action_items::Item| done.and_then(|done| done.get(i).copied()).unwrap_or(item.ticked);
        let mut from = 0;
        // Which of the items are in the section being written: they come in order, so each
        // section has the next few, as many as reading the section by itself finds.
        let mut first = 0;
        for section in &found.sections {
            write_doc(&mut out, &part(from..section.start.max(from)));
            let own = action_items::read_within(&lines[section.clone()].join("\n"), names, length_ms).items.len();
            let items = found.items.get(first..first + own).unwrap_or_default();
            let open: Vec<&action_items::Item> =
                items.iter().enumerate().filter(|(i, item)| !ticked(first + i, item)).map(|(_, item)| item).collect();
            first += own;
            // What the section says that isn't a point: a closing line, a paragraph between
            // items. It stays when every item is done.
            let said: Vec<String> = lines[section.clone()]
                .iter()
                .filter_map(|line| closing_words(line))
                .map(|words| part_of(&words, length_ms))
                .filter(|said| !said.is_empty())
                .collect();
            if !open.is_empty() || !said.is_empty() {
                let title = part(section.start..section.start + 1).sections.into_iter().next().map(|s| {
                    if s.heading.is_empty() {
                        s.blocks.first().map(|b| block_text(&b.runs)).unwrap_or_default()
                    } else {
                        s.heading
                    }
                });
                write_heading(&mut out, title.as_deref().unwrap_or("Action items").trim_end_matches(':'));
                for item in &open {
                    out.push_str(&format!("• {}\n", item.line().trim()));
                    for detail in item.detail.iter().filter(|d| !d.trim().is_empty()) {
                        out.push_str(&format!("  – {}\n", detail.trim()));
                    }
                }
                for said in said {
                    out.push_str(&format!("{said}\n"));
                }
            }
            from = section.end;
        }
        write_doc(&mut out, &part(from.min(lines.len())..lines.len()));
        Some(out)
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

/// A line of an action items section that is neither a point, a heading, a label nor wrapped
/// from the line above: a closing remark. `None` for the rest.
fn closing_words(line: &str) -> Option<String> {
    let text = line.trim();
    let plain = text.replace("**", "");
    let plain = plain.trim();
    let bullet = text.starts_with(['-', '*', '+', '#', '[', '>', '|'])
        || text.bytes().take_while(u8::is_ascii_digit).count() > 0 && text.contains(['.', ')']);
    let label = plain.ends_with(':') || (text.starts_with("**") && text.ends_with("**"));
    let rule = text.len() >= 3 && text.chars().all(|c| matches!(c, '-' | '*' | '_' | ' '));
    let wrapped = line.starts_with([' ', '\t']);
    (!text.is_empty() && !bullet && !label && !rule && !wrapped).then(|| text.to_string())
}

/// `words` read as notes of a meeting `length_ms` long, as one line: without times or bold.
fn part_of(words: &str, length_ms: Option<u64>) -> String {
    doc::parse(words, length_ms).blocks().map(|b| block_text(&b.runs)).collect::<Vec<_>>().join(" ")
}

/// What a block's runs say, without the bold that marked your own words.
fn block_text(runs: &[doc::Run]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect::<String>().trim().to_string()
}

/// A heading as a plain line, with a blank one before it.
fn write_heading(out: &mut String, heading: &str) {
    if !out.ends_with("\n\n") {
        out.push('\n');
    }
    out.push_str(&format!("{heading}\n"));
}

/// The sections of `doc` as plain lines: headings, then "• " points and paragraphs.
fn write_doc(out: &mut String, doc: &Doc) {
    for section in &doc.sections {
        let heading = section.heading.trim();
        if !heading.is_empty() {
            write_heading(out, heading);
        } else if !section.blocks.is_empty() && !out.ends_with("\n\n") {
            out.push('\n');
        }
        for block in &section.blocks {
            let text = block_text(&block.runs);
            match block.kind {
                Kind::Bullet => out.push_str(&format!("• {text}\n")),
                Kind::Paragraph => out.push_str(&format!("{text}\n")),
            }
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

    /// Notes as a model writes them: times in and beside bold, a bracket that isn't a time, a
    /// ticked action item and an open one.
    fn written() -> Export {
        Export {
            notes: "## Pricing\n- **$12 per seat [00:42]**, annual only\n- Monthly comes later if churn looks fine [12:20, 14:05]\n- Footnote [1] and a call at [99:00] stay\n\nThe call ended on time.\n\n## Action items\n- [x] Priya: confirm the margin [02:51]\n- **Marcus**: dry-run it on staging [12:34]\n- Me: send the SSO timeline\n\n## Risks\n- Launch slips a week\n".into(),
            ..export(true)
        }
    }

    #[test]
    fn a_recap_reads_as_plain_text_to_paste() {
        let want = "Pricing call\nTue 10 Nov 2026 · 14:00 · 47 min\n\nPricing\n• $12 per seat, annual only\n• Monthly comes later if churn looks fine\n• Footnote [1] and a call at [99:00] stay\nThe call ended on time.\n\nAction items\n• Marcus: dry-run it on staging\n• Me: send the SSO timeline\n\nRisks\n• Launch slips a week\n";
        assert_eq!(written().recap(Some(3_000_000), &[], None).unwrap(), want);
        let recap = written().recap(None, &[], None).unwrap();
        assert!(!recap.contains("Transcript") && !recap.contains("12/seat"), "no transcript, no notes of your own");
        assert!(!recap.contains("**") && !recap.contains("[00:42]") && !recap.contains("[12:20"), "{recap}");
    }

    #[test]
    fn a_recap_leaves_out_what_is_ticked_in_the_notes_or_marked_done_beside_them() {
        let by_notes = written().recap(None, &[], None).unwrap();
        assert!(!by_notes.contains("confirm the margin") && by_notes.contains("dry-run"), "{by_notes}");
        // Marked done beside the notes: the library's word wins over the ticks in the notes.
        let marked = written().recap(None, &[], Some(&[false, true, false])).unwrap();
        assert!(marked.contains("confirm the margin") && !marked.contains("dry-run"), "{marked}");
        let all = written().recap(None, &[], Some(&[true, true, true])).unwrap();
        assert!(!all.contains("Action items"), "a section with nothing left says nothing: {all}");
        assert!(all.contains("Risks"), "{all}");
    }

    #[test]
    fn a_recap_keeps_the_words_of_a_section_whose_items_are_all_done() {
        let recap = |notes: &str| Export { notes: notes.into(), ..export(false) }.recap(None, &[], None).unwrap();
        // Every item ticked: the closing line and a paragraph between items stay, under the heading.
        let closing =
            recap("## Action items\n- [x] Priya: a\n\nBetween.\n\n- [x] Me: b\n\nThat is all.\n\n## Risks\n- Slip\n");
        assert!(closing.contains("Action items\nBetween.\nThat is all.\n\nRisks"), "{closing}");
        assert!(!closing.contains("Priya") && !closing.contains("Me: b"), "{closing}");
        // Nothing but ticked items: no section, no heading.
        let none = recap("## Action items\n- [x] Priya: a\n- [x] Me: b\n\n## Risks\n- Slip\n");
        assert!(!none.contains("Action items") && none.contains("Risks"), "{none}");
        // Open items keep their details and the closing line, as before.
        let open = recap("## Action items\n- Priya: a\n  - detail\n- [x] Me: b\n\nBye.\n");
        assert!(open.contains("• Priya: a\n  – detail\nBye.\n") && !open.contains("Me: b"), "{open}");
        // No items at all, only words: the heading stays.
        let words = recap("## Action items\nNone this week.\n\n## Risks\n- Slip\n");
        assert!(words.contains("Action items\nNone this week."), "{words}");
    }

    #[test]
    fn every_action_items_section_keeps_its_own_heading_items_and_words() {
        let recap = |notes: &str, done: Option<&[bool]>| {
            Export { notes: notes.into(), ..export(false) }.recap(None, &[], done).unwrap()
        };
        // Two sections, mixed ticks and prose in each.
        let two = recap(
            "## Action items\n- [x] Priya: a\n- Me: b\n\nFirst closing.\n\n## Risks\n- Slip\n\n## Next steps\n- Marcus: c\n- [x] Me: d\n\nSecond closing.\n",
            None,
        );
        assert!(
            two.contains(
                "Action items\n• Me: b\nFirst closing.\n\nRisks\n• Slip\n\nNext steps\n• Marcus: c\nSecond closing.\n"
            ),
            "{two}"
        );
        assert!(!two.contains("Priya") && !two.contains("Me: d"), "{two}");
        // The first ticked out with no words, the second open: the first is gone, heading and all.
        let second = recap("## Action items\n- [x] Priya: a\n\n## Next steps\n- Marcus: c\n", None);
        assert!(!second.contains("Action items") && second.contains("Next steps\n• Marcus: c\n"), "{second}");
        assert!(!second.contains("Priya"), "{second}");
        // Marked done beside the notes, counted across sections.
        let marked = recap("## Action items\n- Priya: a\n\n## Next steps\n- Marcus: c\n", Some(&[false, true]));
        assert!(marked.contains("• Priya: a") && !marked.contains("Marcus"), "{marked}");
        assert!(!marked.contains("Next steps"), "{marked}");
        // The second section's words stay when only the first still has items.
        let words = recap("## Action items\n- Priya: a\n\n## Next steps\n- [x] Marcus: c\n\nNothing else.\n", None);
        assert!(words.contains("Action items\n• Priya: a\n\nNext steps\nNothing else.\n"), "{words}");
        assert!(!words.contains("Marcus"), "{words}");
    }

    #[test]
    fn grouped_action_items_are_filtered_the_same_way_and_what_follows_them_stays() {
        let notes = "## Empty states\n- Too much copy\n\n## Action items\n### Corin\n- [x] cut the copy\n- tidy the screen\n### Priya Raman\n- [x] check with Hamburg\n\n**Risks:**\n- The pilot may slip\n";
        let recap = Export { notes: notes.into(), ..export(false) }.recap(None, &[], None).unwrap();
        assert!(
            recap.contains("Empty states\n• Too much copy\n\nAction items\n• Corin: tidy the screen\n\nRisks:\n• The pilot may slip\n"),
            "{recap}"
        );
        assert!(!recap.contains("Priya") && !recap.contains("cut the copy"), "{recap}");
    }

    #[test]
    fn a_recap_keeps_what_is_not_a_citation_and_drops_what_is() {
        let recap = |notes: &str, length: Option<u64>| {
            Export { notes: notes.into(), ..export(false) }.recap(length, &[], None).unwrap()
        };
        // Code is literal.
        let code = recap("## Config\n- Rename `interval[00:12]` first [00:42]\n", None);
        assert!(code.contains("• Rename `interval[00:12]` first\n"), "{code}");
        // Punctuation after a citation doesn't keep it.
        let after = recap("## Action items\n- Priya: ship it [00:05].\n- Me: call [00:07]!\n", None);
        assert!(after.contains("• Priya: ship it.\n") && after.contains("• Me: call!\n"), "{after}");
        // A time past the end of the meeting is text, in an action item as in a point.
        let past = recap("## Action items\n- Priya: join the call [12:20]\n- Me: ship it [00:05]\n", Some(600_000));
        assert!(past.contains("• Priya: join the call [12:20]\n") && past.contains("• Me: ship it\n"), "{past}");
        let point = recap("## Plan\n- Join the call [12:20]\n", Some(600_000));
        assert!(point.contains("• Join the call [12:20]\n"), "{point}");
        // Details under an item, and a closing line after the list, are said.
        let notes = "## Action items\n- Priya: confirm the margin [00:05]\n  - with finance, by Thursday\n  - **ask** about SSO [00:42]\n- Me: send the timeline\n\nThanks all, that is the list. [00:09]\n\n## Risks\n- Slip\n";
        let said = recap(notes, None);
        assert!(
            said.contains(
                "• Priya: confirm the margin\n  – with finance, by Thursday\n  – ask about SSO\n• Me: send the timeline\nThanks all, that is the list.\n\nRisks\n"
            ),
            "{said}"
        );
    }

    #[test]
    fn a_meeting_without_finished_notes_has_no_recap() {
        assert_eq!(Export { notes: "  \n".into(), ..export(true) }.recap(None, &[], None), None);
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(export(false).file_name("md"), "Pricing call.md");
        let odd = Export { title: "Q1: a/b  review?".into(), ..export(false) };
        assert_eq!(odd.file_name("md"), "Q1 a b review.md");
        assert_eq!(Export { title: " / ".into(), ..export(false) }.file_name("txt"), "Meeting.txt");
    }
}
