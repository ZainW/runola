//! The finished notes, read from the Markdown the notes model writes: `##` sections of bullet
//! points, with the words that came from your own notes in `**bold**`.

/// A stretch of text that either came from your notes or was added from the transcript.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub yours: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Bullet(Vec<Run>),
    Paragraph(Vec<Run>),
}

impl Block {
    pub fn runs(&self) -> &[Run] {
        match self {
            Block::Bullet(runs) | Block::Paragraph(runs) => runs,
        }
    }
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
}

pub fn parse(markdown: &str) -> Doc {
    let mut doc = Doc::default();
    for line in markdown.lines() {
        let indented = line.starts_with([' ', '\t']);
        let text = line.trim();
        if text.is_empty() || text.chars().all(|c| matches!(c, '-' | '*' | '_')) && text.len() >= 3 {
            continue;
        }
        if let Some(heading) = text.strip_prefix('#') {
            let heading = heading.trim_start_matches('#').trim();
            doc.sections.push(Section { heading: unmarked(heading), blocks: Vec::new() });
            continue;
        }
        if doc.sections.is_empty() {
            doc.sections.push(Section::default());
        }
        let blocks = &mut doc.sections.last_mut().expect("a section was just ensured").blocks;
        match bullet(text) {
            Some(item) => blocks.push(Block::Bullet(runs(item))),
            // A wrapped line belongs to the point above it.
            None if indented && !blocks.is_empty() => {
                let (Block::Bullet(above) | Block::Paragraph(above)) = blocks.last_mut().expect("checked non-empty");
                above.push(Run { text: " ".into(), yours: false });
                above.extend(runs(text));
            }
            None => blocks.push(Block::Paragraph(runs(text))),
        }
    }
    doc.marked = doc.sections.iter().flat_map(|s| &s.blocks).flat_map(Block::runs).any(|r| r.yours);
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

    fn yours(text: &str) -> Run {
        Run { text: text.into(), yours: true }
    }

    fn added(text: &str) -> Run {
        Run { text: text.into(), yours: false }
    }

    #[test]
    fn sections_and_points_with_your_words_marked() {
        let doc = parse(
            "## Pricing\n- **$12 per seat** at launch.\n- Monthly comes later.\n\n## Action items\n1. Priya: confirm margin\n",
        );
        assert!(doc.marked);
        assert_eq!(
            doc.sections,
            [
                Section {
                    heading: "Pricing".into(),
                    blocks: vec![
                        Block::Bullet(vec![yours("$12 per seat"), added(" at launch.")]),
                        Block::Bullet(vec![added("Monthly comes later.")]),
                    ],
                },
                Section {
                    heading: "Action items".into(),
                    blocks: vec![Block::Bullet(vec![added("Priya: confirm margin")])]
                },
            ]
        );
    }

    #[test]
    fn text_before_a_heading_and_wrapped_lines_are_kept() {
        let doc = parse("Short call about the launch.\n\n- **Ship Friday**\n  if QA signs off\n* [ ] Book the room\n");
        assert_eq!(
            doc.sections,
            [Section {
                heading: String::new(),
                blocks: vec![
                    Block::Paragraph(vec![added("Short call about the launch.")]),
                    Block::Bullet(vec![yours("Ship Friday"), added(" "), added("if QA signs off")]),
                    Block::Bullet(vec![added("Book the room")]),
                ],
            }]
        );
    }

    #[test]
    fn notes_without_bold_are_unmarked_and_stray_asterisks_survive() {
        let doc = parse("## Notes\n- Rated 4** by the team\n---\n");
        assert!(!doc.marked);
        assert_eq!(doc.sections[0].blocks, [Block::Bullet(vec![added("Rated 4** by the team")])]);
        assert!(parse("\n\n").is_empty());
    }

    #[test]
    fn bold_in_a_heading_is_dropped_and_dates_are_not_list_items() {
        let doc = parse("### **Decisions**\n2026 was the plan.\n");
        assert_eq!(doc.sections[0].heading, "Decisions");
        assert_eq!(doc.sections[0].blocks, [Block::Paragraph(vec![added("2026 was the plan.")])]);
    }
}
