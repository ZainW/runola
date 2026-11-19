//! The Action items page: what every meeting's notes say is to be done, open first, by meeting,
//! newest first, with a box to tick each off.

use std::borrow::Cow;
use std::rc::Rc;

use rune::text::Span;
use rune::{El, GrowthSpec, ScrollSpec, Tx, col, el, icon, rich, row, text};
use runola_core::overview::{At, Show};

use crate::app::App;
use crate::ui::components::{Chrome, ChromeButton, checkbox, message, rule};
use crate::ui::icons as I;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{MEDIUM, Pal, READING_WIDTH, SEMIBOLD, mono, serif, ui};

pub fn page(s: &App, p: &Pal) -> El {
    let found = s.overview.items(s.show, s.mine);
    let (open, yours) = s.overview.open_count();
    let mut page = col().key("items-page").w_full().px(36.0).pt(30.0).pb(48.0).child(header(s, p, open, yours));
    page = page.child(el().w_full().pt(8.0).child(list(s, p, found)));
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
                s.show = show;
            },
        ));
    }
    r = r.child(el().w(1.0).h(16.0).mx(6.0).fill(p.line)).child(
        ChromeButton::new("mine", "Mine")
            .style(Chrome::Text)
            .on(s.mine)
            .build(p)
            .help("Only the ones for you: “Me”, “You”, or your name")
            .on_press_tx(|s: &mut App, tx: &mut Tx| {
                tx.instant();
                s.mine = !s.mine;
            }),
    );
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
                s.say(if count == 1 { "1 open item copied".to_string() } else { format!("{count} open items copied") });
            }),
    );
    col().w_full().child(r).child(rule(p))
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
        let line = match (s.indexed || s.engine.is_none(), s.show, s.mine) {
            (false, _, _) => "Reading your meetings…",
            _ if s.overview.entries.iter().all(|e| e.items.is_empty()) => {
                "No action items yet. When a meeting’s notes say who is doing what, it shows up here."
            }
            (_, Show::Open, true) => "Nothing open is yours.",
            (_, Show::Open, false) => "Nothing open. Everything from your meetings is done.",
            (_, Show::Done, _) => "Nothing ticked off yet.",
            (_, Show::All, _) => "None of the action items are yours.",
        };
        return el().key("items-empty").w_full().pt(40.0).center().child(message(p, Some(&I::CHECKLIST), &[line]));
    }
    let mut lines = Vec::new();
    let mut last: Option<(usize, bool)> = None;
    for at in found {
        let done = s.overview.entries[at.entry].done.get(at.item).copied().unwrap_or(false);
        if done && last.is_some_and(|(_, d)| !d) {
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
                Line::Meeting { entry, done } => Cow::Owned(format!("m-{}-{done}", s.overview.entries[*entry].id)),
                Line::Item(entry, item) => Cow::Owned(format!("i-{}-{item}", s.overview.entries[*entry].id)),
            },
            move |s: &App, i| {
                let p = &crate::ui::look(dark).p;
                match &lines[i] {
                    Line::Done => text("Done").font(ui(11.5, MEDIUM)).color(p.tertiary).single_line().pt(26.0).pb(2.0),
                    Line::Meeting { entry, .. } => meeting_heading(s, p, *entry),
                    Line::Item(entry, item) => item_row(s, p, At { entry: *entry, item: *item }, false),
                }
            },
        )
}

/// The meeting a group of items came from. It opens the meeting.
fn meeting_heading(s: &App, p: &Pal, entry: usize) -> El {
    let e = &s.overview.entries[entry];
    let id = e.id.clone();
    row()
        .key(format!("from-{}", e.id))
        .role("button")
        .label(format!("Open {}", e.title))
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
        .child(text(date(&e.started_at)).font(mono(11.0, 400.0)).color(p.tertiary).single_line())
        .child(icon(&I::CHEVRON_RIGHT, 11.0).color(p.tertiary).group_color(p.accent))
        .on_press_tx(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.select(&id);
        })
}

/// One action item with its box. `from` adds the meeting it came from, for pages that don't
/// group by meeting.
pub fn item_row(s: &App, p: &Pal, at: At, from: bool) -> El {
    let e = &s.overview.entries[at.entry];
    let item = &e.items[at.item];
    let done = e.done.get(at.item).copied().unwrap_or(false);
    let mut content = String::new();
    let mut spans = Vec::new();
    if let Some(owner) = &item.owner {
        content.push_str(owner);
        let ink = if s.overview.is_yours(item) { p.accent } else { p.text };
        spans.push(Span::new(0, content.len()).weight(SEMIBOLD).color(if done { p.tertiary } else { ink }));
        content.push_str("  ");
    }
    content.push_str(&item.text);
    let mut body = col().gap(3.0).grow(1.0).shrink().min_w(0.0).child(
        rich(content, spans)
            .font(serif(15.5, 400.0).lines(1.5))
            .color(if done { p.tertiary } else { p.text })
            .wrap()
            .selectable(true),
    );
    for detail in &item.detail {
        body = body.child(text(detail.clone()).font(ui(12.5, 400.0).lines(1.45)).color(p.secondary).wrap());
    }
    if from {
        let id = e.id.clone();
        body = body.child(
            row()
                .key("from")
                .role("button")
                .label(format!("Open {}", e.title))
                .gap(6.0)
                .center_y()
                .hover_group()
                .child(
                    text(e.title.clone())
                        .font(ui(12.0, 400.0))
                        .color(p.tertiary)
                        .group_color(p.accent)
                        .single_line()
                        .truncate()
                        .shrink()
                        .min_w(0.0),
                )
                .child(text("·").font(ui(12.0, 400.0)).color(p.tertiary))
                .child(text(date(&e.started_at)).font(mono(11.0, 400.0)).color(p.tertiary).single_line())
                .on_press_tx(move |s: &mut App, tx: &mut Tx| {
                    tx.instant();
                    s.select(&id);
                }),
        );
    }
    let (id, index, words) = (e.id.clone(), at.item, item.text.clone());
    let label = item.line();
    row()
        .key(format!("item-{}-{}", e.id, at.item))
        .w_full()
        .gap(8.0)
        .items_start()
        .py(4.0)
        .child(checkbox(p, format!("tick-{}-{}", e.id, at.item), &label, done).on_press_tx(
            move |s: &mut App, tx: &mut Tx| {
                tx.instant();
                s.mark_item(&id, index, &words, !done);
            },
        ))
        .child(body.pt(1.0))
}

/// "Tue 10 Nov", with the year when it isn't this one.
pub fn date(at: &jiff::Zoned) -> String {
    if at.year() == jiff::Zoned::now().year() {
        at.strftime("%a %-d %b").to_string()
    } else {
        at.strftime("%-d %b %Y").to_string()
    }
}

pub fn plural(n: usize, what: &str) -> String {
    if n == 1 { format!("1 {what}") } else { format!("{n} {what}s") }
}
