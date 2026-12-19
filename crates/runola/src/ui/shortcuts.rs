//! The keyboard shortcuts: one table that the window's keys are read from, and the sheet that
//! shows it. A key that isn't in [`TABLE`] can't be a shortcut, so the sheet can't fall behind.

use rune::{El, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{Kit, ScrollBar as _};

use crate::app::App;
use crate::ui::components::{action_button, keys, rule};
use crate::ui::theme::{MEDIUM, Pal, SEMIBOLD, serif, shade, shortcut, ui};

/// The sheet's widest width, in points.
const WIDTH: f32 = 560.0;
/// A sheet this wide or wider sets its groups in two columns.
const TWO_COLUMNS: f32 = 520.0;
/// The room kept between the sheet and the window's edge.
const MARGIN: f32 = 16.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Recording,
    Meeting,
    Playback,
    Finding,
    Window,
}

impl Group {
    /// In the order the sheet shows them.
    pub const ALL: [Group; 5] = [Group::Recording, Group::Meeting, Group::Playback, Group::Finding, Group::Window];

    pub fn name(self) -> &'static str {
        match self {
            Group::Recording => "Recording",
            Group::Meeting => "Meeting",
            Group::Playback => "Playback",
            Group::Finding => "Finding",
            Group::Window => "Window",
        }
    }
}

/// Whether a chord needs Shift, ignores it, or must not have it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shift {
    Any,
    Held,
    Off,
}

/// What has to be true for a chord to be the window's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    Always,
    /// Not while the notes are being edited, where ⌘E belongs to the editor.
    NotEditing,
    /// Only while the toast offers to undo; otherwise ⌘Z is the field's.
    Undoable,
    /// Only while a meeting is being recorded.
    Recording,
}

/// What the window is doing, which decides whether a [`When`] holds.
#[derive(Clone, Copy, Debug, Default)]
pub struct Now {
    pub editing: bool,
    pub undo: bool,
    pub recording: bool,
}

/// The ⌘ (Ctrl off the Mac) chord that does it, as `on_key` reads one.
#[derive(Clone, Copy, Debug)]
pub struct Chord {
    /// Lowercase.
    pub key: &'static str,
    pub shift: Shift,
    pub when: When,
}

const fn chord(key: &'static str, shift: Shift, when: When) -> Option<Chord> {
    Some(Chord { key, shift, when })
}

/// One thing a key does.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub group: Group,
    pub label: &'static str,
    /// In the Mac's notation; [`keys`] turns it into Ctrl+… elsewhere.
    pub keys: &'static str,
    /// When it applies, if not always.
    pub when: Option<&'static str>,
    /// Set for a ⌘ chord, which [`is_chord`] reads. Keys without one (Space, the arrows, `?`)
    /// are handled where the thing they act on is, and listed here for the sheet.
    pub chord: Option<Chord>,
}

const fn entry(
    group: Group,
    label: &'static str,
    keys: &'static str,
    when: Option<&'static str>,
    chord: Option<Chord>,
) -> Entry {
    Entry { group, label, keys, when, chord }
}

use Group::{Finding, Meeting, Playback, Recording, Window};
use Shift::{Any, Held, Off};
use When::{Always, NotEditing, Recording as WhileRecording, Undoable};

pub const TABLE: &[Entry] = &[
    entry(Recording, "Start recording", "⌘N", Some("When nothing is being recorded"), chord("n", Any, Always)),
    entry(Recording, "Stop and write notes", "⇧⌘R", Some("While recording"), chord("r", Held, Always)),
    entry(Recording, "Mark this moment", "⇧⌘M", Some("While recording"), chord("m", Held, WhileRecording)),
    entry(Recording, "Import a recording", "⌘O", None, chord("o", Any, Always)),
    entry(Meeting, "Notes", "⌘1", Some("In a meeting"), chord("1", Any, Always)),
    entry(Meeting, "My notes", "⌘2", Some("In a meeting"), chord("2", Any, Always)),
    entry(Meeting, "Edit notes", "⌘E", Some("When the notes are written"), chord("e", Any, NotEditing)),
    entry(Meeting, "Copy notes", "⇧⌘C", Some("When the notes are written"), chord("c", Held, Always)),
    entry(Meeting, "Undo", "⌘Z", Some("While the message offers Undo"), chord("z", Off, Undoable)),
    entry(Meeting, "Show or hide transcript", "⌘L", Some("In a meeting"), chord("l", Any, Always)),
    entry(Playback, "Play or pause", "Space", Some("When a recording can be played"), None),
    entry(Playback, "Back 15 seconds", "←", Some("When a recording can be played"), None),
    entry(Playback, "Forward 15 seconds", "→", Some("When a recording can be played"), None),
    entry(Playback, "Previous turn", "⇧←", Some("When a recording can be played"), None),
    entry(Playback, "Next turn", "⇧→", Some("When a recording can be played"), None),
    entry(Finding, "Search everything", "⌘K", None, chord("k", Any, Always)),
    entry(Finding, "Find in the transcript", "⌘F", Some("In a meeting with a transcript"), chord("f", Any, Always)),
    entry(Finding, "Filter meetings", "⇧⌘F", Some("Also ⌘F, with no transcript to find in"), chord("f", Held, Always)),
    entry(Finding, "Next meeting", "J", Some("When the list has the keyboard"), None),
    entry(Finding, "Previous meeting", "K", Some("When the list has the keyboard"), None),
    entry(Window, "Show or hide sidebar", "⌘\\", None, chord("\\", Any, Always)),
    entry(Window, "Settings", "⌘,", None, chord(",", Any, Always)),
    entry(Window, "Keyboard shortcuts", "?", Some("When no field has the keyboard"), None),
    entry(Window, "Close a sheet, menu or message", "Esc", None, None),
];

/// The table's entries for `group`, in order.
pub fn of(group: Group) -> impl Iterator<Item = &'static Entry> {
    TABLE.iter().filter(move |e| e.group == group)
}

/// Whether `key` (lowercase, with ⌘ or Ctrl held) is one of the window's chords right now.
pub fn is_chord(key: &str, shift: bool, now: Now) -> bool {
    TABLE.iter().filter_map(|e| e.chord).any(|c| {
        c.key == key
            && match c.shift {
                Shift::Any => true,
                Shift::Held => shift,
                Shift::Off => !shift,
            }
            && match c.when {
                When::Always => true,
                When::NotEditing => !now.editing,
                When::Undoable => now.undo,
                When::Recording => now.recording,
            }
    })
}

/// Opens the sheet.
pub fn open(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.shortcuts = true;
}

/// Puts the sheet away.
pub fn close(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.shortcuts = false;
}

/// How the keys read to a screen reader: "Stop and write notes, Ctrl+Shift+R, while recording".
fn spoken(e: &Entry) -> String {
    match e.when {
        Some(when) => format!("{}, {}, {}", e.label, keys(e.keys), when.to_lowercase()),
        None => format!("{}, {}", e.label, keys(e.keys)),
    }
}

fn line(p: &Pal, e: &Entry) -> El {
    let mut r = row()
        .key(format!("shortcut-{}", e.label))
        .role("listitem")
        .label(spoken(e))
        .w_full()
        .h(26.0)
        .gap(12.0)
        .center_y()
        .child(
            text(e.label.to_string())
                .font(ui(12.5, 400.0))
                .color(p.text)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .single_line()
                .a11y_hidden(),
        )
        .child(text(keys(e.keys)).font(shortcut(11.0)).color(p.secondary).single_line().a11y_hidden());
    if let Some(when) = e.when {
        r = r.help(when.to_string());
    }
    r
}

fn group(p: &Pal, g: Group) -> El {
    let mut c = col()
        .key(format!("shortcut-group-{}", g.name()))
        .role("list")
        .label(g.name().to_string())
        .w_full()
        .child(text(g.name().to_string()).font(ui(11.5, MEDIUM)).color(p.secondary).single_line().pb(4.0));
    for e in of(g) {
        c = c.child(line(p, e));
    }
    c
}

/// Groups with a hairline between them, not between their rows.
fn column(p: &Pal, groups: &[Group]) -> El {
    let mut c = col().grow(1.0).shrink().min_w(0.0).gap(14.0);
    for (i, g) in groups.iter().enumerate() {
        if i > 0 {
            c = c.child(rule(p));
        }
        c = c.child(group(p, *g));
    }
    c
}

/// Where two columns of groups break, so they come out about as long as each other.
fn split() -> usize {
    let rows = |groups: &[Group]| groups.iter().map(|g| of(*g).count() + 1).sum::<usize>();
    (1..Group::ALL.len())
        .min_by_key(|at| {
            let (left, right) = Group::ALL.split_at(*at);
            rows(left).abs_diff(rows(right))
        })
        .unwrap_or(1)
}

/// The scrim and the sheet, as layers over the window.
pub fn sheet(s: &App, p: &Pal, k: &Kit) -> Vec<El> {
    let width = s.window_width.get();
    let wide = width <= 0.0 || (width - 2.0 * MARGIN).min(WIDTH) >= TWO_COLUMNS;
    let groups = if wide {
        let (left, right) = Group::ALL.split_at(split());
        row().w_full().gap(28.0).child(column(p, left)).child(column(p, right))
    } else {
        row().w_full().child(column(p, &Group::ALL))
    };

    let content = col()
        .key("shortcuts-content")
        .w_full()
        .gap(18.0)
        .child(text("Keyboard shortcuts").font(serif(26.0, SEMIBOLD)).color(p.text).wrap().role("heading"))
        .child(groups)
        // In a short window the sheet scrolls and the button stays put.
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .scroll_bar(k);

    let footer = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(el().grow(1.0))
        .child(action_button(p, "shortcuts-done", None, "Done", true, true).autofocus().on_press_tx(close));

    let body = col()
        .key("shortcuts")
        .role("dialog")
        .label("Keyboard shortcuts")
        .w_full()
        .max_w(WIDTH)
        .shrink()
        .min_h(0.0)
        .padding(28.0)
        .gap(18.0)
        .radius(12.0)
        .fill(p.elevated)
        .border(1.0, p.line)
        .shadow(12.0, 40.0, shade(if p.dark { 0.5 } else { 0.18 }))
        .child(content)
        .child(footer)
        .modal_tx(false, close);
    vec![
        el().key("shortcuts-scrim")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .fill(shade(0.25))
            .a11y_hidden()
            .transition(rune::Transition::opacity().springs(rune::tok::motion::pair::SNAP)),
        col()
            .key("shortcuts-layer")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .padding(MARGIN)
            .center()
            .child(body)
            .transition(rune::Transition::scale(0.97).springs(rune::tok::motion::pair::SNAP)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_group_has_rows_and_none_is_listed_twice() {
        for g in Group::ALL {
            assert!(of(g).count() > 0, "{}", g.name());
        }
        for (i, a) in TABLE.iter().enumerate() {
            for b in &TABLE[i + 1..] {
                assert!(!(a.label == b.label && a.keys == b.keys), "{} is listed twice", a.label);
            }
        }
    }

    #[test]
    fn a_chords_keys_say_the_same_as_the_chord() {
        for e in TABLE {
            let Some(c) = e.chord else { continue };
            assert!(e.keys.contains('⌘'), "{}: a chord is ⌘ and a key", e.label);
            assert!(e.keys.to_lowercase().ends_with(c.key), "{}: {} is not {}", e.label, e.keys, c.key);
            assert_eq!(e.keys.contains('⇧'), c.shift == Shift::Held, "{}", e.label);
        }
    }

    #[test]
    fn the_two_columns_come_out_about_as_long() {
        let (left, right) = Group::ALL.split_at(split());
        let rows = |gs: &[Group]| gs.iter().map(|g| of(*g).count() + 1).sum::<usize>();
        assert!(rows(left).abs_diff(rows(right)) <= 6, "{} against {}", rows(left), rows(right));
    }
}
