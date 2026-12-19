//! The library: start a meeting, filter, and the meetings grouped by day.

use rune::text::Span;
use std::borrow::Cow;
use std::rc::Rc;

use rune::{El, GrowthSpec, ScrollSpec, Tx, col, el, icon, memo, rich, row, text};
use rune_kit::{Kit, Spinner, TextInput};

use crate::app::{App, Meeting, Panel, Stage, View};
use crate::ui::actions;
use crate::ui::components::{Chrome, ChromeButton, clock, keys, length, level_bar, message, unread_ring};
use crate::ui::icons as I;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{MEDIUM, Pal, SEMIBOLD, mono, shortcut, ui};

pub fn sidebar(s: &App, p: &Pal, k: &Kit, dark: bool) -> El {
    let mut c = col().key("sidebar").w(s.sidebar_width).h_full().min_h(0.0).fill(p.chrome);
    let mut start = col().px(8.0).pt(2.0).pb(6.0).gap(1.0);
    start = match s.recording_or_starting() {
        true => start.child(recording(s, p)),
        false => start.child(new_meeting(p)).child(import_recording(p)),
    };
    if let Some(import) = &s.import {
        start = start.child(crate::ui::import::sidebar_row(s, p, import));
    }
    c = c.child(start);
    if s.experimental.action_items || s.experimental.people {
        c = c.child(pages(s, p));
    }
    c = c.child(row().key("filter-row").pl(10.0).pr(10.0).pt(4.0).center_y().child(filter_box(s, p, k)));
    if s.filter_failed() {
        c = c.child(
            text(crate::search::STOPPED).font(ui(11.5, MEDIUM)).color(p.secondary).px(12.0).py(6.0).role("status"),
        );
    }
    c = c.child(list(s, p));
    c.child(footer(s, p, dark))
}

/// The one thing to do from here: start recording.
fn new_meeting(p: &Pal) -> El {
    row()
        .key("new-meeting")
        .w_full()
        .role("button")
        .label("New meeting")
        .focusable(true)
        .keyboard_focus_only()
        .h(38.0)
        .px(10.0)
        .gap(9.0)
        .center_y()
        .radius(8.0)
        .hover(p.hover)
        .press(p.hover)
        .help(format!("Start recording  {}", keys("⌘N")))
        .child(el().size(20.0, 20.0).radius(10.0).fill(p.accent).center().child(icon(&I::PLUS, 11.0).color(p.paper)))
        .child(text("New meeting").font(ui(13.0, SEMIBOLD)).color(p.text).single_line())
        .child(el().grow(1.0))
        .child(text(keys("⌘N")).font(shortcut(11.0)).color(p.secondary).single_line())
        .on_press(actions::new_meeting)
}

/// The other way in: a recording made elsewhere, made into a meeting.
fn import_recording(p: &Pal) -> El {
    row()
        .key("import-recording")
        .w_full()
        .role("button")
        .label("Import recording…")
        .focusable(true)
        .keyboard_focus_only()
        .h(30.0)
        .px(10.0)
        .gap(9.0)
        .center_y()
        .radius(8.0)
        .hover(p.hover)
        .press(p.hover)
        .hover_group()
        .help(format!("Make a meeting from a recording or video file  {}", keys("⌘O")))
        .child(el().size(20.0, 20.0).center().child(icon(&I::IMPORT, 13.0).color(p.secondary).group_color(p.text)))
        .child(text("Import recording…").font(ui(12.5, MEDIUM)).color(p.secondary).group_color(p.text).single_line())
        .child(el().grow(1.0))
        .child(text(keys("⌘O")).font(shortcut(11.0)).color(p.secondary).single_line())
        .on_press(actions::import_recording)
}

/// The pages across the whole library: what is to be done, and who you meet.
fn pages(s: &App, p: &Pal) -> El {
    let on_people = matches!(s.view, View::People | View::Person(_)) && s.selected.is_none();
    let mut pages = col().key("pages").w_full().px(8.0).pb(4.0).gap(1.0);
    if s.experimental.action_items {
        let open = s.overview.entries.iter().flat_map(|e| &e.done).filter(|done| !**done).count();
        pages = pages.child(
            page_row(
                p,
                "nav-items",
                &I::CHECKLIST,
                "Action items",
                open,
                s.view == View::ActionItems && s.selected.is_none(),
            )
            .on_press(|s: &mut App, tx: &mut Tx| {
                tx.instant();
                s.show_view(View::ActionItems);
            }),
        );
    }
    if s.experimental.people {
        pages = pages.child(page_row(p, "nav-people", &I::PEOPLE, "People", s.people.len(), on_people).on_press(
            |s: &mut App, tx: &mut Tx| {
                tx.instant();
                s.show_view(View::People);
            },
        ));
    }
    pages
}

fn page_row(p: &Pal, key: &str, glyph: &'static rune::Icon, title: &str, count: usize, on: bool) -> El {
    let mut r = row()
        .key(key.to_string())
        .role("button")
        .label(title.to_string())
        .focusable(true)
        .keyboard_focus_only()
        .w_full()
        .h(30.0)
        .px(10.0)
        .gap(9.0)
        .center_y()
        .radius(7.0)
        .child(el().size(20.0, 20.0).center().child(icon(glyph, 14.0).color(if on { p.text } else { p.secondary })))
        .child(text(title.to_string()).font(ui(13.0, MEDIUM)).color(p.text).single_line())
        .child(el().grow(1.0));
    if count > 0 {
        r = r.child(text(count.to_string()).font(mono(11.0, 400.0)).color(p.secondary).single_line());
    }
    if on { r.fill(p.selected) } else { r.hover(p.hover).press(p.hover) }
}

/// What is being recorded, wherever you are in the library.
fn recording(s: &App, p: &Pal) -> El {
    let live = s.live.as_ref();
    let (mic, system) = live.map_or((0.0, 0.0), |l| (l.mic, l.system));
    let id = live.map(|l| l.id.clone()).unwrap_or_default();
    let stop = el()
        .key("stop-small")
        .role("button")
        .label("Stop recording")
        .focusable(true)
        .keyboard_focus_only()
        .size(24.0, 24.0)
        .radius(6.0)
        .center()
        .hover(p.hover)
        .press(p.hover)
        .help("Stop recording")
        .child(icon(&I::STOP, 12.0).color(p.red))
        .on_press(actions::stop);
    if s.starting.is_some() {
        return row()
            .w_full()
            .h(38.0)
            .px(8.0)
            .center_y()
            .child(text("Starting recording…").font(ui(12.0, MEDIUM)).color(p.secondary).single_line())
            .child(el().grow(1.0))
            .child(stop);
    }
    row()
        .key("recording")
        .w_full()
        .role("button")
        .label("Recording")
        .focusable(true)
        .keyboard_focus_only()
        .h(38.0)
        .pl(10.0)
        .pr(7.0)
        .gap(9.0)
        .center_y()
        .radius(8.0)
        .fill(p.hover)
        .help("Show the meeting being recorded")
        .child(el().size(20.0, 20.0).center().child(el().key("pulse").size(8.0, 8.0).radius(4.0).fill(p.red).looping(
            // A slow breath says the recording is live. Under Reduce Motion it holds full red.
            rune::LoopSpec::cycle(rune::Cycle {
                period: 2.0,
                phase: 0.0,
                stops: &[(0.0, 1.0), (0.5, 0.4), (1.0, 1.0)],
                still: 1.0,
                fps: 24.0,
            }),
        )))
        .child(
            col()
                .gap(3.0)
                .child(
                    text(clock(s.elapsed())).font(ui(13.0, SEMIBOLD).features("'tnum' 1")).color(p.text).single_line(),
                )
                .child(
                    row().gap(4.0).child(level_bar(p, "mic", mic, 34.0)).child(level_bar(p, "system", system, 34.0)),
                ),
        )
        .child(el().grow(1.0))
        .child(stop)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.select(&id);
        })
}

fn filter_box(s: &App, p: &Pal, k: &Kit) -> El {
    let input = TextInput::new(&s.filter)
        .plain()
        .width(None)
        .height(28.0)
        .text_style(ui(12.5, 400.0))
        .placeholder("Search meetings")
        .on_edit(|s: &mut App| &mut s.filter)
        .on_key(|s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx| match ev.key {
            // Empty, Escape goes on to put away a sidebar floating over the card.
            rune::Key::Escape if !s.filter.text.is_empty() || s.floating() != Some(Panel::Sidebar) => {
                tx.instant();
                s.filter.clear();
                tx.focus("library", false);
                true
            }
            rune::Key::Down => {
                tx.instant();
                actions::select_offset(s, 1);
                tx.focus("library", false);
                true
            }
            _ => false,
        })
        .on_submit(|_: &mut App, tx: &mut Tx| tx.focus("library", false));
    // Floating over the card, the field takes the focus: otherwise it lands on New meeting, and
    // Space or Return would start recording.
    let input = if s.floating() == Some(Panel::Sidebar) { input.autofocus() } else { input }.build(k);
    let mut b = row()
        .key("filter")
        .h(28.0)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .pl(9.0)
        .pr(4.0)
        .gap(3.0)
        .center_y()
        .radius(7.0)
        .fill(p.hover)
        .child(el().size(12.0, 12.0).center().child(if s.filter_searching() {
            Spinner::new().size(11.0).build(k).role("status").label("Searching")
        } else {
            icon(&I::FILTER, 12.0).color(p.tertiary)
        }))
        .child(input.grow(1.0).shrink().min_w(0.0));
    if !s.filter.text.is_empty() {
        b = b.child(
            el().key("clear")
                .role("button")
                .label("Clear the filter")
                .focusable(true)
                .keyboard_focus_only()
                .size(20.0, 28.0)
                .center()
                .help("Clear the filter")
                .child(icon(&I::SMALL_X, 12.0).color(p.tertiary))
                .on_press(|s: &mut App| s.filter.clear()),
        );
    }
    b
}

fn list(s: &App, p: &Pal) -> El {
    let meetings = s.visible();
    if meetings.is_empty() {
        if s.filter_failed() {
            return el().key("library").grow(1.0);
        }
        let line = if s.meetings.is_empty() || s.filter.text.trim().is_empty() {
            "No meetings yet. Start one, or join a call and Runola will offer to record it.".to_string()
        } else if !s.filter_current() {
            "Searching…".to_string()
        } else {
            format!("Nothing matches “{}”", s.filter.text.trim())
        };
        return el().key("library").grow(1.0).min_h(0.0).w_full().center().focusable(true).child(message(
            p,
            None,
            &[&line],
        ));
    }
    // A day's heading, or a meeting by id. Only the lines near the screen are built.
    let mut lines: Vec<Line> = Vec::new();
    let mut day = "";
    for m in meetings {
        if m.day != day {
            day = m.day;
            lines.push(Line::Day(day));
        }
        lines.push(Line::Meeting(m.id.clone()));
    }
    let lines = Rc::new(lines);
    let (keys, dark) = (lines.clone(), p.dark);
    let rows =
        col().key("rows").w_full().pb(8.0).growth(GrowthSpec::default()).virtual_rows_version(&*lines).virtual_rows(
            lines.len(),
            62.0,
            move |_: &App, i| match &keys[i] {
                Line::Day(day) => Cow::Owned(format!("h-{day}")),
                Line::Meeting(id) => Cow::Owned(id.clone()),
            },
            move |s: &App, i| {
                let p = &crate::ui::look(dark).p;
                match &lines[i] {
                    Line::Day(day) => section_header(p, day),
                    Line::Meeting(id) => s.meeting(id).map_or_else(el, |m| library_row(s, p, m)),
                }
            },
        );
    col()
        .key("library")
        // Filtering and new meetings change the list in place, without rows growing or fading.
        .instant_changes()
        .role("list")
        .label("Meetings")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .focusable(true)
        .no_focus_ring()
        .on_key(|s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx| {
            if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
                return false;
            }
            // Moving through the list by key is fast and constant: the selection jumps.
            tx.instant();
            match &ev.key {
                rune::Key::Up => actions::select_offset(s, -1),
                rune::Key::Down => actions::select_offset(s, 1),
                rune::Key::Text(t) if t == "k" => actions::select_offset(s, -1),
                rune::Key::Text(t) if t == "j" => actions::select_offset(s, 1),
                _ => return false,
            }
            if let Some(id) = &s.selected {
                tx.scroll_into_view(format!("rows/{id}"));
            }
            true
        })
        .child(rows)
        .scroll(ScrollSpec { stick_bottom: false })
}

fn section_header(p: &Pal, title: &str) -> El {
    el().key(format!("h-{title}"))
        .w_full()
        .px(18.0)
        .pt(14.0)
        .pb(4.0)
        .child(text(title.to_string()).font(ui(11.5, MEDIUM)).color(p.secondary).single_line())
}

#[derive(Hash)]
enum Line {
    Day(&'static str),
    Meeting(String),
}

/// A meeting in the list, built again only when something it shows changes.
fn library_row(s: &App, p: &Pal, m: &Meeting) -> El {
    let live = s.is_recording(&m.id);
    let unsaved = s.unsaved_of(m).is_some();
    let version = (
        (&m.title, &m.when, m.minutes, m.stage as u8, m.interrupted, m.unread, m.has_you),
        (s.sidebar_people(m), s.selected.as_deref() == Some(m.id.as_str())),
        (live, live.then(|| s.elapsed()), s.hits.get(&m.id).and_then(Option::as_ref).map(|f| (&f.text, f.hit))),
        (p.dark, unsaved),
    );
    memo(m.id.clone(), version, || meeting_row(s, p, m, unsaved))
}

fn meeting_row(s: &App, p: &Pal, m: &Meeting, unsaved: bool) -> El {
    let selected = s.selected.as_deref() == Some(m.id.as_str());
    let live = s.is_recording(&m.id);
    let title_row = row()
        .gap(6.0)
        .items_start()
        .child(
            text(m.title.clone())
                .font(ui(13.0, MEDIUM).lines(1.3))
                .color(p.text)
                .wrap()
                .max_lines(2)
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
        .child(
            text(m.when.clone()).font(ui(11.0, MEDIUM).features("'tnum' 1")).color(p.secondary).single_line().pt(1.5),
        );
    let length_text = if live { clock(s.elapsed()) } else { length(m.minutes) };
    let mut meta =
        row().gap(6.0).center_y().child(text(length_text).font(mono(11.0, 400.0)).color(p.secondary).single_line());
    let (note, tint) = if unsaved {
        ("Notes not saved", p.amber)
    } else {
        match m.stage {
            Stage::Recording => ("Recording", p.red),
            Stage::Transcribing => ("Transcribing…", p.secondary),
            Stage::Writing => ("Writing notes…", p.secondary),
            Stage::Unfinished if m.write_up_stopped => ("Write-up stopped", p.secondary),
            Stage::Unfinished if m.interrupted => ("Recording interrupted", p.amber),
            Stage::Unfinished => ("Not written up", p.amber),
            Stage::Done => ("", p.secondary),
        }
    };
    let people = s.sidebar_people(m);
    let detail = if note.is_empty() { people } else { note.to_string() };
    if !detail.is_empty() {
        meta = meta
            .child(text("·").font(ui(11.5, 400.0)).color(p.tertiary))
            .child(text(detail).font(ui(11.5, 400.0)).color(tint).single_line().truncate().shrink().min_w(0.0));
    }
    meta = meta.child(el().grow(1.0).min_w(4.0));
    if unsaved || (m.stage == Stage::Unfinished && !m.write_up_stopped) {
        let why = if unsaved {
            "Open the meeting to see the notes that couldn’t be saved."
        } else if m.interrupted {
            "The recording stopped early. What was captured is kept."
        } else {
            "The recording is safe, but it has no notes yet."
        };
        meta = meta.child(icon(&I::WARNING, 11.0).color(p.amber).help(why));
    }
    let mut body = col().gap(4.0).grow(1.0).shrink().min_w(0.0).child(title_row).child(meta);
    if let Some(Some(found)) = s.hits.get(&m.id) {
        // Why this meeting matched, with the match itself in full ink.
        let spans = vec![Span::new(found.hit.0, found.hit.1).color(p.text).weight(MEDIUM)];
        body = body
            .child(rich(found.text.clone(), spans).font(ui(11.5, 400.0)).color(p.secondary).single_line().truncate());
    }
    // Shape tells the two marks apart, since the reds sit close in the dark: a ring for notes you
    // haven't read, a solid dot for the meeting on air. A point wider than the old dot, so the gap
    // after it is a point less and the titles stay where they were.
    let dot = el().size(7.0, 7.0).mt(5.5).radius(3.5);
    let dot = if live {
        // The dot holds full red and a halo breathes around it, in time with the recording
        // control above. Under Reduce Motion the halo stays away.
        dot.fill(p.red).child(
            el().absolute(-3.5, -3.5).size(14.0, 14.0).radius(7.0).border(1.5, p.red).inert().looping(
                rune::LoopSpec::cycle(rune::Cycle {
                    period: 2.0,
                    phase: 0.0,
                    stops: &[(0.0, 0.0), (0.5, 0.7), (1.0, 0.0)],
                    still: 0.0,
                    fps: 24.0,
                }),
            ),
        )
    } else if m.unread {
        unread_ring(p).mt(5.5)
    } else {
        dot
    };
    let card =
        row().key("card").w_full().items_start().gap(7.0).pl(10.0).pr(12.0).py(8.0).radius(7.0).child(dot).child(body);
    let card = if selected {
        card.fill(p.selected).focus_ring_for("library", 2.0, -2.0, p.focus_ring)
    } else {
        card.hover(p.hover)
    };
    let (id, menu_id) = (m.id.clone(), m.id.clone());
    let mut label = m.title.clone();
    if m.unread && !live {
        label.push_str(", unread notes");
    }
    if unsaved {
        label.push_str(", notes not saved");
    }
    el().key(m.id.clone())
        .role("listitem")
        .label(label)
        .w_full()
        .px(8.0)
        .pb(1.0)
        .child(card)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            if actions::pick_from_list(s, &id) {
                tx.focus("library", false);
            }
        })
        .on_secondary_press(move |s: &mut App, at, tx: &mut Tx| {
            tx.instant();
            actions::sidebar_menu(s, tx, &menu_id, at);
        })
}

fn footer(s: &App, p: &Pal, dark: bool) -> El {
    let r = row()
        .key("footer")
        .padding(8.0)
        .gap(4.0)
        .center_y()
        .child(
            ChromeButton::new("settings", "Settings")
                .icon(&I::GEAR, 13.0)
                .style(Chrome::Text)
                .hint(keys("⌘,"))
                .build(p)
                .on_press(actions::open_settings),
        )
        .child(el().grow(1.0))
        .child(ChromeButton::new("appearance", "Switch Appearance").icon(&I::APPEARANCE, 14.0).build(p).on_press(
            move |s: &mut App, tx: &mut Tx| {
                // Every colour in the window changes at once; springing them all is noise.
                tx.instant();
                s.dark = Some(!dark);
            },
        ));
    // A downloaded version gets a line of its own: beside Settings it would crowd the footer.
    match s.updater.ready() {
        Some(staged) => col().w_full().child(row().px(8.0).pt(4.0).child(update_button(p, &staged.version))).child(r),
        None => r,
    }
}

/// A new version, downloaded and waiting on a restart.
fn update_button(p: &Pal, version: &str) -> El {
    row()
        .key("restart-update")
        .role("button")
        .label("Restart to update")
        .focusable(true)
        .keyboard_focus_only()
        .h(24.0)
        .px(10.0)
        .center_y()
        .radius(12.0)
        .fill(p.accent.alpha(0.12))
        .hover_fill(p.accent.alpha(0.18))
        .press_fill(p.accent.alpha(0.22))
        .child(text("Restart to update").font(ui(12.0, SEMIBOLD)).color(p.accent_ink).single_line())
        .help(format!("Runola {version} is downloaded. Restarting puts it in place."))
        .on_press(actions::restart_to_update)
}
