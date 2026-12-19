//! The ⌘K palette, drawn: a field across the top, then what it found and what it can do, or
//! the answer to a question with the moments it cites.

use rune::text::{Link, LinkPaint, Span};
use rune::{El, ScrollSpec, Tx, col, el, icon, rich, row, text};
use rune_kit::{Kit, Spinner, TextInput};
use runola_core::notes::ask::{self, Piece, Source};
use runola_core::search::Place;

use crate::app::{App, Page};
use crate::palette::{self, Asking, Item, Palette};
use crate::ui::components::{Chrome, ChromeButton, clock, keys, rule};
use crate::ui::icons as I;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{HEADER_HEIGHT, MEDIUM, Pal, SEMIBOLD, mono, shade, shortcut, ui};

const WIDTH: f32 = 640.0;
/// The room kept between the palette and the window's edge, on each side.
const MARGIN: f32 = 12.0;

/// How wide the palette is in a window `window` points wide: 640, or what the window leaves
/// after its margins. 0 before the window has been laid out.
pub fn width_in(window: f32) -> f32 {
    if window <= 0.0 { WIDTH } else { WIDTH.min((window - 2.0 * MARGIN).max(0.0)) }
}
/// The longest a cited meeting's title is shown inline, in characters.
const SHORT_TITLE: usize = 16;

/// The scrim and the palette, as layers over the window.
pub fn layers(s: &App, p: &Pal, k: &Kit, palette: &Palette) -> Vec<El> {
    let width = width_in(s.window_width.get());
    let body = match &palette.ask {
        Some(asking) => answer(s, p, asking),
        None => results(s, p, palette),
    };
    let inner = col()
        .w_full()
        .shrink()
        .min_h(0.0)
        .radius(12.0)
        .clip_rounded(12.0)
        .child(field(s, p, k, palette))
        .child(rule(p))
        .child(body)
        .child(rule(p))
        .child(footer(p, palette, width));
    let panel = col()
        .key("palette")
        .role("dialog")
        .label(if palette.choice.is_some() { "Choose" } else { "Search and ask" })
        .w(width)
        .max_h(520.0)
        .shrink()
        .min_h(0.0)
        .radius(12.0)
        .fill(p.raised)
        // In the dark a shadow can't be seen: a faint light ring draws the edge instead.
        .border(1.0, if p.dark { rune::Color::WHITE.alpha(0.09) } else { p.line })
        .shadow(12.0, 40.0, shade(if p.dark { 0.5 } else { 0.18 }))
        .child(inner)
        .modal_tx(true, palette::close);
    let dim = if p.dark { 0.4 } else { 0.12 };
    vec![
        el().key("palette-scrim")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .fill(shade(dim))
            .a11y_hidden()
            .transition(rune::Transition::opacity().springs(rune::tok::motion::pair::SNAP)),
        col()
            .key("palette-layer")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .px(MARGIN)
            .pt(HEADER_HEIGHT + 48.0)
            .pb(24.0)
            .items_center()
            .child(panel)
            .transition(rune::Transition::scale(0.98).springs(rune::tok::motion::pair::SNAP)),
    ]
}

fn field(s: &App, p: &Pal, k: &Kit, palette: &Palette) -> El {
    let dark = p.dark;
    let placeholder = match s.open() {
        _ if palette.choice.is_some() => palette.choice.as_ref().map_or("", |c| c.title.as_str()),
        Some(_) => "Find, run a command, or ask about this meeting",
        None => "Find, run a command, or ask about your meetings",
    };
    let input = TextInput::new(&palette.query)
        .plain()
        .width(None)
        .height(44.0)
        .text_style(ui(15.0, 400.0))
        .placeholder(placeholder)
        .label("Search and ask")
        .active_descendant(palette::selected_index(s).filter(|_| palette.ask.is_none()).map(palette::row_key))
        .on_edit(|s: &mut App| &mut s.palette.as_mut().expect("the palette is open").query)
        .on_key(|s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx| match ev.key {
            rune::Key::Up => {
                palette::move_by(s, tx, -1);
                true
            }
            rune::Key::Down => {
                palette::move_by(s, tx, 1);
                true
            }
            rune::Key::Tab if !ev.mods.shift => palette::tab(s, tx),
            rune::Key::Escape => {
                if !tx.key_repeat() {
                    palette::back_or_close(s, tx);
                }
                true
            }
            _ => false,
        })
        .on_submit(move |s: &mut App, tx: &mut Tx| palette::enter(s, tx, dark))
        .build(k);
    row()
        .key("palette-field")
        .w_full()
        .h(52.0)
        .pl(18.0)
        .pr(12.0)
        .gap(10.0)
        .center_y()
        .child(el().size(15.0, 15.0).center().child(if palette.searching() && palette.ask.is_none() {
            Spinner::new().size(13.0).build(k).role("status").label("Searching")
        } else {
            icon(if palette.ask.is_some() { &I::ASK } else { &I::SEARCH }, 15.0).color(p.tertiary)
        }))
        .child(input.grow(1.0).shrink().min_w(0.0))
        .child(text(keys("esc")).font(shortcut(11.0)).color(p.secondary).single_line())
}

/// A row's heading, above the first row of its kind.
fn heading(item: &Item) -> &'static str {
    match item {
        Item::Ask => "Ask",
        Item::Recent(_) => "Recent",
        Item::Found { .. } => "Meetings",
        Item::Command(_) => "Commands",
        Item::Option(_) => "Choose",
    }
}

fn results(s: &App, p: &Pal, palette: &Palette) -> El {
    let items = palette::items(s);
    let typed = palette.shown_query();
    let dark = p.dark;
    let mut list = col().key("palette-results").w_full().px(6.0).py(6.0);
    let searched = !typed.is_empty() && palette.current();
    if palette.search_failed() {
        list = list.child(line(p, &I::WARNING, plain(p, crate::search::STOPPED), None, Some(keys("↩"))).role("status"));
    }
    if searched && palette.found.is_empty() && palette.question().is_none() {
        list = list.child(
            text(format!("No meeting mentions “{typed}”"))
                .font(ui(12.5, 400.0))
                .color(p.secondary)
                .single_line()
                .truncate()
                .px(12.0)
                .pt(8.0)
                .pb(4.0),
        );
    }
    let mut last = "";
    for (at, item) in items.iter().enumerate() {
        let title = heading(item);
        if title != last {
            last = title;
            list = list.child(
                text(title)
                    .font(ui(11.5, MEDIUM))
                    .color(p.secondary)
                    .single_line()
                    .px(12.0)
                    .pt(if at == 0 { 6.0 } else { 12.0 })
                    .pb(4.0),
            );
        }
        let selected = palette.selected.as_ref() == Some(item);
        let content = match item {
            Item::Ask => ask_row(s, p, palette),
            Item::Recent(id) => match s.meeting(id) {
                Some(m) => line(p, &I::NOTES, plain(p, &m.title), Some(m.date.clone()), None),
                None => continue,
            },
            Item::Found { .. } => match palette.hit(item) {
                Some(found) => found_row(s, p, found),
                None => continue,
            },
            Item::Command(command) => line(
                p,
                command.icon(),
                plain(p, &command.title(s)),
                command.note(s).map(str::to_string),
                command.keys().map(keys),
            ),
            Item::Option(i) => match palette.choice.as_ref().and_then(|c| c.options.get(*i)) {
                Some(o) => line(p, &I::NOTES, plain(p, &o.label), o.checked.then(|| "Current".to_string()), None),
                None => continue,
            },
        };
        let picked = item.clone();
        let ask_for = (picked == Item::Ask).then(|| typed.to_lowercase());
        let mut r =
            el().key(palette::row_key(at))
                .role("option")
                .w_full()
                // Inside the list's 6 pt inset of a 12 pt panel.
                .radius(6.0)
                .child(content)
                .on_press(move |s: &mut App, tx: &mut Tx| {
                    if ask_for.as_ref().is_none_or(|text| {
                        s.palette.as_ref().is_some_and(|p| p.query.text.trim().to_lowercase() == *text)
                    }) {
                        palette::activate(s, tx, &picked, dark);
                    }
                });
        r = if selected { r.fill(p.selected) } else { r.hover(p.hover) };
        list = list.child(r);
    }
    col().key("palette-scroll").w_full().shrink().min_h(0.0).child(list).scroll(ScrollSpec { stick_bottom: false })
}

/// Text in the row's own ink.
fn plain(p: &Pal, words: &str) -> El {
    text(words.to_string()).font(ui(13.5, 400.0)).color(p.text).single_line().truncate()
}

/// A row: an icon, its words with a line under them, and a hint at the end.
fn line(p: &Pal, glyph: &'static rune::Icon, main: El, under: Option<String>, hint: Option<String>) -> El {
    let mut words = col().gap(2.0).grow(1.0).shrink().min_w(0.0).child(main);
    if let Some(under) = under {
        words = words.child(text(under).font(ui(11.5, 400.0)).color(p.secondary).single_line().truncate());
    }
    let mut r = row()
        .w_full()
        .min_h(36.0)
        .px(12.0)
        .py(6.0)
        .gap(10.0)
        .center_y()
        .child(el().size(16.0, 16.0).center().child(icon(glyph, 13.0).color(p.secondary)))
        .child(words);
    if let Some(hint) = hint {
        r = r.child(text(hint).font(shortcut(11.0)).color(p.secondary).single_line());
    }
    r
}

fn found_row(s: &App, p: &Pal, found: &(String, crate::app::Match)) -> El {
    let (id, hit) = found;
    let Some(m) = s.meeting(id) else { return el() };
    let glyph = match hit.place {
        Place::Title => &I::SEARCH,
        Place::MyNotes => &I::PEN,
        Place::Notes => &I::NOTES,
        Place::Transcript => &I::TRANSCRIPT,
    };
    let main = match &hit.snippet {
        Some(snippet) => {
            let spans = vec![Span::new(snippet.hit.0, snippet.hit.1).color(p.text).weight(SEMIBOLD)];
            rich(snippet.text.clone(), spans).font(ui(13.5, 400.0)).color(p.secondary).single_line().truncate()
        }
        None => plain(p, &m.title),
    };
    let place = match hit.place {
        Place::Title => m.date.clone(),
        Place::MyNotes => format!("{} · your notes", m.title),
        Place::Notes => format!("{} · notes", m.title),
        Place::Transcript => m.title.clone(),
    };
    let at = hit.at_seconds.map(clock);
    line(p, glyph, main, Some(place), at)
}

fn ask_row(s: &App, p: &Pal, palette: &Palette) -> El {
    let typed = palette.shown_query();
    if let Some(Err(why)) = &palette.model {
        let r = line(
            p,
            &I::WARNING,
            text("Asking needs a notes model").font(ui(13.5, MEDIUM)).color(p.text).single_line(),
            Some(format!("{} Set one up in Settings → Notes.", first_sentence(why))),
            Some(keys("↩")),
        );
        return r.help(why.clone());
    }
    let about = match s.open() {
        Some(m) if !palette.everywhere => format!("About {}", m.title),
        _ => "Across all your meetings".to_string(),
    };
    let quoted = format!("Ask “{typed}”");
    let spans = vec![Span::new(0, "Ask".len()).color(p.accent).weight(SEMIBOLD)];
    line(
        p,
        &I::ASK,
        rich(quoted, spans).font(ui(13.5, 400.0)).color(p.text).single_line().truncate(),
        Some(about),
        Some(keys("⇥")),
    )
}

/// The question's answer, as far as it has come, with the meetings it cites.
fn answer(s: &App, p: &Pal, asking: &Asking) -> El {
    let all = asking.meeting.is_none();
    let mut c = col().key("palette-answer").w_full().px(20.0).pt(14.0).pb(16.0).gap(10.0);
    c = c.child(scope(s, p, asking));
    if let Some(problem) = &asking.problem {
        return finish(c.child(failure(p, problem)));
    }
    // While it arrives, a citation still being written isn't shown as raw brackets.
    let shown = if asking.done { asking.answer.as_str() } else { ask::settled(&asking.answer) };
    if shown.trim().is_empty() {
        let reading = match (asking.sources.len(), &asking.meeting) {
            (_, Some(_)) => "Reading the meeting…".to_string(),
            (0, None) => "Looking through your meetings…".to_string(),
            (1, None) => "Reading 1 meeting…".to_string(),
            (n, None) => format!("Reading {n} meetings…"),
        };
        let spinner = Spinner::new().size(13.0).build(&crate::ui::look(p.dark).k);
        return finish(
            c.child(
                row()
                    .key("palette-reading")
                    .role("status")
                    .gap(8.0)
                    .center_y()
                    .child(spinner)
                    .child(text(reading).font(ui(13.0, 400.0)).color(p.secondary).single_line()),
            ),
        );
    }
    for (i, block) in shown.trim().split('\n').filter(|l| !l.trim().is_empty()).enumerate() {
        c = c.child(paragraph(p, &asking.sources, all, block, i));
    }
    if !asking.done {
        c = c.child(
            row()
                .key("palette-writing")
                .role("status")
                .label("Still answering")
                .child(Spinner::new().size(11.0).build(&crate::ui::look(p.dark).k)),
        );
    }
    let cited = cited(&asking.answer, &asking.sources);
    if asking.done && !cited.is_empty() {
        c = c.child(sources(s, p, &asking.sources, &cited));
    }
    finish(c)
}

fn finish(c: El) -> El {
    col().key("palette-scroll").w_full().shrink().min_h(0.0).child(c).scroll(ScrollSpec { stick_bottom: false })
}

/// Which meeting the answer is about, and the choice of the other.
fn scope(s: &App, p: &Pal, asking: &Asking) -> El {
    let mut r = row().w_full().gap(2.0).ml(-10.0).center_y();
    if let Some(m) = s.open() {
        let here = asking.meeting.is_some();
        r = r
            .child(
                ChromeButton::new("scope-meeting", "This meeting")
                    .style(Chrome::Text)
                    .on(here)
                    .build(p)
                    .help(m.title.clone())
                    .on_press(|s: &mut App, tx: &mut Tx| palette::toggle_scope(s, tx, false)),
            )
            .child(
                ChromeButton::new("scope-all", "All meetings")
                    .style(Chrome::Text)
                    .on(!here)
                    .build(p)
                    .on_press(|s: &mut App, tx: &mut Tx| palette::toggle_scope(s, tx, true)),
            );
    } else {
        r = r.child(text("All meetings").font(ui(12.5, MEDIUM)).color(p.secondary).single_line().px(10.0));
    }
    r
}

/// One line of the answer: a paragraph, or a point of a list.
fn paragraph(p: &Pal, sources: &[Source], all: bool, block: &str, i: usize) -> El {
    let block = block.trim();
    let (bullet, body) =
        match block.strip_prefix("- ").or_else(|| block.strip_prefix("* ")).or_else(|| block.strip_prefix("• ")) {
            Some(rest) => (true, rest),
            None => (false, block.trim_start_matches('#').trim_start()),
        };
    let (words, spans, links) = styled(p, sources, all, body);
    let mut t = rich(words, spans).font(ui(14.0, 400.0).lines(1.55)).color(p.text).wrap().selectable(true);
    for link in links {
        t = t.link(link);
    }
    let t = t
        .on_link(|s: &mut App, id: &str, tx: &mut Tx| {
            if let Some((source, at_ms)) = parse_link(id) {
                follow(s, tx, source, at_ms);
            }
        })
        .grow(1.0)
        .shrink()
        .min_w(0.0);
    let r = row().key(format!("answer-{i}")).w_full().items_start();
    if bullet {
        r.gap(8.0).child(text("•").font(ui(14.0, 400.0).lines(1.55)).color(p.tertiary)).child(t)
    } else {
        r.child(t)
    }
}

/// An answer's words with bold markers taken out and each citation written as a link: the
/// time for one meeting, the meeting's title and time for several (the title once, for times
/// cited together from the same meeting).
fn styled(p: &Pal, sources: &[Source], all: bool, body: &str) -> (String, Vec<Span>, Vec<Link>) {
    let (mut words, mut spans, mut links) = (String::new(), Vec::new(), Vec::new());
    let mut bold = false;
    for piece in ask::pieces(body, sources.len()) {
        match piece {
            Piece::Text(part) => {
                for (n, run) in part.split("**").enumerate() {
                    if n > 0 {
                        bold = !bold;
                    }
                    let start = words.len();
                    words.push_str(run);
                    if bold && !run.is_empty() {
                        spans.push(Span::new(start, words.len()).weight(SEMIBOLD));
                    }
                }
            }
            Piece::Cite(cites) => {
                let mut before = None;
                for cite in cites {
                    let Some(source) = sources.get(cite.source - 1) else { continue };
                    let again = before.replace(cite.source) == Some(cite.source);
                    // One chip never breaks across lines.
                    let label = match (all && !again, cite.at_ms) {
                        (true, Some(ms)) => format!("{}\u{a0}{}", short(&source.title), runola_core::api::clock(ms)),
                        (true, None) => short(&source.title),
                        (false, Some(ms)) => runola_core::api::clock(ms),
                        (false, None) => "notes".to_string(),
                    };
                    words.push('\u{a0}');
                    let start = words.len();
                    words.push_str(&label);
                    let range = start..words.len();
                    spans.push(
                        Span::new(range.start, range.end)
                            .color(p.accent_ink)
                            .weight(MEDIUM)
                            .bg(p.accent.alpha(0.1), 2.0),
                    );
                    let help = match cite.at_ms {
                        Some(ms) => format!("Show {} at {}", source.title, runola_core::api::clock(ms)),
                        None => format!("Open {}", source.title),
                    };
                    links.push(
                        Link::new(range, link_id(cite.source, cite.at_ms))
                            .label(help.clone())
                            .help(help)
                            .hover(LinkPaint::new().bg(p.accent.alpha(0.2))),
                    );
                }
            }
        }
    }
    (words, spans, links)
}

fn short(title: &str) -> String {
    if title.chars().count() <= SHORT_TITLE {
        return title.replace(' ', "\u{a0}");
    }
    let cut: String = title.chars().take(SHORT_TITLE).collect();
    let at_word = cut.rfind(' ').filter(|i| *i > SHORT_TITLE / 2).map_or(cut.as_str(), |i| &cut[..i]);
    format!("{}…", at_word.trim_end_matches([',', ':', ' '])).replace(' ', "\u{a0}")
}

/// The first sentence of a reason, for a line with no room for more.
fn first_sentence(why: &str) -> &str {
    why.find(". ").map_or(why, |at| &why[..=at])
}

fn link_id(source: usize, at_ms: Option<u64>) -> String {
    match at_ms {
        Some(ms) => format!("cite:{source}:{ms}"),
        None => format!("cite:{source}:"),
    }
}

fn parse_link(id: &str) -> Option<(usize, Option<u64>)> {
    let (source, at) = id.strip_prefix("cite:")?.split_once(':')?;
    Some((source.parse().ok()?, at.parse().ok()))
}

/// Goes to a cited moment: the meeting, at the line said then. It is found by its stable id,
/// so a meeting renamed since still opens.
fn follow(s: &mut App, tx: &mut Tx, source: usize, at_ms: Option<u64>) {
    let Some(uid) = s
        .palette
        .as_ref()
        .and_then(|p| p.ask.as_ref())
        .and_then(|a| a.sources.get(source.wrapping_sub(1)))
        .map(|source| source.uid.clone())
    else {
        return;
    };
    let Some(id) = palette::cited_meeting(s, &uid) else {
        return s.say("That meeting isn’t in the list any more.");
    };
    palette::close(s, tx);
    palette::jump_to_moment(s, &id, at_ms);
}

/// The meetings an answer cites, each with the first moment it cites there, in order.
fn cited(answer: &str, sources: &[Source]) -> Vec<(usize, Option<u64>)> {
    let mut out: Vec<(usize, Option<u64>)> = Vec::new();
    for piece in ask::pieces(answer, sources.len()) {
        let Piece::Cite(cites) = piece else { continue };
        for cite in cites {
            match out.iter_mut().find(|(n, _)| *n == cite.source) {
                Some((_, at)) if at.is_none() => *at = cite.at_ms,
                Some(_) => {}
                None => out.push((cite.source, cite.at_ms)),
            }
        }
    }
    out
}

/// The cited meetings, to go to.
fn sources(s: &App, p: &Pal, all: &[Source], cited: &[(usize, Option<u64>)]) -> El {
    let mut c = col().key("palette-sources").w_full().pt(6.0).gap(2.0).child(
        text(if cited.len() == 1 { "From" } else { "From these meetings" })
            .font(ui(11.5, MEDIUM))
            .color(p.secondary)
            .single_line()
            .pb(2.0),
    );
    for &(n, at_ms) in cited {
        let Some(source) = all.get(n - 1) else { continue };
        let known = palette::cited_meeting(s, &source.uid).is_some();
        let at = at_ms.map(runola_core::api::clock);
        let r = row()
            .key(format!("source-{n}"))
            .role("link")
            .label(format!("Show {}", source.title))
            .w_full()
            .h(32.0)
            .px(10.0)
            .ml(-10.0)
            .gap(10.0)
            .center_y()
            .radius(7.0)
            .hover(p.hover)
            .child(icon(&I::NOTES, 12.0).color(p.secondary))
            .child(
                text(source.title.clone())
                    .font(ui(13.0, MEDIUM))
                    .color(if known { p.text } else { p.secondary })
                    .single_line()
                    .truncate()
                    .shrink()
                    .min_w(0.0),
            )
            .child(text(source.date.clone()).font(mono(11.5, 400.0)).color(p.secondary).single_line())
            .child(el().grow(1.0))
            .child(text(at.unwrap_or_default()).font(mono(11.0, 400.0)).color(p.accent_ink).single_line());
        c = c.child(r.on_press(move |s: &mut App, tx: &mut Tx| follow(s, tx, n, at_ms)));
    }
    c
}

fn failure(p: &Pal, problem: &str) -> El {
    let r = row()
        .key("palette-problem")
        .role("alert")
        .w_full()
        .padding(11.0)
        .gap(8.0)
        .items_start()
        .radius(10.0)
        .fill(p.red.alpha(0.07))
        .border(1.0, p.red.alpha(0.22))
        .child(icon(&I::WARNING, 12.0).color(p.red).mt(3.0))
        .child(
            text(problem.to_string())
                .font(ui(13.0, 400.0).lines(1.4))
                .color(p.text)
                .wrap()
                .selectable(true)
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        );
    col().w_full().gap(8.0).child(r).child(
        ChromeButton::new("palette-notes-settings", "Notes settings")
            .style(Chrome::Text)
            .icon(&I::GEAR, 12.0)
            .build(p)
            .ml(-10.0)
            .on_press(|s: &mut App, tx: &mut Tx| {
                palette::close(s, tx);
                palette::settings_at(s, tx, Page::Notes);
            }),
    )
}

/// What the footer says, and in what order it gives way as the palette narrows. Each is
/// dropped when the line is too long for its panel, the first of these first: who answers
/// (it only repeats Settings), then "Move" (the arrows are known), then "Ask" (Tab), then
/// "Ask again". What stays last is what gets you out or on: "Open" and "Back".
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hint {
    Who,
    Move,
    Ask,
    AskAgain,
    Open,
    Back,
    Copy,
}

/// The hints a panel `width` points wide has room for, in the order they are shown.
pub fn hints(asking: Option<&Asking>, choosing: bool, width: f32) -> Vec<Hint> {
    let mut shown: Vec<Hint> = match asking {
        // A choice isn't asked about, and nobody answers it.
        None if choosing => vec![Hint::Move, Hint::Open, Hint::Back],
        None => vec![Hint::Move, Hint::Open, Hint::Ask],
        Some(a) => {
            let mut v = Vec::new();
            if a.done {
                v.push(Hint::AskAgain);
            }
            v.push(Hint::Back);
            if a.done && a.problem.is_none() && !a.answer.trim().is_empty() {
                v.push(Hint::Copy);
            }
            v
        }
    };
    // "Answers from <model>" takes what the others leave, down to nothing, so it is shown only
    // when there is plenty.
    if !choosing {
        shown.push(Hint::Who);
    }
    let room = |shown: &[Hint]| shown.iter().map(|h| hint_width(*h)).sum::<f32>() + 14.0 * shown.len() as f32;
    for drop in [Hint::Who, Hint::Move, Hint::Ask, Hint::AskAgain, Hint::Copy] {
        if room(&shown) <= width - 32.0 {
            break;
        }
        shown.retain(|h| *h != drop);
    }
    shown
}

/// About how wide a hint is, in points.
fn hint_width(hint: Hint) -> f32 {
    match hint {
        Hint::Who => 150.0,
        Hint::Move => 54.0,
        Hint::Open => 56.0,
        Hint::Ask => 44.0,
        Hint::AskAgain => 82.0,
        Hint::Back => 66.0,
        Hint::Copy => 104.0,
    }
}

/// The keys, and who answers.
fn footer(p: &Pal, palette: &Palette, width: f32) -> El {
    let hint = |key: &str, what: &str| {
        row()
            .gap(5.0)
            .center_y()
            .child(text(keys(key)).font(shortcut(11.0)).color(p.secondary).single_line())
            .child(text(what.to_string()).font(ui(11.5, 400.0)).color(p.secondary).single_line())
    };
    let mut r = row().key("palette-footer").w_full().h(36.0).px(16.0).gap(14.0).center_y();
    let shown = hints(palette.ask.as_ref(), palette.choice.is_some(), width);
    for h in &shown {
        r = match h {
            Hint::Move => r.child(hint("↑↓", "Move")),
            Hint::Open => r.child(hint("↩", if palette.choice.is_some() { "Choose" } else { "Open" })),
            Hint::Ask => r.child(hint("⇥", "Ask")),
            Hint::AskAgain => r.child(hint("↩", "Ask again")),
            Hint::Back => r.child(hint("esc", "Back")),
            Hint::Copy => {
                let Some(asking) = &palette.ask else { continue };
                let copy = ask::plain(&asking.answer, &asking.sources);
                r.child(
                    ChromeButton::new("palette-copy", "Copy answer")
                        .style(Chrome::Text)
                        .icon(&I::COPY, 12.0)
                        .build(p)
                        .h(24.0)
                        .on_press(move |s: &mut App, tx: &mut Tx| {
                            tx.copy(copy.clone());
                            s.say("Answer copied");
                        }),
                )
            }
            Hint::Who => r,
        };
    }
    r = r.child(el().grow(1.0));
    let who = match &palette.model {
        Some(Ok(model)) => format!("Answers from {model}"),
        Some(Err(_)) => "No notes model set up".to_string(),
        None => String::new(),
    };
    if shown.contains(&Hint::Who) {
        r = r.child(text(who).font(ui(11.5, 400.0)).color(p.secondary).single_line().truncate().shrink().min_w(0.0));
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_palette_is_640_wide_or_what_the_window_leaves_after_its_margins() {
        assert_eq!(width_in(0.0), 640.0, "before layout");
        assert_eq!(width_in(1240.0), 640.0);
        assert_eq!(width_in(664.0), 640.0);
        assert_eq!(width_in(420.0), 396.0);
        assert_eq!(width_in(crate::window_state::MIN_SIZE.0), 640.0, "the smallest window has room");
        assert_eq!(width_in(10.0), 0.0);
    }

    #[test]
    fn the_footer_gives_way_from_the_least_useful_hint_and_keeps_open_and_back() {
        use Hint::*;
        assert_eq!(hints(None, false, 640.0), [Move, Open, Ask, Who]);
        assert_eq!(hints(None, false, 396.0), [Move, Open, Ask, Who]);
        assert_eq!(hints(None, false, 340.0), [Move, Open, Ask]);
        assert_eq!(hints(None, false, 220.0), [Open, Ask]);
        assert_eq!(hints(None, false, 150.0), [Open]);
        assert_eq!(hints(None, false, 0.0), [Open], "never fewer than what gets you on");
        assert_eq!(hints(None, true, 640.0), [Move, Open, Back], "a choice has no asking and no answers");
    }

    #[test]
    fn a_citation_is_shown_short_and_goes_where_it_says() {
        let p = Pal::new(false);
        let source =
            Source { n: 1, id: "roadmap".into(), uid: "m1".into(), title: "Pricing call".into(), date: "Tue".into() };
        let (words, spans, links) =
            styled(&p, std::slice::from_ref(&source), false, "**$12** a seat [M1 01:12], annual [M1].");
        assert_eq!(words, "$12 a seat\u{a0}01:12, annual\u{a0}notes.");
        assert_eq!(spans.len(), 3, "the bold, then each citation");
        assert_eq!(links.len(), 2);
        assert_eq!(parse_link(&link_id(1, Some(72_000))), Some((1, Some(72_000))));
        assert_eq!(parse_link(&link_id(2, None)), Some((2, None)));
        let (words, _, _) = styled(&p, std::slice::from_ref(&source), true, "Yes [M1 01:12].");
        assert_eq!(words, "Yes\u{a0}Pricing\u{a0}call\u{a0}01:12.", "a chip never breaks");
        assert_eq!(short("Q1 roadmap review and pricing follow-up with Priya"), "Q1\u{a0}roadmap…");
        let (words, _, links) = styled(&p, std::slice::from_ref(&source), true, "No [M1 13:02; M1 13:15].");
        assert_eq!(words, "No\u{a0}Pricing\u{a0}call\u{a0}13:02\u{a0}13:15.", "the title once");
        assert_eq!(links.len(), 2);
    }

    #[test]
    fn the_meetings_cited_are_listed_once_at_their_first_moment() {
        let source =
            |n: usize| Source { n, id: format!("m{n}"), uid: String::new(), title: String::new(), date: String::new() };
        let sources = [source(1), source(2)];
        let found = cited("a [M2] b [M1 00:05] c [M2 01:00; M1 00:09]", &sources);
        assert_eq!(found, [(2, Some(60_000)), (1, Some(5_000))]);
    }
}
