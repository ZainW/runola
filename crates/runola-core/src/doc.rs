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
            let (heading, _) = cites(heading.trim_start_matches('#').trim(), length_ms, false);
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
        let (text, times) = cites(text, length_ms, kind.is_none());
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
    doc.marked = doc.sections.iter().flat_map(|s| &s.blocks).flat_map(|b| &b.runs).any(|r| r.yours);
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
/// all of it is times and one of them is inside the meeting (`length_ms`), so a footnote, a
/// link or a clock time stays. A line that would be left with nothing to read keeps its
/// brackets, unless it is the wrapped end of a point (`wrapped`), which the point reads for it.
fn cites(text: &str, length_ms: Option<u64>, wrapped: bool) -> (String, Vec<u64>) {
    let mut out = String::with_capacity(text.len());
    let mut times = Vec::new();
    let mut rest = text;
    while let Some(open) = find_open(rest) {
        let after = &rest[open + 1..];
        // A tag is short; looking no further than that, or past the next `[`, keeps a line of
        // stray brackets from being read over and over.
        let close =
            after.bytes().take(MAX_TAG).position(|b| b == b']' || b == b'[').filter(|&i| after.as_bytes()[i] == b']');
        let link = close.is_some_and(|close| after[close + 1..].starts_with('('));
        let group = close.filter(|_| !link).and_then(|close| clock_list(&after[..close])).map(|group| {
            group.into_iter().filter(|ms| length_ms.is_none_or(|length| *ms <= length)).collect::<Vec<_>>()
        });
        match (close, group) {
            (Some(close), Some(group)) if !group.is_empty() => {
                times.extend(group);
                // The space before a tag goes with it.
                out.push_str(&rest[..open]);
                out.truncate(out.trim_end().len());
                rest = join(&mut out, &after[close + 1..]);
            }
            _ => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    if times.is_empty() {
        return (text.to_string(), times);
    }
    let out = out.trim();
    if !wrapped && !out.chars().any(char::is_alphanumeric) {
        return (text.to_string(), Vec::new());
    }
    (out.to_string(), times)
}

/// Where the next `[` is that isn't inside a code span: `` `interval[00:12]` `` is code, and
/// code is literal. A backtick with no partner isn't a span.
fn find_open(text: &str) -> Option<usize> {
    let mut at = 0;
    while let Some(i) = text[at..].find(['[', '`']).map(|i| at + i) {
        if text.as_bytes()[i] == b'[' {
            return Some(i);
        }
        match text[i + 1..].find('`') {
            Some(close) => at = i + 1 + close + 1,
            None => at = i + 1,
        }
    }
    None
}

/// The longest tag read, in bytes: three times past an hour with their separators fit.
const MAX_TAG: usize = 48;

/// Mends the text on either side of a tag just cut out, `out` before it and `rest` after, and
/// returns what of `rest` is still to read. A bold run the tag opened (`**[12:20] Ship**`) loses
/// the space after it; one the tag was all of (`**[12:20]**`) goes; words the tag stood between
/// get a space.
fn join<'a>(out: &mut String, rest: &'a str) -> &'a str {
    let in_bold = out.matches("**").count() % 2 == 1;
    if in_bold && out.ends_with("**") {
        return match rest.strip_prefix("**") {
            Some(after) => {
                out.truncate(out.len() - 2);
                after
            }
            None => rest.trim_start(),
        };
    }
    let closes = in_bold && rest.starts_with("**");
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '*');
    if !closes && word(out.chars().next_back()) && word(rest.chars().next()) {
        out.push(' ');
    }
    rest
}

/// The times between a tag's brackets, in milliseconds: `12:20`, `12:20, 14:05`, `1:02:05`,
/// `12:20–14:05`. `None` unless all of it is times; a bare number is a footnote, not a time.
fn clock_list(inner: &str) -> Option<Vec<u64>> {
    let times: Vec<u64> = inner
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '-' | '–' | '—' | '&' | '/'))
        .filter(|token| !token.is_empty())
        .map(|token| token.contains(':').then(|| crate::api::parse_clock(token)).flatten())
        .collect::<Option<_>>()?;
    (!times.is_empty()).then_some(times)
}

/// A line of your own notes that starts with the time it was written, `[13:32] `, as Mark
/// moment leaves it: the time in milliseconds and the words after it. `None` for any other line,
/// including a bracket that isn't all one time.
pub fn marker(line: &str) -> Option<(u64, &str)> {
    let inner = line.trim_start().strip_prefix('[')?;
    let (time, rest) = inner.split_once(']')?;
    let time = time.trim();
    // `[12]` is a footnote and `[12:20, 14:05]` is a point's, neither a moment marked.
    let ms = time.contains(':').then(|| crate::api::parse_clock(time)).flatten()?;
    Some((ms, rest.trim()))
}

/// The marker Mark moment writes at `ms` into the meeting: `[13:32] `.
pub fn marked_at(ms: u64) -> String {
    format!("[{}] ", crate::api::clock(ms))
}

/// Splits a line on `**`: what is inside a pair is yours.
pub fn runs(text: &str) -> Vec<Run> {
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

    #[test]
    fn a_line_that_starts_with_a_time_in_brackets_is_a_marked_moment() {
        assert_eq!(marker("[13:32] pricing??"), Some((812_000, "pricing??")));
        assert_eq!(marker("  [1:02:05]   launch"), Some((3_725_000, "launch")));
        assert_eq!(marker("[13:32]"), Some((812_000, "")), "a marker with nothing after it yet");
        assert_eq!(marker(&marked_at(812_000)), Some((812_000, "")));
        for plain in ["pricing [13:32]", "[1] footnote", "[12:20, 14:05] cited", "[soon] later", "[] x", "- [13:32] x"]
        {
            assert_eq!(marker(plain), None, "{plain}");
        }
    }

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
    fn a_code_span_is_literal_and_keeps_its_brackets() {
        assert_eq!(
            only("- Rename `interval[00:12]` in the config [12:20]"),
            cited(point(vec![added("Rename `interval[00:12]` in the config")]), &[740_000])
        );
        assert_eq!(only("- Use `a[00:12]`").runs, [added("Use `a[00:12]`")]);
        // A backtick with no partner opens nothing.
        assert_eq!(only("- It’s a ` mark [12:20]"), cited(point(vec![added("It’s a ` mark")]), &[740_000]));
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
        assert_eq!(blocks[1].runs, [added("Monthly [99:00]")], "with no time inside the meeting, it is text");
        let doc = parse("- Follow-up call moved to [16:00]\n", Some(900_000));
        assert_eq!(doc.blocks().next().unwrap().runs, [added("Follow-up call moved to [16:00]")], "a clock time");
        assert!(!doc.cited());
        assert!(parse("- Monthly [99:00]\n", None).cited(), "a meeting of unknown length keeps them");
    }

    #[test]
    fn a_time_alone_on_a_wrapped_line_belongs_to_its_point() {
        assert_eq!(
            only("- Monthly billing later\n  [12:20]"),
            cited(point(vec![added("Monthly billing later"), added(" ")]), &[740_000])
        );
    }

    #[test]
    fn cutting_a_tag_out_mends_the_bold_around_it_and_nothing_else() {
        assert_eq!(
            only("- **Ship**[12:20]**Friday**"),
            cited(point(vec![yours("Ship"), added(" "), yours("Friday")]), &[740_000]),
            "words the tag stood between keep a space"
        );
        assert_eq!(
            only("- Rated 4**** by the team [01:00]"),
            cited(only("- Rated 4**** by the team"), &[60_000]),
            "asterisks elsewhere read as they would without the tag"
        );
        assert_eq!(only("- **[12:20] Ship Friday**"), cited(point(vec![yours("Ship Friday")]), &[740_000]));
        assert_eq!(
            only("- Ship [12:20]Friday"),
            cited(point(vec![added("Ship Friday")]), &[740_000]),
            "a tag between words leaves one space"
        );
    }

    #[test]
    fn a_line_of_stray_brackets_is_read_quickly() {
        let line = format!("- {}] Ship [12:20]", "[".repeat(40_000));
        let started = std::time::Instant::now();
        let block = only(&line);
        assert!(started.elapsed() < std::time::Duration::from_secs(1), "{:?}", started.elapsed());
        assert_eq!(block.at, [740_000]);
        assert_eq!(only(&format!("- Ship [{}12:20]", " ".repeat(60))).at, [] as [u64; 0], "too long for a tag");
    }
}
