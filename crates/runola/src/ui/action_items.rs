//! The Action items page: what every meeting's notes say is to be done, open first, by meeting,
//! newest first, with a box to tick each off. The row an item is drawn with is the same here,
//! on a person's page and in the meeting's own notes.

use std::borrow::Cow;
use std::rc::Rc;

use rune::text::Span;
use rune::{El, GrowthSpec, ScrollSpec, Tx, col, el, icon, rich, row, text};
use runola_core::action_items::Item;
use runola_core::overview::{At, Show};

use crate::app::App;
use crate::ui::components::{Chrome, ChromeButton, checkbox, message, rule};
use crate::ui::icons as I;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{MEDIUM, Pal, READING_WIDTH, SEMIBOLD, mono, serif, ui};

pub fn page(s: &App, p: &Pal) -> El {
    let found = s.shown_items(s.show, s.overview.items(Show::All, s.mine));
    let (open, yours) = s.overview.open_count();
    let column = col()
        .w_full()
        .max_w(READING_WIDTH)
        .child(header(s, p, open, yours))
        .child(el().w_full().pt(8.0).child(list(s, p, found)));
    let page = col().key("items-page").w_full().px(36.0).pt(30.0).pb(48.0).child(column);
    col().key("items-scroll").w_full().h_full().min_h(0.0).child(page).scroll(ScrollSpec { stick_bottom: false })
}

fn header(s: &App, p: &Pal, open: usize, yours: usize) -> El {
    let meetings = s.overview.entries.iter().filter(|e| e.done.iter().any(|d| !d)).count();
    let summary = match (open, yours) {
        (0, _) => "Nothing open.".to_string(),
        (1, _) => format!("1 open, from {}", plural(meetings, "meeting")),
        (n, 0) => format!("{n} open across {}", plural(meetings, "meeting")),
        (n, y) => format!("{n} open across {}, {y} of them yours", plural(meetings, "meeting")),
    };
    let head = col()
        .w_full()
        .max_w(READING_WIDTH)
        .gap(8.0)
        .child(text("Action items").font(serif(27.0, 700.0).lines(1.3)).color(p.text))
        .child(text(summary).font(ui(13.0, 400.0)).color(p.secondary).single_line());
    col().w_full().child(head).child(controls(s, p))
}

/// Open, Done or All, whether only yours, and copying what is open.
fn controls(s: &App, p: &Pal) -> El {
    let mut r = row().key("items-controls").w_full().gap(2.0).pt(22.0).pb(8.0).center_y().flex_wrap();
    for (show, key, title) in
        [(Show::Open, "show-open", "Open"), (Show::Done, "show-done", "Done"), (Show::All, "show-all", "All")]
    {
        let count = s.overview.items(show, s.mine).len();
        let title = if show == Show::All || count == 0 { title.to_string() } else { format!("{title} {count}") };
        r = r.child(ChromeButton::new(key, title).style(Chrome::Text).on(s.show == show).build(p).on_press_tx(
            move |s: &mut App, tx: &mut Tx| {
                tx.instant();
                s.lingering.clear();
                s.show = show;
            },
        ));
    }
    r = r.child(el().w(10.0)).child(mine_toggle(s, p));
    let open = !s.overview.items(Show::Open, s.mine).is_empty();
    r = r.child(el().grow(1.0)).child(
        ChromeButton::new("copy-items", "Copy open items")
            .icon(&I::COPY, 12.0)
            .style(Chrome::Text)
            .enabled(open)
            .build(p)
            .help("Copy the open items as a Markdown checklist")
            .on_press_tx(|s: &mut App, tx: &mut Tx| {
                let count = s.overview.items(Show::Open, s.mine).len();
                tx.copy(s.open_items_markdown());
                s.say(format!("{} copied", plural(count, "open item")));
            }),
    );
    col().w_full().child(r).child(rule(p))
}

/// Mine narrows whichever of Open, Done and All is chosen, so it is a switch of its own: a
/// pill that fills with the accent and shows a tick while on.
fn mine_toggle(s: &App, p: &Pal) -> El {
    let on = s.mine;
    let mut pill = row()
        .key("mine")
        .role("checkbox")
        .label("Only mine")
        .checked(on)
        .focusable(true)
        .keyboard_focus_only()
        .h(26.0)
        .px(10.0)
        .gap(5.0)
        .center_y()
        .radius(13.0)
        .help("Only the ones for you: “Me”, “You”, or your name");
    pill = if on {
        pill.fill(p.accent.alpha(0.12))
            .border(1.0, p.accent.alpha(0.4))
            .hover(p.accent.alpha(0.18))
            .child(icon(&I::CHECK, 11.0).color(p.accent))
            .child(text("Mine").font(ui(12.5, MEDIUM)).color(p.accent).single_line())
    } else {
        pill.border(1.0, p.line)
            .hover(p.hover)
            .child(text("Mine").font(ui(12.5, MEDIUM)).color(p.secondary).single_line())
    };
    pill.press(p.selected).on_press_tx(|s: &mut App, tx: &mut Tx| {
        tx.instant();
        s.lingering.clear();
        s.mine = !s.mine;
    })
}

/// A heading for done items under open ones, a meeting, or one of its items.
#[derive(Hash)]
enum Line {
    Done,
    Meeting { entry: usize, done: bool },
    Item(usize, usize),
}

fn list(s: &App, p: &Pal, found: Vec<At>) -> El {
    if found.is_empty() {
        let line = match (s.indexed || s.engine.is_none(), &s.overview_problem, s.show, s.mine) {
            (false, _, _, _) => "Reading your meetings…".to_string(),
            (_, Some(why), _, _) => format!("Your meetings couldn’t be read: {why}"),
            _ if s.overview.entries.iter().all(|e| e.items.is_empty()) => {
                "No action items yet. When a meeting’s notes say who is doing what, it shows up here.".into()
            }
            (_, _, Show::Open, true) => "Nothing open is yours.".into(),
            (_, _, Show::Open, false) => "Nothing open. Everything from your meetings is done.".into(),
            (_, _, Show::Done, true) => "Nothing of yours is ticked off yet.".into(),
            (_, _, Show::Done, false) => "Nothing ticked off yet.".into(),
            (_, _, Show::All, _) => "None of the action items are yours.".into(),
        };
        return el().key("items-empty").w_full().pt(40.0).center().child(message(p, Some(&I::CHECKLIST), &[&line]));
    }
    let mut lines = Vec::new();
    let mut last: Option<(usize, bool)> = None;
    for at in found {
        // Where an item shows: as it was when the page opened, if it was ticked since.
        let done = s.overview.entries[at.entry].is_done(at.item) != s.lingers(at);
        if done && last.is_none_or(|(_, d)| !d) && s.show == Show::All {
            lines.push(Line::Done);
        }
        if last != Some((at.entry, done)) {
            lines.push(Line::Meeting { entry: at.entry, done });
            last = Some((at.entry, done));
        }
        lines.push(Line::Item(at.entry, at.item));
    }
    let lines = Rc::new(lines);
    let (keys, dark) = (lines.clone(), p.dark);
    let version = (&*lines, s.overview.entries.len());
    col()
        .key("item-rows")
        .w_full()
        .max_w(READING_WIDTH)
        .growth(GrowthSpec::default())
        .virtual_rows_version(version)
        .virtual_rows(
            lines.len(),
            34.0,
            move |s: &App, i| match &keys[i] {
                Line::Done => Cow::Borrowed("h-done"),
                Line::Meeting { entry, done } => Cow::Owned(group_key(&s.overview.entries[*entry].id, *done)),
                Line::Item(entry, item) => Cow::Owned(format!("i-{}-{item}", s.overview.entries[*entry].id)),
            },
            move |s: &App, i| {
                let p = &crate::ui::look(dark).p;
                match &lines[i] {
                    Line::Done => text("Done").font(ui(11.5, MEDIUM)).color(p.secondary).single_line().pt(26.0).pb(2.0),
                    Line::Meeting { entry, done } => meeting_heading(s, p, *entry, *done),
                    Line::Item(entry, item) => item_row(s, p, At { entry: *entry, item: *item }, false),
                }
            },
        )
}

/// The key of a meeting's group of items on the page, which coming back to the page scrolls to.
fn group_key(id: &str, done: bool) -> String {
    format!("m-{id}-{done}")
}

/// The meeting a group of items came from. It opens the meeting.
fn meeting_heading(s: &App, p: &Pal, entry: usize, done: bool) -> El {
    let e = &s.overview.entries[entry];
    let (id, back) = (e.id.clone(), group_key(&e.id, done));
    row()
        .key(format!("from-{}", e.id))
        .role("button")
        .label(format!("Open {}", e.title))
        .focusable(true)
        .keyboard_focus_only()
        .w_full()
        .pt(20.0)
        .pb(4.0)
        .gap(8.0)
        .center_y()
        .hover_group()
        .help("Open the meeting")
        .child(
            text(e.title.clone())
                .font(ui(13.0, SEMIBOLD))
                .color(p.text)
                .group_color(p.accent)
                .single_line()
                .truncate()
                .shrink()
                .min_w(0.0),
        )
        .child(text(date(&e.started_at)).font(mono(11.0, 400.0)).color(p.secondary).single_line())
        .child(icon(&I::CHEVRON_RIGHT, 11.0).color(p.tertiary).group_color(p.accent))
        .on_press_tx(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.open_from_page(&id, back.clone());
        })
}

/// An item from the library, with its box. `from` adds the meeting it came from, for pages
/// that don't group by meeting.
pub fn item_row(s: &App, p: &Pal, at: At, from: bool) -> El {
    let e = &s.overview.entries[at.entry];
    let item = &e.items[at.item];
    let done = e.is_done(at.item);
    let below = from.then(|| {
        let (id, back) = (e.id.clone(), format!("item-{}-{}", e.id, at.item));
        row()
            .key("from")
            .role("button")
            .label(format!("Open {}", e.title))
            .focusable(true)
            .keyboard_focus_only()
            .gap(6.0)
            .center_y()
            .hover_group()
            .child(
                text(e.title.clone())
                    .font(ui(12.0, 400.0))
                    .color(p.secondary)
                    .group_color(p.accent)
                    .single_line()
                    .truncate()
                    .shrink()
                    .min_w(0.0),
            )
            .child(text("·").font(ui(12.0, 400.0)).color(p.tertiary))
            .child(text(date(&e.started_at)).font(mono(11.0, 400.0)).color(p.secondary).single_line())
            .on_press_tx(move |s: &mut App, tx: &mut Tx| {
                tx.instant();
                s.open_from_page(&id, back.clone());
            })
    });
    action_row(p, &e.id, at.item, item, Look { done, yours: s.overview.is_yours(item), marked: false }, below)
}

/// How an action item is drawn: ticked or not, whether it is yours, and whether the notes it
/// is in mark your own words.
pub struct Look {
    pub done: bool,
    pub yours: bool,
    pub marked: bool,
}

/// One action item with its box, as every page and the notes draw it: the owner in semibold
/// (in the accent when it is you), then what is to be done, in the notes' reading face. In
/// notes that mark your own words, those keep full ink and the rest sits back. Ticking it
/// marks the item at `index` of meeting `id`.
pub fn action_row(p: &Pal, id: &str, index: usize, item: &Item, look: Look, below: Option<El>) -> El {
    let Look { done, yours, marked } = look;
    let mut content = String::new();
    let mut spans = Vec::new();
    if let Some(owner) = &item.owner {
        content.push_str(owner);
        let ink = if done {
            p.secondary
        } else if yours {
            p.accent
        } else {
            p.text
        };
        spans.push(Span::new(0, content.len()).weight(SEMIBOLD).color(ink));
        content.push_str("  ");
    }
    for run in crate::doc::runs(&item.markdown) {
        let start = content.len();
        content.push_str(&run.text);
        if marked && run.yours && !done {
            spans.push(Span::new(start, content.len()).color(p.text));
        }
    }
    let ink = match (done, marked) {
        (true, _) => p.secondary,
        (false, true) => p.secondary,
        (false, false) => p.text,
    };
    let mut body = col()
        .gap(2.0)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(rich(content, spans).font(serif(16.0, 400.0).lines(1.6)).color(ink).wrap().selectable(true));
    for detail in &item.detail {
        body = body.child(text(detail.clone()).font(ui(12.5, 400.0).lines(1.45)).color(p.secondary).wrap());
    }
    if let Some(below) = below {
        body = body.child(below);
    }
    let (meeting, owner, words) = (id.to_string(), item.owner.clone(), item.text.clone());
    row()
        .key(format!("item-{id}-{index}"))
        .w_full()
        .gap(6.0)
        .items_start()
        .pb(6.0)
        .child(checkbox(p, format!("tick-{id}-{index}"), &item.line(), done).ml(-4.0).mt(1.0).on_press_tx(
            move |s: &mut App, tx: &mut Tx| {
                tx.instant();
                s.mark_item(&meeting, index, owner.as_deref(), &words, !done);
            },
        ))
        .child(body)
}

/// "Tue 10 Nov", with the year when it isn't this one.
pub fn date(at: &jiff::ZonedDateTime) -> String {
    if at.year() == jiff::ZonedDateTime::now().year() {
        at.strftime("%a %-d %b").to_string()
    } else {
        at.strftime("%-d %b %Y").to_string()
    }
}

/// "1 meeting", "3 meetings", "2 people".
pub fn plural(n: usize, what: &str) -> String {
    match (n, what) {
        (1, _) => format!("1 {what}"),
        (_, "person") => format!("{n} people"),
        _ => format!("{n} {what}s"),
    }
}
