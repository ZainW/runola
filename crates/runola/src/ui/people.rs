//! The People pages: everyone named in your meetings, and one person's meetings and open
//! action items, where they can be renamed everywhere at once.

use std::borrow::Cow;

use rune::{El, GrowthSpec, ScrollSpec, TextEdit, Tx, col, el, icon, row, text};
use rune_kit::{Kit, TextInput};
use runola_core::action_items::key;
use runola_core::people::{self, Person};

use crate::app::{App, View, initials};
use crate::overview::PersonRename;
use crate::ui::action_items::{date, item_row, plural};
use crate::ui::components::{Chrome, ChromeButton, action_button, chip, length, message, rule, voice_disc};
use crate::ui::icons as I;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{BOLD, MEDIUM, Pal, READING_WIDTH, mono, serif, ui};

/// The margin either side of a page's reading column.
const PAGE_INSET: f32 = 36.0;

fn scroll(key: &str, page: El) -> El {
    col().key(key.to_string()).w_full().h_full().min_h(0.0).child(page).scroll(ScrollSpec { stick_bottom: false })
}

/// A colour for a person that stays theirs: from their name, not where they sit in a list.
fn tint(p: &Pal, person: &Person) -> rune::Color {
    let hash = person.key.bytes().fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize));
    p.voice(Some(hash))
}

pub fn list(s: &App, p: &Pal) -> El {
    let meetings: std::collections::BTreeSet<usize> =
        s.people.iter().flat_map(|p| p.meetings.iter().copied()).collect();
    let summary = match s.people.len() {
        0 => "Nobody yet.".to_string(),
        1 => format!("1 person named, across {}", plural(meetings.len(), "meeting")),
        n => format!("{n} people named, across {}", plural(meetings.len(), "meeting")),
    };
    let head = col()
        .w_full()
        .gap(8.0)
        .pb(18.0)
        .child(text("People").font(serif(27.0, BOLD).lines(1.3)).color(p.text))
        .child(text(summary).font(ui(13.0, 400.0)).color(p.secondary).single_line());
    let mut page = col()
        .key("people-page")
        .w_full()
        .max_w(READING_WIDTH + 2.0 * PAGE_INSET)
        .px(PAGE_INSET)
        .pt(30.0)
        .pb(48.0)
        .child(head)
        .child(rule(p));
    if s.people.is_empty() {
        let line = if s.indexed || s.engine.is_none() {
            "When you name the voices in a meeting, the people show up here with their meetings and what they’re doing."
        } else {
            "Reading your meetings…"
        };
        page = page.child(el().w_full().pt(40.0).center().child(message(p, Some(&I::PEOPLE), &[line])));
        return scroll("people-scroll", page);
    }
    let dark = p.dark;
    let count = s.people.len();
    let version = s.people.iter().map(|p| (&p.key, p.meetings.len())).collect::<Vec<_>>();
    let rows = col()
        .key("people-rows")
        .w_full()
        .pt(6.0)
        .growth(GrowthSpec::default())
        .virtual_rows_version(version)
        .virtual_rows(
            count,
            52.0,
            |s: &App, i| Cow::Owned(format!("person-{}", s.people[i].key)),
            move |s: &App, i| person_row(s, &crate::ui::look(dark).p, &s.people[i]),
        );
    scroll("people-scroll", page.child(rows))
}

fn person_row(s: &App, p: &Pal, person: &Person) -> El {
    let last = person.meetings.first().map(|e| date(&s.overview.entries[*e].started_at)).unwrap_or_default();
    let open = s.overview.open_items_of(person).len();
    let mut r = row()
        .key(format!("person-{}", person.key))
        .role("button")
        .label(person.name.clone())
        .focusable(true)
        .keyboard_focus_only()
        .w_full()
        .h(52.0)
        .px(8.0)
        .gap(12.0)
        .center_y()
        .radius(8.0)
        .hover(p.hover)
        .press(p.selected)
        .child(voice_disc(p, &initials(&person.name), tint(p, person), 30.0))
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(text(person.name.clone()).font(ui(13.5, MEDIUM)).color(p.text).single_line().truncate())
                .child(
                    text(format!("{} · last {last}", plural(person.meetings.len(), "meeting")))
                        .font(ui(12.0, 400.0))
                        .color(p.secondary)
                        .single_line()
                        .truncate(),
                ),
        );
    if s.experimental.action_items && open > 0 {
        r = r.child(chip(p, None, &format!("{open} open"), p.secondary, None, false));
    }
    let key = person.key.clone();
    r.child(icon(&I::CHEVRON_RIGHT, 11.0).color(p.tertiary)).on_press_tx(move |s: &mut App, tx: &mut Tx| {
        tx.instant();
        s.show_view(View::Person(key.clone()));
    })
}

pub fn page(s: &App, p: &Pal, k: &Kit, key: &str) -> El {
    let back = ChromeButton::new("back-to-people", "People")
        .icon(&I::CHEVRON_LEFT, 12.0)
        .style(Chrome::Text)
        .build(p)
        .help("Everyone in your meetings")
        .on_press_tx(|s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.show_view(View::People);
        });
    let mut page = col()
        .key("person-page")
        .w_full()
        .max_w(READING_WIDTH + 2.0 * PAGE_INSET)
        .px(PAGE_INSET)
        .pt(22.0)
        .pb(48.0)
        .child(el().ml(-10.0).pb(12.0).child(back));
    let Some((index, person)) = s.people.iter().enumerate().find(|(_, p)| p.key == key) else {
        page = page.child(message(p, Some(&I::PEOPLE), &["Nobody goes by that name any more."]));
        return scroll("person-scroll", page);
    };
    page = page.child(heading(s, p, k, person));
    // A merge offered here may rename the other person into this one.
    let renaming = s.person_rename.as_ref().filter(|r| {
        r.confirming && (r.key == person.key || runola_core::action_items::key(&r.edit.text) == person.key)
    });
    if let Some((rename, renamed)) = renaming.and_then(|r| Some((r, s.person(&r.key)?))) {
        page = page.child(confirmation(s, p, renamed, rename).mt(18.0));
    } else {
        let alike = people::alike(&s.people, index);
        if !alike.is_empty() {
            page = page.child(same_as(s, p, person, &alike).pt(14.0));
        }
    }
    if s.experimental.action_items {
        page = page.child(section(p, "Open action items"));
        // Ticked here since the page opened, an item stays until the page changes.
        let items: Vec<_> = s
            .overview
            .items_of(person)
            .into_iter()
            .filter(|at| !s.overview.entries[at.entry].is_done(at.item) || s.lingers(*at))
            .collect();
        if items.is_empty() {
            let first = person.name.split_whitespace().next().unwrap_or(&person.name);
            page =
                page.child(text(format!("Nothing open for {first}.")).font(ui(13.0, 400.0)).color(p.secondary).pt(2.0));
        }
        for at in items {
            page = page.child(item_row(s, p, at, true));
        }
    }
    page = page.child(section(p, "Meetings"));
    for &e in &person.meetings {
        page = page.child(meeting_row(s, p, e));
    }
    scroll("person-scroll", page)
}

fn section(p: &Pal, title: &str) -> El {
    text(title.to_string()).font(serif(19.0, BOLD).lines(1.3)).color(p.text).pt(30.0).pb(8.0)
}

fn heading(s: &App, p: &Pal, k: &Kit, person: &Person) -> El {
    let minutes: u64 = person.meetings.iter().map(|e| s.overview.entries[*e].duration_ms).sum::<u64>() / 60_000;
    let last = person.meetings.first().map(|e| date(&s.overview.entries[*e].started_at)).unwrap_or_default();
    let facts =
        format!("{} · {} together · last on {last}", plural(person.meetings.len(), "meeting"), length(minutes as u32));
    let editing = s.person_rename.as_ref().filter(|r| r.key == person.key && !r.confirming);
    let name = match editing {
        Some(rename) => name_field(k, &rename.edit),
        None => text(person.name.clone()).font(serif(27.0, BOLD).lines(1.3)).color(p.text).wrap().shrink().min_w(0.0),
    };
    let mut top =
        row().w_full().gap(14.0).center_y().child(voice_disc(p, &initials(&person.name), tint(p, person), 44.0)).child(
            col()
                .gap(4.0)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(name)
                .child(text(facts).font(ui(13.0, 400.0)).color(p.secondary).wrap()),
        );
    if editing.is_none() && s.person_rename.as_ref().is_none_or(|r| r.key != person.key) {
        let key = person.key.clone();
        let name = person.name.clone();
        top = top.child(
            ChromeButton::new("rename-person", "Rename")
                .icon(&I::PEN, 12.0)
                .style(Chrome::Text)
                .build(p)
                .help("Rename them in every meeting they were in")
                .on_press_tx(move |s: &mut App, tx: &mut Tx| {
                    tx.instant();
                    let mut edit = TextEdit::new(name.clone());
                    edit.focused = true;
                    s.person_rename = Some(PersonRename { key: key.clone(), edit, confirming: false });
                }),
        );
    }
    top
}

/// The field a person's new name is typed into. Enter asks to confirm, Escape leaves it.
fn name_field(k: &Kit, edit: &TextEdit) -> El {
    TextInput::new(edit)
        .plain()
        .width(Some(320.0))
        .height(34.0)
        .text_style(serif(22.0, BOLD))
        .placeholder("Their name")
        .on_edit(|s: &mut App| &mut s.person_rename.as_mut().expect("someone is being renamed").edit)
        .on_submit(|s: &mut App, tx: &mut Tx| {
            ask_to_rename(s);
            if s.person_rename.as_ref().is_some_and(|r| r.confirming) {
                // The keyboard goes on to the question: Enter renames, Escape doesn't.
                tx.focus("confirm-rename", true);
            }
        })
        .on_key(|s: &mut App, ev: &rune::KeyEvent, _: &mut Tx| {
            let cancel = ev.key == rune::Key::Escape;
            if cancel {
                s.person_rename = None;
            }
            cancel
        })
        .build(k)
        .key("person-name")
}

/// Asks to confirm the name typed, unless it is no change.
fn ask_to_rename(s: &mut App) {
    let Some(rename) = &mut s.person_rename else { return };
    let to = rename.edit.text.trim();
    let same = s.people.iter().find(|p| p.key == rename.key).is_some_and(|p| p.name == to);
    if to.is_empty() || same {
        s.person_rename = None;
    } else {
        rename.confirming = true;
    }
}

/// Others who may be the same person, each a button that puts the two together.
fn same_as(s: &App, p: &Pal, person: &Person, alike: &[usize]) -> El {
    let mut r = row()
        .key("same-as")
        .w_full()
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(text("Same person as").font(ui(12.5, 400.0)).color(p.secondary).single_line());
    for &i in alike {
        let other = &s.people[i];
        // The two become the one with the fuller name.
        let (renamed, into) = match other.name.chars().count() >= person.name.chars().count() {
            true => (person.key.clone(), other.name.clone()),
            false => (other.key.clone(), person.name.clone()),
        };
        r = r.child(
            row()
                .key(format!("same-{}", other.key))
                .role("button")
                .label(format!("{} is {}", person.name, other.name))
                .focusable(true)
                .keyboard_focus_only()
                .h(24.0)
                .px(9.0)
                .center_y()
                .radius(12.0)
                .border(1.0, p.accent.alpha(0.35))
                .hover(p.accent.alpha(0.1))
                .press(p.accent.alpha(0.16))
                .help(format!("Put {} and {} together, as {into}", person.name, other.name))
                .child(text(format!("{}?", other.name)).font(ui(12.0, MEDIUM)).color(p.accent).single_line())
                .on_press_tx(move |s: &mut App, tx: &mut Tx| {
                    tx.instant();
                    s.person_rename = Some(PersonRename {
                        key: renamed.clone(),
                        edit: TextEdit::new(into.clone()),
                        confirming: true,
                    });
                }),
        );
    }
    r
}

/// What renaming someone everywhere will change, to say yes or no to.
fn confirmation(s: &App, p: &Pal, person: &Person, rename: &PersonRename) -> El {
    let to = rename.edit.text.trim().to_string();
    let (ids, busy) = s.rename_reach(person);
    let joins = s.people.iter().find(|other| other.key == key(&to) && other.key != person.key);
    let mut said = col().gap(4.0).grow(1.0).shrink().min_w(0.0).child(
        text(format!("Rename {} to {to} in {}?", person.name, plural(ids.len(), "meeting")))
            .font(ui(13.0, MEDIUM))
            .color(p.text)
            .wrap(),
    );
    let mut lines = Vec::new();
    if let Some(other) = joins {
        lines.push(format!(
            "{to} is already in {}, so the two become one person.",
            plural(other.meetings.len(), "meeting")
        ));
    }
    if busy > 0 {
        lines.push(match busy {
            1 => "1 meeting is being written up and keeps the old name.".to_string(),
            n => format!("{n} meetings are being written up and keep the old name."),
        });
    }
    lines.push("Notes already written keep the old name until they’re written again.".into());
    for line in lines {
        said = said.child(text(line).font(ui(12.0, 400.0)).color(p.secondary).wrap());
    }
    let mut listed = col().gap(2.0).pt(6.0);
    for id in ids.iter().take(4) {
        if let Some(e) = s.overview.entry(id) {
            listed = listed.child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(text(date(&e.started_at)).font(mono(11.0, 400.0)).color(p.secondary).single_line().w(84.0))
                    .child(
                        text(e.title.clone())
                            .font(ui(12.0, 400.0))
                            .color(p.secondary)
                            .single_line()
                            .truncate()
                            .shrink()
                            .min_w(0.0),
                    ),
            );
        }
    }
    if ids.len() > 4 {
        listed =
            listed.child(text(format!("and {} more", ids.len() - 4)).font(ui(12.0, 400.0)).color(p.secondary).pl(92.0));
    }
    let buttons = row()
        .gap(8.0)
        .pt(10.0)
        .center_y()
        .child(
            action_button(
                p,
                "confirm-rename",
                Some(&I::CHECK),
                &match joins {
                    Some(_) => format!("Merge into {to}"),
                    None => format!("Rename in {}", plural(ids.len(), "meeting")),
                },
                true,
                !ids.is_empty(),
            )
            .focusable(true)
            .on_press_tx(|s: &mut App, tx: &mut Tx| {
                tx.instant();
                s.confirm_person_rename();
            }),
        )
        .child(ChromeButton::new("cancel-rename", "Cancel").style(Chrome::Text).build(p).on_press_tx(
            |s: &mut App, tx: &mut Tx| {
                tx.instant();
                s.person_rename = None;
            },
        ));
    col()
        .key("rename-confirm")
        .role("alertdialog")
        .w_full()
        .padding(14.0)
        .radius(10.0)
        .fill(p.well)
        .border(1.0, p.line)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .items_start()
                .child(icon(&I::PEOPLE, 15.0).color(p.secondary).mt(1.0))
                .child(said.child(listed).child(buttons)),
        )
}

fn meeting_row(s: &App, p: &Pal, e: usize) -> El {
    let entry = &s.overview.entries[e];
    let id = entry.id.clone();
    row()
        .key(format!("met-{}", entry.id))
        .role("button")
        .label(format!("Open {}", entry.title))
        .focusable(true)
        .keyboard_focus_only()
        .w_full()
        .h(36.0)
        .px(8.0)
        .ml(-8.0)
        .gap(10.0)
        .center_y()
        .radius(7.0)
        .hover(p.hover)
        .press(p.selected)
        .child(text(date(&entry.started_at)).font(mono(11.5, 400.0)).color(p.secondary).single_line().w(96.0))
        .child(
            text(entry.title.clone())
                .font(ui(13.0, MEDIUM))
                .color(p.text)
                .single_line()
                .truncate()
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
        .child(
            text(length((entry.duration_ms / 60_000) as u32)).font(mono(11.0, 400.0)).color(p.secondary).single_line(),
        )
        .on_press_tx(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            let back = format!("met-{id}");
            s.open_from_page(&id, back);
        })
}
