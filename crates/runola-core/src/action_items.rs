//! The action items at the end of a meeting's finished notes, and which of them are done.
//!
//! The notes model ends the notes with a `## Action items` section of bullets, owner first
//! (`- Priya: confirm the margin`). Ticking one off is kept beside the notes, in
//! `action-items.json`, so the notes stay as they were written. Notes can be written again
//! (with new names, or a new template), so a tick follows its item by what it says rather than
//! where it sits: the same words, or nearly, within the same meeting.
//!
//! ```json
//! { "items": [ { "owner": "Priya", "text": "confirm the margin", "done": true, "at": "…" } ] }
//! ```

use std::collections::BTreeSet;
use std::fs;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::store::Meeting;

/// The file in a meeting's folder that says which action items are done.
pub const FILE: &str = "action-items.json";

/// Where a [`FILE`] that couldn't be read is kept.
const DAMAGED: &str = "action-items.damaged.json";

/// How alike two items' words must be, from 0 to 1, for a tick to follow one to the other when
/// the notes are written again.
const ALIKE: f32 = 0.72;

/// One action item, as the notes say it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Who it is for, when the notes say: "Priya", "Priya & Marcus", "Me".
    pub owner: Option<String>,
    /// What is to be done, as written, without the owner. Words from your own notes keep
    /// their `**` bold.
    pub markdown: String,
    /// The same without the bold markers.
    pub text: String,
    /// Points written under it.
    pub detail: Vec<String>,
    /// Ticked in the notes themselves: `- [x] …`.
    pub ticked: bool,
    /// The moments in the transcript it was drawn from, in milliseconds, which the notes write
    /// after it (`[12:20]`). They aren't part of its words, so a tick doesn't depend on them.
    pub at: Vec<u64>,
}

impl Item {
    /// The item as one line: "Priya: confirm the margin".
    pub fn line(&self) -> String {
        match &self.owner {
            Some(owner) => format!("{owner}: {}", self.text),
            None => self.text.clone(),
        }
    }
}

/// Whether a heading names the action items section: "Action items", "Action Items:", "**Action
/// items**", "Next steps".
pub fn is_heading(heading: &str) -> bool {
    let words = key(heading);
    matches!(
        words.as_str(),
        "action items" | "action item" | "action points" | "next steps" | "to do" | "todo" | "todos"
    )
}

/// The action items in finished notes, in order. `names` are the people the meeting knows by
/// name, which lets "Priya to confirm the margin" be read as Priya's.
pub fn parse(markdown: &str, names: &[&str]) -> Vec<Item> {
    read(markdown, names).items
}

/// The action items in finished notes, and where their sections are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub items: Vec<Item>,
    /// Each action items section, as the lines of the notes (`str::lines`) it takes, from its
    /// heading up to where the next section starts.
    pub sections: Vec<std::ops::Range<usize>>,
}

/// The level given to a section a bold label starts (`**Action items:**`), below any heading.
const LABEL: usize = 7;

/// Reads the action items out of finished notes: see [`parse`].
pub fn read(markdown: &str, names: &[&str]) -> Found {
    read_within(markdown, names, None)
}

/// [`read`] for a meeting `length_ms` long: a bracket of times that are all past its end isn't
/// a citation, so it stays in the item's words, as the finished notes keep it.
pub fn read_within(markdown: &str, names: &[&str], length_ms: Option<u64>) -> Found {
    let lines: Vec<&str> = markdown.lines().collect();
    let mut found = Found::default();
    let items = &mut found.items;
    // The heading level of the action items section, while in it, and the line it starts on.
    let mut section: Option<(usize, usize)> = None;
    // An owner a heading or a line of its own gives the items under it: `### Priya`, `Priya:`.
    let mut group: Option<String> = None;
    // Open bullets, by indent: an owner with items under it, or an item with detail under it.
    let mut open: Vec<(usize, Open)> = Vec::new();
    fn end(section: &mut Option<(usize, usize)>, at: usize, found: &mut Vec<std::ops::Range<usize>>) {
        if let Some((_, from)) = section.take() {
            found.push(from..at);
        }
    }
    let mut sections = Vec::new();
    for (n, raw) in lines.iter().enumerate() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some((level, heading)) = heading(line) {
            if section.is_some_and(|(at, _)| level <= at) || (section.is_some() && is_heading(&heading)) {
                end(&mut section, n, &mut sections);
                group = None;
            }
            if is_heading(&heading) {
                (section, group) = (Some((level, n)), None);
            } else if section.is_some() {
                group = is_owner(&heading).then_some(heading);
            }
            open.clear();
            continue;
        }
        let indent = indent_of(raw);
        let Some((ticked, body)) = bullet(line) else {
            let plain = unbold(line);
            if is_label(line) {
                let name = plain.trim().trim_end_matches(':').trim();
                if is_heading(name) {
                    // "**Action items:**" on a line of its own stands for a heading below any other.
                    end(&mut section, n, &mut sections);
                    (section, group) = (Some((LABEL, n)), None);
                    open.clear();
                    continue;
                }
                // Any other label ends a section a label started, unless it names someone the
                // meeting knows: "**Risks:**", "**Open questions:**".
                let owner =
                    owner_alone(line).filter(|_| section.is_some_and(|(at, _)| at < LABEL) || known(name, names));
                match owner {
                    Some(owner) if section.is_some() => (group, open) = (Some(owner), Vec::new()),
                    Some(_) => {}
                    None => {
                        end(&mut section, n, &mut sections);
                        group = None;
                        open.clear();
                    }
                }
                continue;
            }
            if section.is_none() || is_rule(line) {
                continue;
            }
            // A wrapped line belongs to the point above it.
            match open.last() {
                Some((_, Open::Item(at))) if indent > 0 => {
                    push_words(&mut items[*at].markdown, line);
                    push_words(&mut items[*at].text, &plain);
                }
                Some((_, Open::Detail(at))) if indent > 0 => {
                    if let Some(detail) = items[*at].detail.last_mut() {
                        push_words(detail, &plain);
                    }
                }
                _ => {}
            }
            continue;
        };
        if section.is_none() {
            continue;
        }
        while open.last().is_some_and(|(at, _)| *at >= indent) {
            open.pop();
        }
        match open.last() {
            Some((_, Open::Item(at) | Open::Detail(at))) => {
                let at = *at;
                items[at].detail.push(unbold(body).trim().to_string());
                open.push((indent, Open::Detail(at)));
            }
            parent => {
                let given = match parent {
                    Some((_, Open::Owner(owner))) => Some(owner.clone()),
                    _ => group.clone(),
                };
                // A name with items under it: `- **Priya**` and, indented below, her items.
                let next = lines[n + 1..].iter().find(|l| !l.trim().is_empty());
                let leads = next.is_some_and(|next| bullet(next.trim()).is_some() && indent_of(next) > indent);
                if parent.is_none()
                    && leads
                    && let Some(owner) = owner_alone(body)
                {
                    open.push((indent, Open::Owner(owner)));
                    continue;
                }
                let mut item = split(body, names, length_ms);
                item.ticked = ticked;
                if item.owner.is_none() {
                    item.owner = given;
                }
                if item.text.is_empty() {
                    continue;
                }
                open.push((indent, Open::Item(items.len())));
                items.push(item);
            }
        }
    }
    end(&mut section, lines.len(), &mut sections);
    found.sections = sections;
    // An item wrapped onto more lines has its times at the end of the last one.
    for item in &mut found.items {
        let (markdown, more) = cut_times(&item.markdown, length_ms);
        if !more.is_empty() {
            item.text = unbold(&markdown).trim().to_string();
            item.markdown = markdown;
            item.at.extend(more);
        }
        for detail in &mut item.detail {
            *detail = cut_times(detail, length_ms).0;
        }
    }
    found
}

/// A line that only labels what follows: `**Risks:**`, `**Priya**`, `Open questions:`.
fn is_label(line: &str) -> bool {
    let line = line.trim();
    let bold = line.starts_with("**") && line.trim_end_matches(':').ends_with("**") && line.len() > 4;
    let plain = unbold(line);
    bold || (plain.trim_end().ends_with(':') && plain.chars().count() <= 60)
}

enum Open {
    Owner(String),
    Item(usize),
    /// A point under the item at this position.
    Detail(usize),
}

/// `## Heading` as its level and text, bold dropped.
fn heading(line: &str) -> Option<(usize, String)> {
    let level = line.bytes().take_while(|b| *b == b'#').count();
    let rest = line.get(level..)?;
    if level == 0 || level > 6 || !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
        return None;
    }
    Some((level, unbold(rest.trim()).trim_end_matches('#').trim().to_string()))
}

fn is_rule(line: &str) -> bool {
    line.len() >= 3 && line.chars().all(|c| matches!(c, '-' | '*' | '_' | ' '))
}

/// How far a line is indented, a tab counting as four spaces.
fn indent_of(line: &str) -> usize {
    line.chars().take_while(|c| c.is_whitespace()).map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

/// A list item's text and whether it is ticked: `- x`, `* x`, `+ x`, `3. x`, `3) x`, `- [ ] x`,
/// `- [x] x`, and `[ ] x` with no bullet.
fn bullet(line: &str) -> Option<(bool, &str)> {
    let item = match line.strip_prefix(['-', '*', '+', '•']) {
        Some(rest) if rest.starts_with([' ', '\t']) => rest.trim_start(),
        _ => {
            let digits = line.bytes().take_while(u8::is_ascii_digit).count();
            match line.get(digits..).and_then(|rest| rest.strip_prefix(['.', ')'])) {
                Some(rest) if digits > 0 && rest.starts_with([' ', '\t']) => rest.trim_start(),
                _ if line.starts_with('[') => line,
                _ => return None,
            }
        }
    };
    for (mark, ticked) in [("[ ]", false), ("[x]", true), ("[X]", true)] {
        if let Some(rest) = item.strip_prefix(mark) {
            return Some((ticked, rest.trim_start()));
        }
    }
    (!line.starts_with('[') || item != line).then_some((false, item))
}

fn push_words(onto: &mut String, words: &str) {
    if !onto.is_empty() {
        onto.push(' ');
    }
    onto.push_str(words.trim());
}

/// Splits an item into its owner and what is to be done.
fn split(body: &str, names: &[&str], length_ms: Option<u64>) -> Item {
    // Cut first, so an owner written before the times is still found: `… (owner: Priya) [12:20]`.
    let (body, at) = cut_times(body, length_ms);
    let body = body.as_str();
    let plain = unbold(body).trim().to_string();
    let (owner, rest) = match leading_owner(&plain, names) {
        Some((owner, taken)) => (Some(owner), strip_plain_prefix(body, taken)),
        None => match trailing_owner(&plain, names) {
            Some((owner, kept)) => (Some(owner), strip_plain_suffix(body, kept)),
            None => (None, body.trim().to_string()),
        },
    };
    let text = unbold(&rest).trim().to_string();
    Item { owner, markdown: rest, text, detail: Vec::new(), ticked: false, at }
}

/// Cuts the transcript times a point ends with, `[12:20]` or `[12:20, 14:05]`, from its
/// Markdown, returning what is left and the times in milliseconds. A bold run may close after
/// them (`**Ship Friday [12:20]**`). Brackets that aren't times are left alone.
fn cut_times(markdown: &str, length_ms: Option<u64>) -> (String, Vec<u64>) {
    // Punctuation after the times, as in `ship it [12:20].`, stays where it is.
    let trimmed = markdown.trim_end();
    let words = trimmed.trim_end_matches(['.', ',', ';', ':', '!', '?']);
    let (mut rest, punctuation) = match words.ends_with([']', '*']) {
        true => (words.to_string(), &trimmed[words.len()..]),
        false => (trimmed.to_string(), ""),
    };
    let mut times = Vec::new();
    loop {
        let bold = rest.ends_with("**") && rest.matches("**").count().is_multiple_of(2);
        let inside = if bold { rest[..rest.len() - 2].trim_end() } else { rest.as_str() };
        let Some(open) = inside.strip_suffix(']').and_then(|t| t.rfind('[')) else { break };
        let Some(group) = clock_list(&inside[open + 1..inside.len() - 1]) else { break };
        let group: Vec<u64> = group.into_iter().filter(|ms| length_ms.is_none_or(|end| *ms <= end)).collect();
        if group.is_empty() {
            break;
        }
        let mut kept = inside[..open].trim_end().to_string();
        if bold {
            match kept.strip_suffix("**") {
                // The bold held nothing but the times.
                Some(before) => kept = before.trim_end().to_string(),
                None => kept.push_str("**"),
            }
        }
        times.splice(0..0, group);
        rest = kept;
    }
    if times.is_empty() {
        return (markdown.trim_end().to_string(), times);
    }
    rest.push_str(punctuation);
    (rest, times)
}

/// The times in a tag, `12:20, 14:05`, or `None` if anything in it isn't a time.
fn clock_list(inner: &str) -> Option<Vec<u64>> {
    let times: Vec<u64> = inner
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '-' | '–' | '—' | '&' | '/'))
        .filter(|token| !token.is_empty())
        .map(|token| token.contains(':').then(|| crate::api::parse_clock(token)).flatten())
        .collect::<Option<_>>()?;
    (!times.is_empty()).then_some(times)
}

/// The owner a line starts with, and how many characters of the plain line it and what
/// follows it take: `Priya: …`, `Priya — …`, `[Priya] …`, `Priya to …` for a known name.
fn leading_owner(plain: &str, names: &[&str]) -> Option<(String, usize)> {
    let chars: Vec<char> = plain.chars().collect();
    let after = |end: usize| end + chars[end..].iter().take_while(|c| c.is_whitespace()).count();
    if let Some(close) = match chars.first() {
        Some('[') => chars.iter().position(|c| *c == ']'),
        Some('(') => chars.iter().position(|c| *c == ')'),
        _ => None,
    } {
        let inside: String = chars[1..close].iter().collect();
        let inside = inside.trim().trim_start_matches('@');
        let inside = match inside.get(..6) {
            Some(word) if word.eq_ignore_ascii_case("owner:") => &inside[6..],
            _ => inside,
        };
        let inside = inside.trim().to_string();
        return is_owner(&inside).then(|| (inside, after(close + 1)));
    }
    // The first separator: a colon, or a dash with spaces around it.
    let mut cut = None;
    for (i, c) in chars.iter().enumerate().take(48) {
        let spaced = i > 0 && chars[i - 1] == ' ' && chars.get(i + 1) == Some(&' ');
        if *c == ':' || (matches!(c, '—' | '–' | '-') && spaced) {
            cut = Some(i);
            break;
        }
    }
    if let Some(at) = cut {
        let owner: String = chars[..at].iter().collect();
        let owner = owner.trim().trim_start_matches('@').to_string();
        if is_owner(&owner) {
            return Some((owner, after(at + 1)));
        }
        return None;
    }
    // "Priya to confirm…", "Priya and Marcus will…", only for names the meeting knows.
    for joint in [" to ", " will "] {
        let Some(at) = plain.find(joint) else { continue };
        let who = &plain[..at];
        if who.split_whitespace().count() <= 5 && owner_parts(who).iter().all(|part| known(part, names)) {
            let taken = plain[..at + joint.len()].chars().count();
            return Some((who.trim().to_string(), taken));
        }
    }
    None
}

/// The owner an item ends with, and how many characters of the plain line come before it:
/// `… (owner: Priya)`, `… (@Priya)`, `… — Priya` for a known name.
fn trailing_owner(plain: &str, names: &[&str]) -> Option<(String, usize)> {
    let trimmed = plain.trim_end().trim_end_matches('.');
    if let Some(inside) = trimmed.strip_suffix(')').and_then(|t| t.rfind('(').map(|at| (at, &t[at + 1..]))) {
        let (at, inside) = inside;
        // "owner" is ASCII, so the original can be cut after it whatever follows.
        let owner = inside.get(..5).is_some_and(|word| word.eq_ignore_ascii_case("owner"));
        let who = if owner {
            Some(inside[5..].trim_start_matches(':').trim())
        } else {
            inside.strip_prefix('@').or_else(|| known(inside, names).then_some(inside))
        };
        if let Some(who) = who.filter(|who| is_owner(who)) {
            return Some((who.to_string(), trimmed[..at].trim_end().chars().count()));
        }
    }
    for dash in [" — ", " – ", " - "] {
        if let Some(at) = trimmed.rfind(dash) {
            let who = trimmed[at + dash.len()..].trim().trim_start_matches("owner:").trim();
            if owner_parts(who).iter().all(|part| known(part, names)) && is_owner(who) {
                return Some((who.to_string(), trimmed[..at].chars().count()));
            }
        }
    }
    None
}

/// Whether `name` is one of `names`, or one of the ways the notes say "you".
fn known(name: &str, names: &[&str]) -> bool {
    let name = key(name);
    !name.is_empty()
        && (YOU.contains(&name.as_str())
            || names.iter().any(|n| {
                let n = key(n);
                n == name || n.split(' ').next() == Some(name.as_str())
            }))
}

/// What the notes call you.
const YOU: &[&str] = &["me", "you", "i", "myself"];

/// Words that end in a colon at the start of a line without being anyone.
const NOT_OWNERS: &[&str] = &[
    "note",
    "notes",
    "todo",
    "to do",
    "next",
    "next step",
    "next steps",
    "follow up",
    "followup",
    "action",
    "action item",
    "decision",
    "deadline",
    "due",
    "owner",
    "update",
    "question",
    "open question",
    "reminder",
    "important",
    "fyi",
    "done",
    "blocked",
    "optional",
    "later",
    "priority",
    "high",
    "low",
    "medium",
    "urgent",
    "agreed",
    "risk",
    "risks",
    "idea",
    "ideas",
    "goal",
    "goals",
    "questions",
    "open questions",
    "decisions",
    "deadlines",
    "updates",
    "reminders",
    "blockers",
    "blocker",
    "issues",
    "issue",
    "summary",
    "outcomes",
    "takeaways",
    "parking lot",
    "why",
    "when",
    "where",
    "what",
    "how",
    "status",
    "context",
    "background",
];

/// Words that may follow a name in an owner without being capitalised: "Hamburg team".
const GROUP_WORDS: &[&str] =
    &["team", "side", "group", "folks", "and", "&", "/", "+", "de", "van", "von", "da", "der", "la", "le", "of"];

/// Whether a few words read as who something is for: capitalised names, "me", "everyone".
fn is_owner(words: &str) -> bool {
    let words = words.trim();
    let lower = key(words);
    if words.is_empty() || words.chars().count() > 40 || NOT_OWNERS.contains(&lower.as_str()) {
        return false;
    }
    if YOU.contains(&lower.as_str()) || matches!(lower.as_str(), "everyone" | "all" | "team" | "we" | "us") {
        return true;
    }
    if words.contains(['?', '!', ';', '"', '“']) || words.ends_with(',') {
        return false;
    }
    let parts: Vec<&str> = words.split_whitespace().collect();
    parts.len() <= 5
        && parts.first().and_then(|w| w.chars().next()).is_some_and(char::is_uppercase)
        && parts.iter().all(|w| {
            let first = w.chars().next().unwrap_or(' ');
            first.is_uppercase()
                || w.chars().all(|c| c.is_ascii_digit())
                || GROUP_WORDS.contains(&w.to_lowercase().as_str())
                || YOU.contains(&w.to_lowercase().as_str())
        })
}

/// A name alone, as a line or a bullet with items under it: `Priya:`, `**Priya**`, `### Priya`.
fn owner_alone(line: &str) -> Option<String> {
    let plain = unbold(line);
    let plain = plain.trim();
    let name = plain.strip_suffix(':').unwrap_or(plain).trim();
    let colon = plain.ends_with(':');
    let bold = line.trim().starts_with("**") && line.trim().trim_end_matches(':').ends_with("**");
    ((colon || bold) && !name.contains(':') && is_owner(name)).then(|| name.to_string())
}

/// The people an owner names: "Priya & Marcus" is Priya and Marcus.
pub fn owner_parts(owner: &str) -> Vec<String> {
    let mut parts = vec![owner.to_string()];
    for joint in [",", "&", "/", "+", " and ", " und "] {
        parts = parts.iter().flat_map(|p| p.split(joint).map(str::to_string).collect::<Vec<_>>()).collect();
    }
    parts.into_iter().map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect()
}

/// `markdown` after the first `taken` characters of its plain text, with any bold that was cut
/// open closed again.
fn strip_plain_prefix(markdown: &str, taken: usize) -> String {
    let mut seen = 0;
    let mut cut = markdown.len();
    let mut chars = markdown.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c == '*' && chars.peek().is_some_and(|(_, n)| *n == '*') {
            chars.next();
            continue;
        }
        if seen == taken {
            cut = at;
            break;
        }
        seen += 1;
    }
    // `**Priya: confirm** it` leaves `confirm** it`, whose bold is opened again.
    let opened = markdown[..cut].matches("**").count() % 2 == 1;
    let rest = markdown[cut..].trim().to_string();
    if opened && rest.matches("**").count() % 2 == 1 { format!("**{rest}") } else { rest }
}

/// The first `keep` characters of `markdown`'s plain text, as Markdown, any bold closed.
fn strip_plain_suffix(markdown: &str, keep: usize) -> String {
    let mut seen = 0;
    let mut cut = markdown.len();
    let mut chars = markdown.trim().char_indices().peekable();
    let start = markdown.len() - markdown.trim_start().len();
    while let Some((at, c)) = chars.next() {
        if c == '*' && chars.peek().is_some_and(|(_, n)| *n == '*') {
            chars.next();
            continue;
        }
        if seen == keep {
            cut = start + at;
            break;
        }
        seen += 1;
    }
    let kept = markdown[..cut].trim_end();
    if kept.matches("**").count() % 2 == 1 { format!("{kept}**") } else { kept.to_string() }
}

fn unbold(text: &str) -> String {
    text.replace("**", "")
}

/// Text reduced to its words: lowercase, punctuation and markup gone, spaces single.
pub fn key(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(word.chars().flat_map(char::to_lowercase));
    }
    out
}

/// Whether an owner is you: "Me", "You", or one of `yours`, your own names, alone or with others.
pub fn is_yours(owner: &str, yours: &BTreeSet<String>) -> bool {
    owner_parts(owner).iter().any(|part| {
        let part = key(part);
        YOU.contains(&part.as_str()) || yours.contains(&part)
    })
}

// MARK: Done

/// An item ticked off, or unticked, as kept in [`FILE`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub text: String,
    pub done: bool,
    /// When it was ticked or unticked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<jiff::Timestamp>,
}

#[derive(Default, Serialize, Deserialize)]
struct Marks {
    #[serde(default)]
    items: Vec<Mark>,
}

/// Which mark, by position, each item has, each mark going to one item at most: first the one
/// with the same owner and words, then the same words (the owner was renamed), then, for the
/// same owner, the one most like it (the notes reworded it). Repeats pair in order, the second
/// "review the doc" with the second mark that says it.
pub fn matches(items: &[Item], marks: &[Mark]) -> Vec<Option<usize>> {
    let mut found: Vec<Option<usize>> = vec![None; items.len()];
    let mut used = vec![false; marks.len()];
    let owner = |o: &Option<String>| o.as_deref().map(key).unwrap_or_default();
    let item_keys: Vec<(String, String)> = items.iter().map(|i| (owner(&i.owner), key(&i.text))).collect();
    let mark_keys: Vec<(String, String)> = marks.iter().map(|m| (owner(&m.owner), key(&m.text))).collect();
    for same in
        [|a: &(String, String), b: &(String, String)| a == b, |a: &(String, String), b: &(String, String)| a.1 == b.1]
    {
        for i in 0..items.len() {
            if found[i].is_some() {
                continue;
            }
            if let Some(m) = (0..marks.len()).find(|m| !used[*m] && same(&item_keys[i], &mark_keys[*m])) {
                (found[i], used[m]) = (Some(m), true);
            }
        }
    }
    let mut pairs: Vec<(f32, usize, usize)> = Vec::new();
    for i in (0..items.len()).filter(|i| found[*i].is_none()) {
        for m in (0..marks.len()).filter(|m| !used[*m] && mark_keys[*m].0 == item_keys[i].0) {
            let score = alike(&item_keys[i].1, &mark_keys[m].1);
            if score >= ALIKE {
                pairs.push((score, i, m));
            }
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, i, m) in pairs {
        if found[i].is_none() && !used[m] {
            (found[i], used[m]) = (Some(m), true);
        }
    }
    found
}

/// Which of `items` someone means by the one at `index` with this owner and text: that one if
/// it still says so, else the first that does, else the first with the same words.
pub fn find(items: &[Item], index: usize, owner: Option<&str>, text: &str) -> Option<usize> {
    let (owner, text) = (owner.map(key), key(text));
    let same = |item: &Item| item.owner.as_deref().map(key) == owner && key(&item.text) == text;
    Some(index)
        .filter(|i| items.get(*i).is_some_and(same))
        .or_else(|| items.iter().position(same))
        .or_else(|| items.iter().position(|item| key(&item.text) == text))
}

/// How alike two lines of words are: the share of words they have in common (Dice).
fn alike(a: &str, b: &str) -> f32 {
    let a: BTreeSet<&str> = a.split(' ').filter(|w| !w.is_empty()).collect();
    let b: BTreeSet<&str> = b.split(' ').filter(|w| !w.is_empty()).collect();
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    2.0 * a.intersection(&b).count() as f32 / (a.len() + b.len()) as f32
}

/// Whether each item is done: as marked, else as ticked in the notes.
pub fn done(items: &[Item], marks: &[Mark]) -> Vec<bool> {
    matches(items, marks).iter().zip(items).map(|(m, item)| m.map_or(item.ticked, |m| marks[m].done)).collect()
}

/// The marks after item `index` is marked `done`. Every item gets a mark with its words, so
/// that when the notes are written again each finds its own and a tick never moves to a
/// look-alike beside it. Marks whose item has gone are kept if they were ever ticked or
/// unticked, in case notes written again bring their item back.
pub fn marked(items: &[Item], marks: &[Mark], index: usize, done: bool) -> Vec<Mark> {
    let found = matches(items, marks);
    let mut out = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let (done, at) = match (i == index, found[i]) {
            (true, _) => (done, Some(jiff::Timestamp::now())),
            (false, Some(m)) => (marks[m].done, marks[m].at),
            (false, None) => (item.ticked, None),
        };
        out.push(Mark { owner: item.owner.clone(), text: item.text.clone(), done, at });
    }
    let used: BTreeSet<usize> = found.into_iter().flatten().collect();
    out.extend(
        marks
            .iter()
            .enumerate()
            .filter(|(m, mark)| !used.contains(m) && mark.at.is_some())
            .map(|(_, mark)| mark.clone()),
    );
    out
}

impl Meeting {
    /// The names this meeting gives its voices, for reading owners.
    pub fn named(&self) -> Vec<&str> {
        self.meta.speakers.values().map(String::as_str).collect()
    }

    /// The action items in the finished notes, none without notes.
    pub fn action_items(&self) -> Result<Vec<Item>> {
        Ok(self.enhanced()?.map(|notes| parse(&notes, &self.named())).unwrap_or_default())
    }

    /// What [`FILE`] says, nothing when there is no such file.
    pub fn action_marks(&self) -> Result<Vec<Mark>> {
        let Some(path) = self.content_file(FILE) else { return Ok(Vec::new()) };
        match fs::read_to_string(&path) {
            Ok(json) => serde_json::from_str::<Marks>(&json)
                .with_context(|| format!("parsing {}", path.display()))
                .map(|marks| marks.items)
                .map_err(|e| self.file_error("action items", e)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e)
                .with_context(|| format!("reading {}", path.display()))
                .map_err(|e| self.file_error("action items", e)),
        }
    }

    /// Marks the action item at `index`, for `owner`, which says `text`, done or not. If the
    /// notes changed and it moved, it is found by its words; if it is gone, that is an error.
    /// A [`FILE`] that can't be read as one is set aside, as `action-items.damaged.json`, and
    /// started afresh, rather than leave every tick failing.
    pub fn mark_action_item(&self, index: usize, owner: Option<&str>, text: &str, done: bool) -> Result<()> {
        let _held = self.hold("action-items")?;
        let items = self.action_items()?;
        let Some(at) = find(&items, index, owner, text) else {
            bail!("“{text}” is no longer in the notes of “{}”", self.meta.title);
        };
        let marks = match self.action_marks() {
            Ok(marks) => marks,
            Err(e) if e.chain().any(|cause| cause.is::<serde_json::Error>()) => {
                let aside = self.dir().join(DAMAGED);
                log::warn!("{e:#}; keeping it as {} and starting afresh", aside.display());
                fs::rename(self.dir().join(FILE), &aside).with_context(|| format!("setting aside {FILE}"))?;
                Vec::new()
            }
            Err(e) => return Err(e),
        };
        let marks = marked(&items, &marks, at, done);
        let json = serde_json::to_string_pretty(&Marks { items: marks })?;
        crate::fsx::write_atomic(&self.dir().join(FILE), json.as_bytes(), false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(owner: Option<&str>, text: &str) -> (Option<String>, String) {
        (owner.map(str::to_string), text.to_string())
    }

    fn read(markdown: &str, names: &[&str]) -> Vec<(Option<String>, String)> {
        parse(markdown, names).into_iter().map(|i| (i.owner, i.text)).collect()
    }

    #[test]
    fn the_times_a_point_cites_are_not_its_words() {
        let notes = "\
## Action items
- Priya: confirm the $12 margin with finance by Thursday [02:51]
- **Ship Friday [12:20, 1:02:05]**
- Write the FAQ (owner: Aleksandra) [04:10]
- Marcus: dry-run the migration
  script on staging [12:34]
- [Dana K.] book the room
- Keep [the old plan] for now
";
        let items = parse(notes, &[]);
        let seen: Vec<(Option<&str>, &str, &str, &[u64])> =
            items.iter().map(|i| (i.owner.as_deref(), i.markdown.as_str(), i.text.as_str(), i.at.as_slice())).collect();
        assert_eq!(
            seen,
            [
                (
                    Some("Priya"),
                    "confirm the $12 margin with finance by Thursday",
                    "confirm the $12 margin with finance by Thursday",
                    &[171_000][..]
                ),
                (None, "**Ship Friday**", "Ship Friday", &[740_000, 3_725_000][..]),
                (Some("Aleksandra"), "Write the FAQ", "Write the FAQ", &[250_000][..]),
                (
                    Some("Marcus"),
                    "dry-run the migration script on staging",
                    "dry-run the migration script on staging",
                    &[754_000][..]
                ),
                (Some("Dana K."), "book the room", "book the room", &[][..]),
                (None, "Keep [the old plan] for now", "Keep [the old plan] for now", &[][..]),
            ]
        );
    }

    #[test]
    fn owners_come_first_in_every_way_the_notes_write_them() {
        let notes = "\
## Pricing
- Priya: not an action item, this section isn't the one

## Action items
- Priya: confirm the $12 margin with finance by Thursday
- **Marcus:** dry-run the migration script on staging
- **Me**: send Hamburg the SSO timeline tomorrow
- [Dana K.] book the room
- Hamburg team — prepare the pilot group
- Book a staging slot
- Note: this one has no owner
1. Priya & Marcus: agree the launch copy
2) Corin to share the SAML checklist
- Write the FAQ (owner: Aleksandra)
- Update the pricing page — Corin
";
        assert_eq!(
            read(notes, &["Corin", "Priya Raman"]),
            [
                item(Some("Priya"), "confirm the $12 margin with finance by Thursday"),
                item(Some("Marcus"), "dry-run the migration script on staging"),
                item(Some("Me"), "send Hamburg the SSO timeline tomorrow"),
                item(Some("Dana K."), "book the room"),
                item(Some("Hamburg team"), "prepare the pilot group"),
                item(None, "Book a staging slot"),
                item(None, "Note: this one has no owner"),
                item(Some("Priya & Marcus"), "agree the launch copy"),
                item(Some("Corin"), "share the SAML checklist"),
                item(Some("Aleksandra"), "Write the FAQ"),
                item(Some("Corin"), "Update the pricing page"),
            ]
        );
    }

    #[test]
    fn your_own_words_keep_their_bold_once_the_owner_is_taken_off() {
        let items =
            parse("## Action items\n- **Priya: check with finance** by Thursday\n- Marcus: **dry-run** it\n", &[]);
        assert_eq!(items[0].owner.as_deref(), Some("Priya"));
        assert_eq!(items[0].markdown, "**check with finance** by Thursday");
        assert_eq!(items[1].markdown, "**dry-run** it");
        assert_eq!(items[1].text, "dry-run it");
    }

    #[test]
    fn nesting_gives_owners_to_the_items_under_them_and_detail_to_items() {
        let notes = "\
## Action items
- **Priya**
  - confirm the margin
  - send the deck
- Marcus: dry-run the migration
    - on staging, before Friday
      continued on a second line
- Ship it
  with a line that wraps

### Corin
- write the FAQ
Dana:
- book the room
## After
- Not an item
";
        let items = parse(notes, &[]);
        assert_eq!(
            items.iter().map(|i| (i.owner.clone(), i.text.clone())).collect::<Vec<_>>(),
            [
                item(Some("Priya"), "confirm the margin"),
                item(Some("Priya"), "send the deck"),
                item(Some("Marcus"), "dry-run the migration"),
                item(None, "Ship it with a line that wraps"),
                item(Some("Corin"), "write the FAQ"),
                item(Some("Dana"), "book the room"),
            ]
        );
        assert_eq!(items[2].detail, ["on staging, before Friday continued on a second line"]);
    }

    #[test]
    fn odd_formatting_still_reads() {
        let notes = "\
**Action Items:**
* [x] Priya: confirm the margin
+ [ ] Marcus - dry-run
\t- detail under a tab
• Dana: book the room
[ ] Corin: write it up

---
Some closing words.
";
        let items = parse(notes, &[]);
        assert_eq!(
            items.iter().map(|i| (i.owner.clone(), i.text.clone(), i.ticked)).collect::<Vec<_>>(),
            [
                (Some("Priya".into()), "confirm the margin".into(), true),
                (Some("Marcus".into()), "dry-run".into(), false),
                (Some("Dana".into()), "book the room".into(), false),
                (Some("Corin".into()), "write it up".into(), false),
            ]
        );
        assert_eq!(items[1].detail, ["detail under a tab"]);
        assert!(parse("## Decisions\n- Ship Friday\n", &[]).is_empty());
        assert!(parse("## Action items\n\n## Risks\n- not this\n", &[]).is_empty());
        assert_eq!(read("## Next steps\n- Send it to Hamburg\n- Ask Priya\n", &[]).len(), 2);
    }

    #[test]
    fn a_capitalised_task_before_a_colon_is_not_an_owner() {
        assert_eq!(
            read("## Action items\n- Send the deck: by Friday\n- Send to Hamburg\n- Follow-up: pricing\n", &["Priya"]),
            [item(None, "Send the deck: by Friday"), item(None, "Send to Hamburg"), item(None, "Follow-up: pricing"),]
        );
    }

    #[test]
    fn yours_means_me_you_or_your_own_name() {
        let yours: BTreeSet<String> = ["zain wania".to_string(), "zain".to_string()].into();
        assert!(is_yours("Me", &yours) && is_yours("You", &yours) && is_yours("Zain", &yours));
        assert!(is_yours("Priya & me", &yours) && is_yours("Zain Wania", &yours));
        assert!(!is_yours("Priya", &yours) && !is_yours("Marcus and Dana", &yours));
    }

    fn mark(owner: Option<&str>, text: &str, done: bool) -> Mark {
        Mark { owner: owner.map(str::to_string), text: text.into(), done, at: None }
    }

    #[test]
    fn a_tick_follows_its_item_when_the_notes_are_written_again() {
        let first = parse(
            "## Action items\n- Speaker 2: dry-run the migration script on staging\n- Priya: confirm the $12 margin with finance by Thursday\n- Me: send Hamburg the SSO timeline\n",
            &[],
        );
        let marks = marked(&first, &[], 0, true);
        let marks = marked(&first, &marks, 1, true);
        assert_eq!(done(&first, &marks), [true, true, false]);
        // Written again with a name for Speaker 2, reordered, one reworded, one dropped, one new.
        let again = parse(
            "## Action items\n- Me: send Hamburg the SSO timeline\n- Marcus: dry-run the migration script on staging\n- Priya: confirm the $12 margin with finance by Thu\n- Corin: write the FAQ\n",
            &[],
        );
        assert_eq!(done(&again, &marks), [false, true, true, false]);
        // A tick on the new notes takes their words, so it keeps finding them.
        let marks = marked(&again, &marks, 3, true);
        assert!(marks.iter().any(|m| m.text == "confirm the $12 margin with finance by Thu" && m.done));
        // An item that went away keeps its tick, and has it back if the notes bring it back.
        let fewer = parse("## Action items\n- Corin: write the FAQ\n", &[]);
        let marks = marked(&fewer, &marks, 0, false);
        assert_eq!(done(&fewer, &marks), [false]);
        assert_eq!(done(&again, &marks), [false, true, true, false]);
    }

    #[test]
    fn unlike_items_and_twins_are_kept_apart() {
        let items = parse("## Action items\n- Book the room\n- Book the room\n- Write the FAQ for pricing\n", &[]);
        let marks = vec![mark(None, "Book the room", true), mark(None, "Write the release notes", true)];
        assert_eq!(done(&items, &marks), [true, false, false]);
        // Unticking an item ticked in the notes is kept too.
        let ticked = parse("## Action items\n- [x] Ship it\n", &[]);
        assert_eq!(done(&ticked, &[]), [true]);
        assert_eq!(done(&ticked, &marked(&ticked, &[], 0, false)), [false]);
    }

    #[test]
    fn marks_are_saved_beside_the_notes_and_survive_new_notes() {
        let dir = tempfile::tempdir().unwrap();
        let library = crate::store::Library::open(dir.path()).unwrap();
        let mut m = library.create("Sync", "2026-11-10T14:00:00+01:00[Europe/Berlin]".parse().unwrap()).unwrap();
        m.set_enhanced("## Action items\n- Priya: confirm the margin\n- Marcus: dry-run\n", "test").unwrap();
        m.mark_action_item(1, Some("Marcus"), "dry-run", true).unwrap();
        assert_eq!(done(&m.action_items().unwrap(), &m.action_marks().unwrap()), [false, true]);
        let json = std::fs::read_to_string(m.dir().join(FILE)).unwrap();
        assert!(json.contains("\"text\": \"dry-run\"") && json.contains("\"done\": true"), "{json}");
        m.set_enhanced("## Action items\n- Marcus: dry-run\n- Priya: confirm the margin\n", "test").unwrap();
        assert_eq!(done(&m.action_items().unwrap(), &m.action_marks().unwrap()), [true, false]);
        // Asked by an index that has moved, the item is found by its words.
        m.mark_action_item(0, Some("Priya"), "confirm the margin", true).unwrap();
        assert_eq!(done(&m.action_items().unwrap(), &m.action_marks().unwrap()), [true, true]);
        assert!(m.mark_action_item(0, None, "not in the notes", true).is_err());
    }

    #[test]
    fn twins_with_the_same_words_each_keep_their_own_tick() {
        let items = parse("## Action items\n- Priya: review the doc\n- Marcus: review the doc\n", &[]);
        let marks = marked(&items, &[], 1, true);
        assert_eq!(done(&items, &marks), [false, true]);
        // The same words for the same person twice pair in order.
        let twice = parse("## Action items\n- Book the room\n- Book the room\n- Book the room\n", &[]);
        let marks = marked(&twice, &[], 1, true);
        assert_eq!(done(&twice, &marks), [false, true, false]);
        assert_eq!(find(&items, 0, Some("Marcus"), "review the doc"), Some(1));
        assert_eq!(find(&items, 5, Some("Dana"), "review the doc"), Some(0));
    }

    #[test]
    fn a_tick_never_moves_to_a_look_alike_beside_it() {
        let both = parse("## Action items\n- Send the deck to Hamburg\n- Send the deck to Berlin\n", &[]);
        let marks = marked(&both, &[], 0, true);
        let without = parse("## Action items\n- Send the deck to Berlin\n", &[]);
        assert_eq!(done(&without, &marks), [false]);
        let reworded = parse("## Action items\n- Send the deck to Berlin\n- Send the new deck to Hamburg\n", &[]);
        assert_eq!(done(&reworded, &marks), [false, true]);
        // Rewording only follows a tick for the same owner.
        let ticked = parse("## Action items\n- Priya: send the deck to Hamburg today\n", &[]);
        let marks = marked(&ticked, &[], 0, true);
        let other = parse("## Action items\n- Marcus: send the deck to Hamburg\n", &[]);
        assert_eq!(done(&other, &marks), [false]);
    }

    #[test]
    fn letters_that_grow_when_lowercased_do_not_break_owners() {
        let items =
            parse("## Action items\n- Write the FAQ (owner: İİİİİİ)\n- Ship it (İİİ)\n- (OWNER: Dana) book it\n", &[]);
        assert_eq!(items[0].owner.as_deref(), Some("İİİİİİ"));
        assert_eq!(items[0].text, "Write the FAQ");
        assert_eq!(items[1].text, "Ship it (İİİ)");
        assert_eq!(items[2].owner.as_deref(), Some("Dana"));
    }

    #[test]
    fn a_bold_label_ends_a_section_a_bold_label_started() {
        let notes = "\
**Action items:**
- Priya: confirm the margin
**Marcus:**
- dry-run the migration

**Risks:**
- Vendor delay
**Open questions:**
- Pricing for schools
";
        assert_eq!(
            super::read(notes, &["Marcus Feld"]).items.iter().map(|i| i.line()).collect::<Vec<_>>(),
            ["Priya: confirm the margin", "Marcus: dry-run the migration"]
        );
        assert_eq!(super::read(notes, &["Marcus Feld"]).sections, vec![0..5]);
        // Under a heading a name with a colon still heads its items, known or not.
        let heading = "## Action items\nDana:\n- book the room\nRisks:\n- not an item\n";
        assert_eq!(
            super::read(heading, &[]).items.iter().map(|i| i.line()).collect::<Vec<_>>(),
            ["Dana: book the room"]
        );
    }

    #[test]
    fn sections_say_which_lines_they_take() {
        let notes = "## Pricing\n- x\n\n## Action items\n- Me: y\n### Priya\n- z\n\n## After\n- w\n";
        let found = super::read(notes, &[]);
        assert_eq!(found.sections, vec![3..8]);
        assert_eq!(found.items.len(), 2);
        assert_eq!(super::read("## Action items\n- a\n", &[]).sections, vec![0..2]);
    }

    #[test]
    fn a_damaged_file_is_set_aside_and_ticks_work_again() {
        let dir = tempfile::tempdir().unwrap();
        let library = crate::store::Library::open(dir.path()).unwrap();
        let mut m = library.create("Sync", "2026-11-10T14:00:00+01:00[Europe/Berlin]".parse().unwrap()).unwrap();
        m.set_enhanced("## Action items\n- Priya: confirm the margin\n", "test").unwrap();
        std::fs::write(m.dir().join(FILE), "{ not json").unwrap();
        assert!(m.action_marks().is_err());
        m.mark_action_item(0, Some("Priya"), "confirm the margin", true).unwrap();
        assert_eq!(done(&m.action_items().unwrap(), &m.action_marks().unwrap()), [true]);
        assert_eq!(std::fs::read_to_string(m.dir().join(DAMAGED)).unwrap(), "{ not json");
    }
}
