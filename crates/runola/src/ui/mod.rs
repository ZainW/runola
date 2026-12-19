//! The window: a header across the top, the sidebar, the meeting on a card of paper, and its
//! transcript on a second card beside it.

pub mod action_items;
pub mod actions;
pub mod assistants;
pub mod components;
pub mod confirm;
mod containment;
pub mod home;
pub mod icons;
pub mod import;
pub mod meeting;
pub mod menu;
pub mod onboarding;
pub mod palette;
pub mod people;
pub mod settings;
pub mod shortcuts;
pub mod sidebar;
pub mod theme;
pub mod transcript;
pub mod whats_new;

use std::cell::RefCell;
use std::rc::Rc;

use rune::{Cursor, Cx, Drag, El, Phase, Tx, col, el, row, text};
use rune_kit::Kit;

use crate::app::{App, Panel};
use crate::ui::components::{Chrome, ChromeButton, keys};
use crate::ui::icons as I;
use crate::ui::theme::{
    CARD_MIN_WIDTH, CARD_RADIUS, GUTTER, HEADER_HEIGHT, MEDIUM, Pal, TRAFFIC_LIGHTS_WIDTH, shade, ui,
};

/// The palette and rune-kit theme for one appearance, built once.
pub struct Look {
    pub p: Pal,
    pub k: Rc<Kit>,
}

thread_local! {
    static LOOKS: RefCell<[Option<Rc<Look>>; 2]> = const { RefCell::new([None, None]) };
}

pub fn look(dark: bool) -> Rc<Look> {
    LOOKS.with(|l| {
        let mut l = l.borrow_mut();
        l[dark as usize]
            .get_or_insert_with(|| {
                let p = Pal::new(dark);
                Rc::new(Look { p, k: Rc::new(p.kit()) })
            })
            .clone()
    })
}

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let dark = s.dark.unwrap_or_else(|| cx.system_dark());
    let look = look(dark);
    let (p, k) = (&look.p, &*look.k);
    // Full keyboard access: Return presses whatever has focus, and one neutral ring marks it.
    cx.press_on_return();
    cx.focus_ring(2.0, 2.0, p.focus_ring);
    cx.help_look(rune::HelpLook::system(dark).skip_delay(0.3));
    // The window's own width, which is known before anything is laid out. Reading the root's
    // rect instead answers only after a layout, so the first frame built everything twice.
    let width = cx.window_width().round();
    if width > 0.0 {
        s.laid_out_at(width);
    }
    let [sidebar_docked, transcript_docked] = s.docked();
    let mut body = row().key("body").w_full().grow(1.0).min_h(0.0);
    if sidebar_docked {
        body = body.child(sidebar::sidebar(s, p, k, dark));
    }
    let mut card_wrap =
        row().key("card-wrap").grow(1.0).shrink().min_w(0.0).h_full().pr(GUTTER).pb(GUTTER).child(card(s, p, k));
    if sidebar_docked {
        card_wrap = card_wrap.child(sidebar_handle());
    } else {
        card_wrap = card_wrap.pl(GUTTER);
    }
    body = body.child(card_wrap);
    if let Some(m) = s.open().filter(|_| transcript_docked) {
        body = body
            .child(row().key("transcript-column").h_full().pr(GUTTER).pb(GUTTER).child(transcript::panel(s, p, k, m)));
    }
    let mut root = col()
        .key("root")
        .w_full()
        .h_full()
        .fill(p.chrome)
        .child(header(s, p))
        .child(body)
        // A recording dropped anywhere on the window is imported.
        .on_drop_files(actions::import_dropped)
        .accepts_files(|file: &std::path::Path| {
            file.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| runola_core::import::EXTENSIONS.iter().any(|known| known.eq_ignore_ascii_case(e)))
        })
        // Not while recording, when importing isn't offered.
        .on_drop_hover(|s: &mut App, over, tx: &mut Tx| {
            tx.animated();
            s.dropping = over && s.live.is_none();
        })
        .on_drop_rejected(|s: &mut App, files, _| {
            let name = files.first().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned());
            s.say(format!(
                "{} isn’t a recording Runola can import. It reads {}.",
                name.unwrap_or_else(|| "That".into()),
                runola_core::import::READS
            ));
        });
    if let Some(panel) = s.floating() {
        root = root.child(floating(s, p, k, dark, panel));
    }
    if s.dropping {
        root = root.child(import::drop_layer(p));
    }
    if let Some(app) = s.offer.as_ref().filter(|_| s.live.is_none()) {
        root = root.child(offer(p, app));
    }
    if let Some(draft) = &s.settings {
        for layer in settings::sheet(s, p, k, draft) {
            root = root.child(layer);
        }
    }
    if let Some(walk) = &s.onboarding {
        for layer in onboarding::sheet(p, k, walk) {
            root = root.child(layer);
        }
    }
    if s.whats_new && s.onboarding.is_none() {
        root = root.children(whats_new::sheet(p));
    }
    if let Some((rename, person)) =
        s.person_rename.as_ref().filter(|r| r.confirming).and_then(|r| Some((r, s.person(&r.key)?)))
    {
        let body = people::confirmation(s, p, person, rename);
        root = root.children(confirm::modal(p, "rename-confirm", "Rename everywhere?", body, people::cancel_rename));
    }
    if let Some(confirm) = &s.confirm {
        root = root.children(confirm::layers(p, confirm));
    }
    if s.shortcuts && s.onboarding.is_none() {
        root = root.children(shortcuts::sheet(s, p, k));
    }
    if let Some(palette) = &s.palette {
        for layer in palette::layers(s, p, k, palette) {
            root = root.child(layer);
        }
    }
    // Above the settings sheet, so what its buttons say isn't drawn under the scrim.
    if let Some((message, _)) = &s.toast {
        root = root.child(toast(s, p, message));
    }
    // A menu hangs over whatever opened it, a sheet included.
    root.children(menu::layers(s, p, k, cx))
}

/// A panel called up in a window too narrow for it, over the card. A click outside it, or
/// Escape, puts it away.
fn floating(s: &App, p: &Pal, k: &Kit, dark: bool, panel: Panel) -> El {
    let inner = match (panel, s.open()) {
        (Panel::Transcript, Some(m)) => transcript::panel(s, p, k, m),
        _ => sidebar::sidebar(s, p, k, dark).radius(CARD_RADIUS).border(1.0, p.line).clip_rounded(CARD_RADIUS),
    };
    // A light scrim sets the card back, and in the dark, where a shadow doesn't read, a pale
    // ring lifts the panel off it.
    let layer = row()
        .key("floating-layer")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .pt(HEADER_HEIGHT)
        .px(GUTTER)
        .pb(GUTTER)
        .fill(shade(if p.dark { 0.3 } else { 0.08 }));
    let layer = if panel == Panel::Transcript { layer.justify_end() } else { layer };
    let ring = if p.dark { p.text.alpha(0.16) } else { p.line };
    layer.child(
        el().key(format!("floating-{}", if panel == Panel::Sidebar { "sidebar" } else { "transcript" }))
            .h_full()
            .radius(CARD_RADIUS)
            .shadow(6.0, 24.0, shade(if p.dark { 0.5 } else { 0.16 }))
            .child(inner)
            .child(el().absolute(0.0, 0.0).w_full().h_full().radius(CARD_RADIUS).border(1.0, ring).inert())
            .modal_tx(true, |s: &mut App, tx: &mut Tx| {
                tx.instant();
                s.peek = None;
            }),
    )
}

/// The toast and the call offer drop in from under the header and go back up, a little faster.
fn from_header() -> rune::Transition {
    rune::Transition::offset(0.0, -8.0).combined(rune::Transition::opacity()).springs(rune::tok::motion::pair::SNAP)
}

/// A call has started somewhere: one press records it.
fn offer(p: &Pal, app: &str) -> El {
    row()
        .key("offer-layer")
        .absolute(0.0, HEADER_HEIGHT + 10.0)
        .w_full()
        .justify_center()
        .transition(from_header())
        .child(
            row()
                .key("offer")
                .role("status")
                .h(40.0)
                .pl(14.0)
                .pr(5.0)
                .gap(10.0)
                .radius(20.0)
                .center_y()
                .fill(p.elevated)
                .border(1.0, p.line)
                .shadow(4.0, 14.0, shade(if p.dark { 0.4 } else { 0.1 }))
                .child(el().size(7.0, 7.0).radius(3.5).fill(p.green))
                .child(text(format!("{app} is on a call")).font(ui(12.5, MEDIUM)).color(p.text).single_line())
                .child(
                    components::action_button(p, "offer-record", None, "Record", true, true)
                        .radius(15.0)
                        .on_press(actions::record_offer),
                )
                .child(
                    ChromeButton::new("offer-dismiss", "Not this one")
                        .icon(&I::CLOSE, 12.0)
                        .build(p)
                        .on_press(actions::dismiss_offer),
                ),
        )
}

/// The call a recording was started for is over: one press stops and writes it up.
/// Where the prompt to stop goes once the call a recording was started for has ended.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// In the meeting's own action row, around its Stop button, while that meeting is open.
    Page,
    /// In the header, where it covers nothing, while another page is open.
    Header,
}

pub fn ended_place(s: &App) -> Option<Ended> {
    let live = s.live.as_ref().filter(|live| live.call_ended)?;
    Some(if s.open().is_some_and(|m| m.id == live.id) { Ended::Page } else { Ended::Header })
}

fn ended_in_header(p: &Pal) -> El {
    row()
        .key("ended")
        .role("status")
        .label("The call has ended")
        .h(30.0)
        .pl(12.0)
        .pr(3.0)
        .gap(8.0)
        .radius(15.0)
        .center_y()
        .fill(p.elevated)
        .border(1.0, p.line)
        .transition(rune::Transition::opacity().springs(rune::tok::motion::pair::SNAP))
        .child(el().size(7.0, 7.0).radius(3.5).fill(p.red))
        .child(text("The call has ended").font(ui(12.5, MEDIUM)).color(p.text).single_line())
        .child(
            components::action_button(p, "ended-stop", Some(&I::STOP), "Stop and write notes", true, true)
                .h(24.0)
                .px(10.0)
                .radius(12.0)
                .on_press(actions::stop),
        )
        .child(keep_recording(p))
}

/// Puts the prompt away and leaves the recording running.
pub fn keep_recording(p: &Pal) -> El {
    ChromeButton::new("ended-dismiss", "Keep Recording").icon(&I::CLOSE, 12.0).build(p).on_press(|s: &mut App| {
        if let Some(live) = &mut s.live {
            live.call_ended = false;
        }
    })
}

/// A passing message, with Undo when what it says can be taken back. It stays while the
/// pointer is on it.
fn toast(s: &App, p: &Pal, message: &str) -> El {
    let undo = s.undo.is_some();
    let mut t = row()
        .key("toast")
        .role("status")
        .min_h(30.0)
        .pl(14.0)
        .pr(if undo { 4.0 } else { 14.0 })
        .py(if undo { 3.0 } else { 6.0 })
        .gap(10.0)
        .radius(16.0)
        .center_y()
        .fill(p.elevated)
        .border(1.0, p.line)
        .shadow(4.0, 14.0, shade(if p.dark { 0.4 } else { 0.1 }))
        .child(text(message.to_string()).font(ui(12.5, MEDIUM)).color(p.text).wrap().max_w(520.0));
    if undo {
        t = t
            .child(
                ChromeButton::new("toast-undo", "Undo")
                    .style(Chrome::Text)
                    .hint(keys("⌘Z"))
                    .on(true)
                    .build(p)
                    .h(24.0)
                    .radius(12.0)
                    .on_press(|s: &mut App, tx: &mut Tx| {
                        tx.instant();
                        s.undo();
                    }),
            )
            .on_hover_change(|s: &mut App, over: bool, _: &mut Tx| s.toast_held = over);
    }
    // Over the card, clear of the panels beside it or floating over it.
    let [sidebar, transcript] = s.docked();
    let floating = s.floating();
    let left = if sidebar || floating == Some(Panel::Sidebar) { s.sidebar_width + GUTTER } else { 24.0 };
    let right = if transcript || floating == Some(Panel::Transcript) { s.transcript_width + GUTTER } else { 24.0 };
    let layer = row()
        .key("toast-layer")
        .absolute(0.0, HEADER_HEIGHT + 10.0)
        .w_full()
        .justify_center()
        .pl(left)
        .pr(right)
        .transition(from_header())
        .child(t);
    // A toast with nothing to press lets the pointer through to what is under it.
    if undo { layer } else { layer.inert() }
}

fn header(s: &App, p: &Pal) -> El {
    let open = s.open().is_some();
    row()
        .key("header")
        .w_full()
        .h(HEADER_HEIGHT)
        .pl(TRAFFIC_LIGHTS_WIDTH)
        .pr(GUTTER)
        .gap(2.0)
        .center_y()
        .window_drag()
        .child(
            ChromeButton::new("toggle-sidebar", "Toggle Sidebar")
                .icon(&I::SIDEBAR, 15.0)
                .hint(keys("⌘\\"))
                .on(s.showing(Panel::Sidebar))
                .build(p)
                .on_press(actions::toggle_sidebar),
        )
        .child(el().grow(1.0))
        .children((ended_place(s) == Some(Ended::Header)).then(|| ended_in_header(p)))
        .child(el().grow(1.0))
        .child(
            ChromeButton::new("find", "Search")
                .icon(&I::SEARCH, 12.0)
                .style(Chrome::Field)
                .hint(keys("⌘K"))
                .width(200.0)
                .build(p)
                .mr(6.0)
                .on_press(crate::palette::open),
        )
        .child(
            ChromeButton::new("transcript-toggle", "Transcript")
                .icon(&I::TRANSCRIPT, 15.0)
                .hint(keys("⌘L"))
                .on(open && s.showing(Panel::Transcript))
                .enabled(open)
                .build(p)
                .on_press(actions::toggle_transcript),
        )
}

fn card(s: &App, p: &Pal, k: &Kit) -> El {
    let inner = match (s.open(), &s.view, &s.import) {
        (Some(m), _, _) => meeting::detail(s, p, k, m),
        (None, crate::app::View::ActionItems, _) => action_items::page(s, p),
        (None, crate::app::View::People, _) => people::list(s, p),
        (None, crate::app::View::Person(key), _) => people::page(s, p, k, key),
        (None, crate::app::View::Unsaved(uid), _) => meeting::unsaved_page(s, p, k, uid),
        (None, crate::app::View::Meetings, Some(import)) => import::card(p, k, import),
        (None, crate::app::View::Meetings, None) => home::home(s, p, k),
    };
    col()
        .key("card")
        // Moving between meetings happens all day: the page changes at once.
        .instant_changes()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .radius(CARD_RADIUS)
        .fill(p.paper)
        .border(1.0, p.line)
        .clip_rounded(CARD_RADIUS)
        .child(inner)
}

/// The sidebar's right edge, in the gutter beside the card.
fn sidebar_handle() -> El {
    el().key("sidebar-resize").w(8.0).h_full().absolute(-4.0, 0.0).cursor(Cursor::ResizeColumn).on_drag(
        |s: &mut App, d: &mut Drag, _: &mut Tx| match d.phase {
            Phase::Down => s.drag_from = s.sidebar_width,
            Phase::Move if d.dx.abs() < 2.0 && s.sidebar_width == s.drag_from => {}
            Phase::Move => {
                use crate::window_state::{SIDEBAR_MAX_WIDTH, SIDEBAR_MIN_WIDTH};
                // Not so wide that the card, or the transcript beside it, would have to give way.
                let transcript = if s.docked()[1] { s.transcript_width + GUTTER } else { 0.0 };
                let window = s.window_width.get();
                let widest = if window > 0.0 {
                    (window - GUTTER - CARD_MIN_WIDTH - transcript).clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH)
                } else {
                    SIDEBAR_MAX_WIDTH
                };
                s.sidebar_width = (s.drag_from + d.dx).clamp(SIDEBAR_MIN_WIDTH, widest);
            }
            Phase::Up => {
                // Escape, or the window losing the pointer, puts the width back.
                if d.cancelled() {
                    s.sidebar_width = s.drag_from;
                }
            }
        },
    )
}

#[cfg(test)]
mod first_frame_tests;
