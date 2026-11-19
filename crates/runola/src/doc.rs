//! The finished notes, read from the Markdown the notes model writes: `##` sections of bullet
//! points, with the words that came from your own notes in `**bold**` and, at the end of each
//! point, the moments in the transcript it was drawn from: `[12:20]` or `[12:20, 14:05]`.
//!
//! The times are read leniently, since models write them loosely or not at all: a point without
//! them is still a point, and brackets that aren't times stay in the text.

/// A stretch of text that either came from your notes or was added from the transcript.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub yours: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bullet,
    Paragraph,
}

/// A point or a paragraph, without the times it cites.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    pub runs: Vec<Run>,
    /// The moments it was drawn from, in milliseconds into the meeting, in the order written.
    pub at: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Section {
    /// Empty for text that comes before the first heading.
    pub heading: String,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Doc {
    pub sections: Vec<Section>,
    /// Whether any of it is marked as yours. Without that there is nothing to tell apart.
    pub marked: bool,
}

impl Doc {
    pub fn is_empty(&self) -> bool {
        self.sections.iter().all(|s| s.blocks.is_empty())
    }

    /// Every block, in order.
    pub fn blocks(&self) -> impl Iterator<Item = &Block> {
        self.sections.iter().flat_map(|s| &s.blocks)
    }

    /// Whether any block cites a moment.
    pub fn cited(&self) -> bool {
        self.blocks().any(|b| !b.at.is_empty())
    }
}

/// Reads the notes of a meeting `length_ms` long; times past its end are dropped. `None` keeps
/// every time, for a meeting whose length isn't known.
pub fn parse(markdown: &str, length_ms: Option<u64>) -> Doc {
    let mut doc = Doc::default();
    for line in markdown.lines() {
        let indented = line.starts_with([' ', '\t']);
        let text = line.trim();
        if text.is_empty() || text.chars().all(|c| matches!(c, '-' | '*' | '_')) && text.len() >= 3 {
            continue;
        }
        if let Some(heading) = text.strip_prefix('#') {
            let (heading, _) = cites(heading.trim_start_matches('#').trim());
            doc.sections.push(Section { heading: unmarked(&heading), blocks: Vec::new() });
            continue;
        }
        if doc.sections.is_empty() {
            doc.sections.push(Section::default());
        }
        let blocks = &mut doc.sections.last_mut().expect("a section was just ensured").blocks;
        let (kind, text) = match bullet(text) {
            Some(item) => (Some(Kind::Bullet), item),
            // A wrapped line belongs to the point above it.
            None if indented && !blocks.is_empty() => (None, text),
            None => (Some(Kind::Paragraph), text),
        };
        let (text, times) = cites(text);
        let times = times.into_iter().filter(|ms| length_ms.is_none_or(|length| *ms <= length));
        match kind {
            Some(kind) => blocks.push(Block { kind, runs: runs(&text), at: Vec::new() }),
            None => {
                let above = &mut blocks.last_mut().expect("checked non-empty").runs;
                above.push(Run { text: " ".into(), yours: false });
                above.extend(runs(&text));
            }
        }
        let at = &mut blocks.last_mut().expect("a block was just added or extended").at;
        for ms in times {
            if !at.contains(&ms) {
                at.push(ms);
            }
        }
    }
    let marked = doc.blocks().flat_map(|b| &b.runs).any(|r| r.yours);
    doc.marked = marked;
    doc
}

/// The text of a list item, if the line is one: `- x`, `* x`, `+ x`, `3. x`, `- [ ] x`.
fn bullet(text: &str) -> Option<&str> {
    let item = match text.strip_prefix(['-', '*', '+']) {
        Some(rest) if rest.starts_with(' ') => rest.trim_start(),
        _ => {
            let digits = text.bytes().take_while(u8::is_ascii_digit).count();
            let rest = text.get(digits..)?.strip_prefix(['.', ')'])?;
            if digits == 0 || !rest.starts_with(' ') {
                return None;
            }
            rest.trim_start()
        }
    };
    Some(item.strip_prefix("[ ] ").or_else(|| item.strip_prefix("[x] ")).unwrap_or(item))
}

/// Takes the times a line cites out of it, wherever the model put them: `… later [12:20].`,
/// `**Ship Friday [12:20]**`, `[12:20][14:05]`, `[12:04] Priya …`. A bracket counts only when
/// all of it is times, so a footnote or a link stays; a line that would be left with nothing
/// to read keeps its brackets.
fn cites(text: &str) -> (String, Vec<u64>) {
    let mut out = String::with_capacity(text.len());
    let mut times = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let Some(close) = after.find(']') else { break };
        let link = after[close + 1..].starts_with('(');
        match clock_list(&after[..close]).filter(|_| !link) {
            Some(group) => {
                // The space before a tag goes with it.
                out.push_str(rest[..open].trim_end());
                times.extend(group);
                rest = &after[close + 1..];
            }
            None => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    if times.is_empty() {
        return (text.to_string(), times);
    }
    // A tag that was all a bold run held leaves the empty pair behind.
    let out = out.replace("****", "");
    let out = out.trim();
    if !out.chars().any(char::is_alphanumeric) {
        return (text.to_string(), Vec::new());
    }
    (out.to_string(), times)
}

/// The times between a tag's brackets, in milliseconds: `12:20`, `12:20, 14:05`, `1:02:05`,
/// `12:20–14:05`. `None` unless all of it is times; a bare number is a footnote, not a time.
fn clock_list(inner: &str) -> Option<Vec<u64>> {
    let times: Vec<u64> = inner
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '-' | '–' | '—' | '&' | '/'))
        .filter(|token| !token.is_empty())
        .map(|token| token.contains(':').then(|| runola_core::api::parse_clock(token)).flatten())
        .collect::<Option<_>>()?;
    (!times.is_empty()).then_some(times)
}

/// Splits a line on `**`: what is inside a pair is yours.
fn runs(text: &str) -> Vec<Run> {
    let parts: Vec<&str> = text.split("**").collect();
    // An odd `**` has no partner, so it is not markup.
    if parts.len().is_multiple_of(2) {
        return vec![Run { text: text.to_string(), yours: false }];
    }
    parts
        .into_iter()
        .enumerate()
        .filter(|(_, part)| !part.is_empty())
        .map(|(i, part)| Run { text: part.to_string(), yours: i % 2 == 1 })
        .collect()
}

fn unmarked(text: &str) -> String {
    text.replace("**", "")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yours(text: &str) -> Run {
        Run { text: text.into(), yours: true }
    }

    fn added(text: &str) -> Run {
        Run { text: text.into(), yours: false }
    }

    fn point(runs: Vec<Run>) -> Block {
        Block { kind: Kind::Bullet, runs, at: Vec::new() }
    }

    fn paragraph(runs: Vec<Run>) -> Block {
        Block { kind: Kind::Paragraph, runs, at: Vec::new() }
    }

    fn cited(block: Block, at: &[u64]) -> Block {
        Block { at: at.to_vec(), ..block }
    }

    /// The one block of `markdown`, read for a meeting two hours long.
    fn only(markdown: &str) -> Block {
        let doc = parse(markdown, Some(7_200_000));
        let blocks: Vec<&Block> = doc.blocks().collect();
        assert_eq!(blocks.len(), 1, "{markdown:?}");
        blocks[0].clone()
    }

    #[test]
    fn sections_and_points_with_your_words_marked() {
        let doc = parse(
            "## Pricing\n- **$12 per seat** at launch.\n- Monthly comes later.\n\n## Action items\n1. Priya: confirm margin\n",
            None,
        );
        assert!(doc.marked);
        assert!(!doc.cited());
        assert_eq!(
            doc.sections,
            [
                Section {
                    heading: "Pricing".into(),
                    blocks: vec![
                        point(vec![yours("$12 per seat"), added(" at launch.")]),
                        point(vec![added("Monthly comes later.")]),
                    ],
                },
                Section { heading: "Action items".into(), blocks: vec![point(vec![added("Priya: confirm margin")])] },
            ]
        );
    }

    #[test]
    fn text_before_a_heading_and_wrapped_lines_are_kept() {
        let doc =
            parse("Short call about the launch.\n\n- **Ship Friday**\n  if QA signs off\n* [ ] Book the room\n", None);
        assert_eq!(
            doc.sections,
            [Section {
                heading: String::new(),
                blocks: vec![
                    paragraph(vec![added("Short call about the launch.")]),
                    point(vec![yours("Ship Friday"), added(" "), added("if QA signs off")]),
                    point(vec![added("Book the room")]),
                ],
            }]
        );
    }

    #[test]
    fn notes_without_bold_are_unmarked_and_stray_asterisks_survive() {
        let doc = parse("## Notes\n- Rated 4** by the team\n---\n", None);
        assert!(!doc.marked);
        assert_eq!(doc.sections[0].blocks, [point(vec![added("Rated 4** by the team")])]);
        assert!(parse("\n\n", None).is_empty());
    }

    #[test]
    fn bold_in_a_heading_is_dropped_and_dates_are_not_list_items() {
        let doc = parse("### **Decisions**\n2026 was the plan.\n", None);
        assert_eq!(doc.sections[0].heading, "Decisions");
        assert_eq!(doc.sections[0].blocks, [paragraph(vec![added("2026 was the plan.")])]);
    }

    #[test]
    fn times_at_the_end_of_a_point_are_read_and_taken_out() {
        assert_eq!(only("- Monthly comes later [12:20]"), cited(point(vec![added("Monthly comes later")]), &[740_000]));
        assert_eq!(
            only("- Monthly comes later [12:20, 14:05]"),
            cited(point(vec![added("Monthly comes later")]), &[740_000, 845_000])
        );
        assert_eq!(
            only("- Launch on the 9th [1:02:05]"),
            cited(point(vec![added("Launch on the 9th")]), &[3_725_000]),
            "past an hour"
        );
        assert_eq!(
            only("Short call about the launch. [00:42]"),
            cited(paragraph(vec![added("Short call about the launch.")]), &[42_000]),
            "a paragraph cites too"
        );
        let doc = parse("## Pricing\n- **$12 per seat** at launch [00:42]\n- Monthly later\n", None);
        assert!(doc.cited() && doc.marked);
        assert_eq!(doc.sections[0].blocks[1].at, [] as [u64; 0], "a point without times has none");
    }

    #[test]
    fn times_written_loosely_are_still_read() {
        let monthly = |at: &[u64]| cited(point(vec![added("Monthly comes later.")]), at);
        // After the full stop, before it, in two brackets, with other separators, as a range.
        assert_eq!(only("- Monthly comes later. [12:20]"), monthly(&[740_000]));
        assert_eq!(only("- Monthly comes later [12:20]."), monthly(&[740_000]));
        assert_eq!(only("- Monthly comes later. [12:20] [14:05]"), monthly(&[740_000, 845_000]));
        assert_eq!(only("- Monthly comes later. [12:20][14:05]"), monthly(&[740_000, 845_000]));
        assert_eq!(only("- Monthly comes later. [12:20; 14:05]"), monthly(&[740_000, 845_000]));
        assert_eq!(only("- Monthly comes later. [12:20–14:05]"), monthly(&[740_000, 845_000]));
        assert_eq!(only("- Monthly comes later. [ 12:20 ,14:05 ]"), monthly(&[740_000, 845_000]));
        assert_eq!(only("- Monthly comes later. [12:20, 12:20]"), monthly(&[740_000]), "each once");
        // At the start, as the notes on a long transcript's parts are written.
        assert_eq!(only("- [12:20] Monthly comes later."), monthly(&[740_000]));
        // In the middle, one for each half.
        assert_eq!(
            only("- Annual now [00:42]; monthly later [12:20]."),
            cited(point(vec![added("Annual now; monthly later.")]), &[42_000, 740_000])
        );
        // On the wrapped line of a point.
        assert_eq!(
            only("- Monthly comes later\n  if churn looks fine [12:20]"),
            cited(point(vec![added("Monthly comes later"), added(" "), added("if churn looks fine")]), &[740_000])
        );
    }

    #[test]
    fn times_inside_and_beside_bold_leave_the_bold_alone() {
        assert_eq!(only("- **Ship Friday [12:20]**"), cited(point(vec![yours("Ship Friday")]), &[740_000]));
        assert_eq!(only("- **Ship Friday** [12:20]"), cited(point(vec![yours("Ship Friday")]), &[740_000]));
        assert_eq!(
            only("- **Ship Friday [12:20]** if QA signs off [14:05]."),
            cited(point(vec![yours("Ship Friday"), added(" if QA signs off.")]), &[740_000, 845_000])
        );
        assert_eq!(
            only("- **Ship Friday** **[12:20]**"),
            cited(point(vec![yours("Ship Friday")]), &[740_000]),
            "a bold tag leaves no markup"
        );
        // A heading that cites keeps only its words.
        let doc = parse("## **Pricing** [12:20]\n- Twelve a seat\n", None);
        assert_eq!(doc.sections[0].heading, "Pricing");
    }

    #[test]
    fn brackets_that_are_not_times_stay() {
        for line in [
            "- See the spec [1]",
            "- Rollout [phase 2]",
            "- Ask Priya [12:20 or so]",
            "- Agenda in [the doc](https://example.com/12:20)",
            "- Read [12:20](https://example.com) first",
            "- Starts at [9:61]",
            "- Unclosed [12:20",
            "- Empty []",
            "- Seconds only [740]",
        ] {
            let block = only(line);
            assert_eq!(block.at, [] as [u64; 0], "{line}");
            assert_eq!(block.runs, [added(&line[2..])], "{line}");
        }
        assert_eq!(only("- [12:20]").runs, [added("[12:20]")], "nothing would be left to read");
        assert_eq!(only("- [ ] [12:20]").runs, [added("[12:20]")], "nor after a checkbox");
    }

    #[test]
    fn times_past_the_end_of_the_meeting_are_dropped() {
        let doc = parse("- Twelve a seat [00:42, 47:10, 47:11, 3:00:00]\n- Monthly [99:00]\n", Some(2_830_000));
        let blocks: Vec<&Block> = doc.blocks().collect();
        assert_eq!(blocks[0].at, [42_000, 2_830_000], "up to the end and no further");
        assert_eq!(blocks[0].runs, [added("Twelve a seat")]);
        assert_eq!(blocks[1].at, [] as [u64; 0]);
        assert_eq!(blocks[1].runs, [added("Monthly")], "the tag still goes");
        assert!(!parse("- Monthly [99:00]\n", Some(60_000)).cited());
        assert!(parse("- Monthly [99:00]\n", None).cited(), "a meeting of unknown length keeps them");
    }
}
