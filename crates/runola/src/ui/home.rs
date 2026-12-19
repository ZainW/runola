//! The card when no meeting is open: today's date, the button that starts a recording, and
//! what is waiting for you: meetings without their notes, notes you haven't read, and what
//! you said you would do.

use rune::{El, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{Kit, Spinner};
use runola_core::overview::{At, Show};

use crate::app::{App, Meeting, SILENT, Stage, View, WRITTEN_ELSEWHERE};
use crate::ui::components::{action_button, checkbox, keys, length, rule, unread_ring};
use crate::ui::icons as I;
use crate::ui::theme::{LineHeight as _, MEDIUM, Pal, SEMIBOLD, mono, serif, shortcut, ui};

/// How many waiting meetings the card lists; the sidebar has the rest.
const LISTED: usize = 6;
/// How many unread notes, and how many of your action items; the sidebar and the Action items
/// page have the rest.
const NEWEST: usize = 4;

pub fn home(s: &App, p: &Pal, k: &Kit) -> El {
    let mut c = col()
        .key("home-rows")
        .w_full()
        .max_w(520.0)
        .child(text(today(s)).key("home-date").font(serif(30.0, SEMIBOLD)).color(p.text).pb(18.0))
        .child(start(s, p))
        .child(detection(s, p).pt(14.0));
    let recovered = |m: &Meeting| s.unsaved_of(m).filter(|u| u.recovered_on.is_some());
    let waiting: Vec<&Meeting> = s.meetings.iter().filter(|m| waits(m) && recovered(m).is_none()).collect();
    let mut rows: Vec<El> =
        s.meetings.iter().filter(|m| recovered(m).is_some()).map(|m| unsaved_row(p, &m.uid, &m.title)).collect();
    // A draft still needs a row if its meeting is gone.
    let mut orphaned: Vec<_> = s.unsaved.iter().filter(|(uid, _)| !s.meetings.iter().any(|m| &m.uid == *uid)).collect();
    orphaned.sort_unstable_by_key(|(uid, _)| *uid);
    rows.extend(orphaned.into_iter().map(|(uid, u)| unsaved_row(p, uid, &u.title)));
    if s.unreadable_recovery > 0 {
        rows.push(
            // The same shape as the rows beside it: the mark in its column, a line and a reason.
            row()
                .key("unreadable-recovery")
                .w_full()
                .gap(10.0)
                .pl(12.0)
                .pr(8.0)
                .py(9.0)
                .center_y()
                .child(el().w(14.0).center().child(icon(&I::WARNING, 13.0).color(p.amber)))
                .child(
                    col()
                        .gap(3.0)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .child(text("Notes that couldn’t be read back").font(ui(13.0, MEDIUM)).color(p.text).wrap())
                        .child(
                            text("Runola left the recovery files where they were")
                                .font(ui(12.0, 400.0))
                                .color(p.amber)
                                .wrap(),
                        ),
                ),
        );
    }
    rows.extend(waiting.iter().take(LISTED).map(|m| waiting_row(p, k, m)));
    if !rows.is_empty() {
        let mut list = list_card(p, "waiting-list");
        for (i, row) in rows.into_iter().enumerate() {
            if i > 0 {
                list = list.child(rule(p));
            }
            list = list.child(row);
        }
        c = c.child(section_label(p, "Waiting for notes")).child(list);
        if waiting.len() > LISTED {
            c = c.child(more(p, waiting.len() - LISTED));
        }
    }
    if s.meetings.is_empty() {
        return page(c.child(empty_library(p)));
    }
    let unread: Vec<&Meeting> = s.meetings.iter().filter(|m| m.unread && m.stage == Stage::Done).collect();
    if !unread.is_empty() {
        let mut list = list_card(p, "unread-list");
        for (i, m) in unread.iter().take(NEWEST).enumerate() {
            if i > 0 {
                list = list.child(rule(p));
            }
            list = list.child(unread_row(s, p, m));
        }
        c = c.child(section_label(p, "New notes")).child(list);
        if unread.len() > NEWEST {
            c = c.child(more(p, unread.len() - NEWEST));
        }
    }
    let yours = if s.experimental.action_items { s.overview.items(Show::Open, true) } else { Vec::new() };
    if !yours.is_empty() {
        let mut list = list_card(p, "yours-list");
        for (i, at) in yours.iter().take(NEWEST).enumerate() {
            if i > 0 {
                list = list.child(rule(p));
            }
            list = list.child(yours_row(s, p, *at));
        }
        c = c.child(section_label(p, "Yours to do")).child(list).child(all_action_items(p));
    }
    page(c.child(hints(p)))
}

/// The column, centred on the card, which scrolls when the day is long.
fn page(column: El) -> El {
    col()
        .key("home")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(col().w_full().items_center().px(36.0).pt(84.0).pb(48.0).child(column))
        .scroll(ScrollSpec { stick_bottom: false })
}

/// Today in words: "Friday 18 December". The window already says whose it is.
fn today(s: &App) -> String {
    // Made-up meetings have a made-up today, so a scene looks the same whenever it is drawn.
    let date = match (s.day.today, &s.engine) {
        (Some(date), _) => date,
        (None, Some(_)) => jiff::ZonedDateTime::now().date(),
        (None, None) => crate::fixtures::today(),
    };
    date.strftime("%A %-d %B").to_string()
}

/// The date Home shows, and when to look at the calendar again. A window left open overnight
/// would otherwise go on showing yesterday.
#[derive(Default)]
pub struct Day {
    /// `None` until first read, and always with made-up meetings.
    today: Option<jiff::civil::Date>,
    /// On the frame clock: when the date may next be read, and when midnight comes.
    look_at: f64,
    midnight: f64,
}

/// How often, in seconds, the date is read again when the app is awake anyway. The frame
/// clock can stand still while the computer sleeps, so the wake set for midnight isn't enough.
const LOOK_EVERY: f64 = 60.0;

/// Reads today's date at most once a minute, wakes the app just after midnight, and says
/// whether the day turned, which draws Home again.
pub fn poll(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    if s.engine.is_none() {
        return false;
    }
    let day = &mut s.day;
    if day.today.is_some() && clock < day.look_at.min(day.midnight) {
        tx.wake_at(day.midnight);
        return false;
    }
    let now = jiff::ZonedDateTime::now();
    let (changed, until_midnight) = turned(day.today, &now);
    *day = Day { today: Some(now.date()), look_at: clock + LOOK_EVERY, midnight: clock + until_midnight };
    tx.wake_at(day.midnight);
    changed
}

/// Whether the day is no longer the one `shown`, and how many seconds from `now` until just
/// after the next midnight where the user is. A date not shown yet hasn't changed.
fn turned(shown: Option<jiff::civil::Date>, now: &jiff::ZonedDateTime) -> (bool, f64) {
    let changed = shown.is_some_and(|shown| shown != now.date());
    // Measured on the clock, not the calendar: the day the clocks change isn't 24 hours long.
    let midnight = now.tomorrow().and_then(|tomorrow| tomorrow.start_of_day());
    let until = midnight.map_or(3600.0, |midnight| now.duration_until(&midnight).as_secs_f64());
    (changed, until.max(0.0) + 1.0)
}

fn section_label(p: &Pal, title: &str) -> El {
    text(title.to_string()).font(ui(11.5, MEDIUM)).color(p.secondary).single_line().pt(36.0).pb(8.0).px(2.0)
}

fn list_card(p: &Pal, key: &str) -> El {
    col().key(key.to_string()).w_full().radius(10.0).border(1.0, p.line).clip_rounded(10.0)
}

/// What a list left out, and where it is.
fn more(p: &Pal, count: usize) -> El {
    text(format!("And {count} more in the sidebar.")).font(ui(12.0, 400.0)).color(p.secondary).pt(10.0).px(2.0)
}

/// No meetings at all: what will be here, and the other way to get the first one.
fn empty_library(p: &Pal) -> El {
    col()
        .key("home-empty")
        .gap(14.0)
        .pt(36.0)
        .child(
            text("Your meetings will be listed here. Start one now, or bring in a recording you already have.")
                .font(ui(12.5, 400.0).lines(1.5))
                .color(p.secondary)
                .wrap()
                .max_w(460.0),
        )
        .child(
            row()
                .gap(10.0)
                .center_y()
                .child(
                    action_button(p, "home-import", Some(&I::IMPORT), "Import recording…", false, true)
                        .help(format!("Make a meeting from a recording or video file  {}", keys("⌘O")))
                        .on_press(crate::ui::actions::import_recording),
                )
                .child(text(keys("⌘O")).font(shortcut(11.0)).color(p.secondary).single_line()),
        )
}

/// The two keys worth knowing from here. They are text, not buttons.
fn hints(p: &Pal) -> El {
    let hint = |mac: &str, does: &str| {
        text(format!("{}  {does}", keys(mac))).font(shortcut(11.0)).color(p.secondary).single_line()
    };
    row()
        .key("home-hints")
        .w_full()
        .gap(20.0)
        .flex_wrap()
        .pt(40.0)
        .px(2.0)
        .child(hint("⌘K", "Search or ask"))
        .child(hint("⌘O", "Import a recording"))
}

/// Finished notes that haven't been opened: the sidebar's ring, when it was, and a reason to
/// open it. The whole row opens the meeting.
fn unread_row(s: &App, p: &Pal, m: &Meeting) -> El {
    let mut words = col()
        .gap(3.0)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(text(m.title.clone()).font(ui(13.0, MEDIUM)).color(p.text).single_line().truncate())
        .child(
            text(format!("{} · {}", m.date, length(m.minutes)))
                .font(mono(11.0, 400.0))
                .color(p.secondary)
                .single_line(),
        );
    if let Some(reason) = reason(s, m) {
        words = words.child(text(reason).font(ui(12.0, 400.0)).color(p.secondary).single_line().truncate());
    }
    let id = m.id.clone();
    row()
        .key(format!("unread-{}", m.id))
        .role("button")
        .label(format!("Open {}, unread notes", m.title))
        .focusable(true)
        .keyboard_focus_only()
        .w_full()
        .gap(10.0)
        .pl(12.0)
        .pr(12.0)
        .py(9.0)
        .items_start()
        .hover(p.hover)
        .press(p.hover)
        // Beside the title's line, as the sidebar has it.
        .child(row().w(14.0).pt(4.5).justify_center().child(unread_ring(p)))
        .child(words)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.select(&id);
        })
}

/// One line that says why to open a meeting's notes: their first point when they are already
/// in memory, else who was there. Nothing is read from disk for it.
fn reason(s: &App, m: &Meeting) -> Option<String> {
    let point = m.doc.blocks().map(|block| block.runs.iter().map(|run| run.text.as_str()).collect::<String>());
    if let Some(point) = point.map(|point| point.trim().to_string()).find(|point| !point.is_empty()) {
        return Some(point);
    }
    fn named(names: Vec<&str>) -> Vec<&str> {
        names.into_iter().filter(|name| !name.trim().is_empty()).collect()
    }
    let mut names = named(m.others.iter().map(String::as_str).collect());
    let mut unnamed = m.others.len() - names.len();
    if m.others.is_empty() {
        // Not opened since Runola started: the library's index has the names it was given.
        let yours = crate::app::Voice::You.id();
        let speakers = s.overview.entry(&m.id).map(|entry| &entry.speakers);
        names =
            named(speakers.into_iter().flatten().filter(|(id, _)| **id != yours).map(|(_, n)| n.as_str()).collect());
        unnamed = 0;
    }
    with(&names, unnamed)
}

/// "With Dana", "With Priya Raman and Corin", "With Dana K., Marcus Feld and 1 other".
fn with(names: &[&str], unnamed: usize) -> Option<String> {
    let others = match unnamed {
        0 => None,
        1 => Some("1 other".to_string()),
        n => Some(format!("{n} others")),
    };
    let mut parts: Vec<String> = names.iter().map(|name| name.to_string()).collect();
    if parts.is_empty() {
        return None;
    }
    parts.extend(others);
    let last = parts.pop()?;
    Some(if parts.is_empty() { format!("With {last}") } else { format!("With {} and {last}", parts.join(", ")) })
}

/// One of your open action items: its box, what is to be done, and the meeting it came from,
/// which opens that meeting. Ticking is the Action items page's own, with its Undo.
fn yours_row(s: &App, p: &Pal, at: At) -> El {
    let e = &s.overview.entries[at.entry];
    let item = &e.items[at.item];
    let (meeting, owner, words) = (e.id.clone(), item.owner.clone(), item.text.clone());
    let index = at.item;
    let id = e.id.clone();
    let from = row()
        .key(format!("yours-from-{}-{index}", e.id))
        .role("button")
        .label(format!("Open {}", e.title))
        .focusable(true)
        .keyboard_focus_only()
        .h(24.0)
        .max_w(160.0)
        .shrink()
        .min_w(60.0)
        .center_y()
        .justify_end()
        .hover_group()
        .help("Open the meeting")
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
        .on_press(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.select(&id);
        });
    row()
        .key(format!("yours-{}-{index}", e.id))
        .w_full()
        .gap(8.0)
        .pl(7.0)
        .pr(12.0)
        .py(7.0)
        .items_start()
        .child(checkbox(p, format!("yours-tick-{}-{index}", e.id), &item.line(), false).on_press(
            move |s: &mut App, tx: &mut Tx| {
                tx.instant();
                s.mark_item(&meeting, index, owner.as_deref(), &words, true);
            },
        ))
        .child(
            text(item.text.clone())
                .font(ui(13.0, 400.0).lines(1.45))
                .color(p.text)
                .wrap()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .pt(2.5),
        )
        .child(from)
}

/// The way to the rest of them.
fn all_action_items(p: &Pal) -> El {
    row().pt(6.0).child(
        row()
            .key("home-all-items")
            .role("button")
            .label("All action items")
            .focusable(true)
            .keyboard_focus_only()
            .h(24.0)
            .px(2.0)
            .center_y()
            .hover_group()
            .child(text("All action items").font(ui(12.0, 400.0)).color(p.secondary).group_color(p.text).single_line())
            .on_press(|s: &mut App, tx: &mut Tx| {
                tx.instant();
                s.show_view(View::ActionItems);
            }),
    )
}

/// Has audio and no notes: being written up now, or left unfinished.
fn waits(m: &Meeting) -> bool {
    !m.rewriting && matches!(m.stage, Stage::Unfinished | Stage::Transcribing | Stage::Writing)
}

/// The one thing to do from here, or the way back to the recording under way.
fn start(s: &App, p: &Pal) -> El {
    if s.starting.is_some() {
        return row().child(action_button(p, "home-start", None, "Starting recording…", false, false));
    }
    if let Some(id) = s.live.as_ref().map(|l| l.id.clone()) {
        return row().child(
            action_button(p, "home-recording", Some(&I::DISC), "Back to the recording", true, true).on_press(
                move |s: &mut App, tx: &mut Tx| {
                    tx.instant();
                    s.select(&id);
                },
            ),
        );
    }
    let mut r = row().gap(10.0).center_y().child(
        action_button(p, "home-start", Some(&I::DISC), "Start recording", true, s.unavailable.is_none())
            .help(keys("Start recording  ⌘N"))
            .on_press(crate::ui::actions::new_meeting),
    );
    r = r.child(text(keys("⌘N")).font(shortcut(11.0)).color(p.secondary).single_line());
    match &s.unavailable {
        Some(why) => {
            col().gap(10.0).child(r).child(text(why.clone()).font(ui(12.0, 400.0)).color(p.amber).wrap().max_w(460.0))
        }
        None => r,
    }
}

/// Whether a call starting here gets an offer to record it.
fn detection(s: &App, p: &Pal) -> El {
    let on = s.engine.as_ref().is_none_or(|engine| engine.detects_calls());
    let (dot, line) = if on {
        (p.green, "Call detection is on. When a meeting app starts using the microphone, Runola offers to record.")
    } else {
        (p.tertiary, "Call detection isn’t available on this computer, so start recordings yourself.")
    };
    row()
        .key("detection")
        .gap(8.0)
        .items_start()
        .child(el().size(6.0, 6.0).mt(5.5).radius(3.0).fill(dot))
        .child(text(line).font(ui(12.0, 400.0)).color(p.secondary).wrap().max_w(460.0).shrink().min_w(0.0))
}

/// Opens the meeting's recovery banner, or the draft on its own if the meeting is gone.
fn unsaved_row(p: &Pal, uid: &str, title: &str) -> El {
    let title = if title.is_empty() { "a meeting" } else { title };
    let words = col()
        .gap(3.0)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(text(format!("Notes from {title} that couldn’t be saved")).font(ui(13.0, MEDIUM)).color(p.text).wrap())
        .child(text("Kept here until you save, copy or discard them").font(ui(12.0, 400.0)).color(p.amber).wrap());
    let uid = uid.to_string();
    row()
        .key(format!("waiting-unsaved-{uid}"))
        .role("button")
        .label(format!("Open the notes from {title} that couldn’t be saved"))
        .focusable(true)
        .keyboard_focus_only()
        .w_full()
        .gap(10.0)
        .pl(12.0)
        .pr(8.0)
        .py(9.0)
        .center_y()
        .hover(p.hover)
        .child(el().w(14.0).center().child(icon(&I::WARNING, 13.0).color(p.amber)))
        .child(words)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            if let Some(m) = s.meetings.iter().find(|m| m.uid == uid) {
                let id = m.id.clone();
                s.select(&id);
                tx.scroll_into_view_in(format!("page-{id}"), "unsaved-notes");
            } else {
                s.show_view(View::Unsaved(uid.clone()));
            }
        })
}

/// A meeting without notes: what happened, and the button that tries again.
fn waiting_row(p: &Pal, k: &Kit, m: &Meeting) -> El {
    let lead = if m.working() { Spinner::new().size(13.0).build(k) } else { icon(&I::WARNING, 13.0).color(p.amber) };
    let why = match (m.stage, m.problem.as_deref()) {
        (Stage::Transcribing, _) => "Transcribing…".to_string(),
        (Stage::Writing, _) => "Writing notes…".to_string(),
        (_, Some(SILENT)) => "Nothing was recorded".to_string(),
        (_, Some(WRITTEN_ELSEWHERE)) => "Being written up elsewhere".to_string(),
        _ if m.interrupted => "Recording interrupted".to_string(),
        // The first sentence, at its most specific ("…: Soniox rejected the API key"), says
        // enough here; the meeting has the rest.
        (_, Some(problem)) => {
            let first = problem.split(". ").next().unwrap_or(problem);
            first.rsplit(": ").next().unwrap_or(first).trim_end_matches('.').to_string()
        }
        (_, None) => "Not written up".to_string(),
    };
    let tint = if m.working() { p.secondary } else { p.amber };
    let words = col()
        .gap(3.0)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(text(m.title.clone()).font(ui(13.0, MEDIUM)).color(p.text).single_line().truncate())
        .child(text(m.date.clone()).font(mono(11.0, 400.0)).color(p.secondary).single_line())
        .child(text(why).font(ui(12.0, 400.0).lines(1.45)).color(tint).wrap());
    let id = m.id.clone();
    let mut r = row()
        .key(format!("waiting-{}", m.id))
        .role("button")
        .label(format!("Open {}", m.title))
        .focusable(true)
        .keyboard_focus_only()
        .w_full()
        .gap(10.0)
        .pl(12.0)
        .pr(8.0)
        .py(9.0)
        .center_y()
        .hover(p.hover)
        .child(el().w(14.0).center().child(lead))
        .child(words)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.select(&id);
        });
    if m.stage == Stage::Unfinished && m.problem.as_deref() != Some(SILENT) {
        let (glyph, title) = match m.problem.as_deref() {
            Some(WRITTEN_ELSEWHERE) => (&I::RETRY, "Check again"),
            Some(_) => (&I::RETRY, "Try again"),
            None => (&I::PEN, "Write up"),
        };
        let id = m.id.clone();
        r = r.child(action_button(p, format!("retry-{}", m.id), Some(glyph), title, false, true).on_press(
            move |s: &mut App, tx: &mut Tx| {
                tx.instant();
                s.write_up(&id);
            },
        ));
    }
    r
}

#[cfg(test)]
mod tests {
    use super::{turned, with};
    use jiff::civil::date;
    use jiff::tz::TimeZone;

    #[test]
    fn the_day_has_turned_once_the_date_is_not_the_one_shown() {
        let friday = date(2026, 12, 18);
        let late = friday.at(23, 59, 30, 0).to_zoned_datetime(TimeZone::UTC).unwrap();
        let after = date(2026, 12, 19).at(0, 0, 1, 0).to_zoned_datetime(TimeZone::UTC).unwrap();
        assert!(!turned(Some(friday), &late).0);
        assert!(turned(Some(friday), &after).0);
        assert!(!turned(None, &after).0, "a date not shown yet hasn't changed");
    }

    #[test]
    fn the_next_look_is_just_after_midnight() {
        let late = date(2026, 12, 18).at(23, 59, 30, 0).to_zoned_datetime(TimeZone::UTC).unwrap();
        assert_eq!(turned(None, &late).1, 31.0);
        let noon = date(2026, 12, 18).at(12, 0, 0, 0).to_zoned_datetime(TimeZone::UTC).unwrap();
        assert_eq!(turned(None, &noon).1, 12.0 * 3600.0 + 1.0);
    }

    #[test]
    fn midnight_is_an_hour_nearer_on_the_day_the_clocks_go_forward() {
        // Skipped where the system has no time zone database.
        let Ok(new_york) = TimeZone::get("America/New_York") else { return };
        let early = date(2026, 3, 8).at(0, 30, 0, 0).to_zoned_datetime(new_york).unwrap();
        assert_eq!(turned(None, &early).1, 22.5 * 3600.0 + 1.0);
    }

    #[test]
    fn who_was_there_reads_as_a_sentence() {
        assert_eq!(with(&["Dana"], 0).as_deref(), Some("With Dana"));
        assert_eq!(with(&["Priya Raman", "Corin"], 0).as_deref(), Some("With Priya Raman and Corin"));
        assert_eq!(with(&["Dana K.", "Marcus Feld"], 1).as_deref(), Some("With Dana K., Marcus Feld and 1 other"));
        assert_eq!(with(&["Dana"], 2).as_deref(), Some("With Dana and 2 others"));
    }

    #[test]
    fn nobody_named_gives_no_line() {
        assert_eq!(with(&[], 0), None);
        assert_eq!(with(&[], 3), None);
    }
}
