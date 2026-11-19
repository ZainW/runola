//! The window: a header across the top, the sidebar, the meeting on a card of paper, and its
//! transcript on a second card beside it.

pub mod actions;
pub mod assistants;
pub mod components;
pub mod icons;
pub mod import;
pub mod meeting;
pub mod onboarding;
pub mod settings;
pub mod sidebar;
pub mod theme;
pub mod transcript;

use std::cell::RefCell;
use std::rc::Rc;

use rune::{Cursor, Cx, Drag, El, Phase, Tx, col, el, row, text};
use rune_kit::Kit;

use crate::app::App;
use crate::ui::components::{Chrome, ChromeButton, keys};
use crate::ui::icons as I;
use crate::ui::theme::{
    CARD_RADIUS, GUTTER, HEADER_HEIGHT, MEDIUM, Pal, SEMIBOLD, TRAFFIC_LIGHTS_WIDTH, serif, shade, ui,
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
    let mut body = row().key("body").w_full().grow(1.0).min_h(0.0);
    if s.sidebar_visible {
        body = body.child(sidebar::sidebar(s, p, k, dark));
    }
    let mut card_wrap =
        row().key("card-wrap").grow(1.0).shrink().min_w(0.0).h_full().pr(GUTTER).pb(GUTTER).child(card(s, p, k));
    if s.sidebar_visible {
        card_wrap = card_wrap.child(sidebar_handle());
    } else {
        card_wrap = card_wrap.pl(GUTTER);
    }
    body = body.child(card_wrap);
    if let Some(m) = s.open().filter(|_| s.transcript_visible) {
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
    if s.dropping {
        root = root.child(import::drop_layer(p));
    }
    if let Some(app) = s.offer.as_ref().filter(|_| s.live.is_none()) {
        root = root.child(offer(p, app));
    }
    if s.live.as_ref().is_some_and(|live| live.call_ended) {
        root = root.child(call_ended(p));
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
    // Above the settings sheet, so what its buttons say isn't drawn under the scrim.
    if let Some((message, _)) = &s.toast {
        root = root.child(toast(p, message));
    }
    root
}

/// The toast and the call pills drop in from under the header and go back up, a little faster.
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
                        .on_press_tx(actions::record_offer),
                )
                .child(
                    ChromeButton::new("offer-dismiss", "Not this one")
                        .icon(&I::CLOSE, 12.0)
                        .build(p)
                        .on_press_tx(actions::dismiss_offer),
                ),
        )
}

/// The call a recording was started for is over: one press stops and writes it up.
fn call_ended(p: &Pal) -> El {
    row()
        .key("ended-layer")
        .absolute(0.0, HEADER_HEIGHT + 10.0)
        .w_full()
        .justify_center()
        .transition(from_header())
        .child(
            row()
                .key("ended")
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
                .child(text("The call has ended").font(ui(12.5, MEDIUM)).color(p.text).single_line())
                .child(
                    components::action_button(p, "ended-stop", Some(&I::STOP), "Stop and write notes", true, true)
                        .on_press_tx(actions::stop),
                )
                .child(ChromeButton::new("ended-dismiss", "Keep Recording").icon(&I::CLOSE, 12.0).build(p).on_press(
                    |s: &mut App| {
                        if let Some(live) = &mut s.live {
                            live.call_ended = false;
                        }
                    },
                )),
        )
}

fn toast(p: &Pal, message: &str) -> El {
    row()
        .key("toast-layer")
        .absolute(0.0, HEADER_HEIGHT + 10.0)
        .w_full()
        .justify_center()
        .px(24.0)
        .inert()
        .transition(from_header())
        .child(
            row()
                .key("toast")
                .role("status")
                .min_h(30.0)
                .px(14.0)
                .py(6.0)
                .radius(15.0)
                .center_y()
                .fill(p.elevated)
                .border(1.0, p.line)
                .shadow(4.0, 14.0, shade(if p.dark { 0.4 } else { 0.1 }))
                .child(text(message.to_string()).font(ui(12.5, MEDIUM)).color(p.text).wrap().max_w(520.0)),
        )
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
                .build(p)
                .on_press_tx(actions::toggle_sidebar),
        )
        .child(el().grow(1.0))
        .child(
            ChromeButton::new("find", "Search")
                .icon(&I::SEARCH, 12.0)
                .style(Chrome::Field)
                .hint(keys("⌘K"))
                .width(200.0)
                .build(p)
                .mr(6.0)
                .on_press_tx(actions::focus_filter),
        )
        .child(
            ChromeButton::new("transcript-toggle", "Transcript")
                .icon(&I::TRANSCRIPT, 15.0)
                .hint(keys("⌘L"))
                .on(s.transcript_visible && open)
                .enabled(open)
                .build(p)
                .on_press_tx(actions::toggle_transcript),
        )
}

fn card(s: &App, p: &Pal, k: &Kit) -> El {
    let inner = match (s.open(), &s.import) {
        (Some(m), _) => meeting::detail(s, p, k, m),
        (None, Some(import)) => import::card(p, k, import),
        (None, None) => placeholder(p),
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

fn placeholder(p: &Pal) -> El {
    col()
        .key("placeholder")
        .w_full()
        .h_full()
        .center()
        .gap(10.0)
        .child(text("Runola").font(serif(30.0, SEMIBOLD)).color(p.text))
        .child(text("Pick a meeting, or start a new one.").font(ui(13.0, 400.0)).color(p.secondary))
        .child(text("Runola also offers to record when a call starts.").font(ui(12.0, 400.0)).color(p.tertiary))
}

/// The sidebar's right edge, in the gutter beside the card.
fn sidebar_handle() -> El {
    el().key("sidebar-resize").w(8.0).h_full().absolute(-4.0, 0.0).cursor(Cursor::ResizeColumn).on_drag(
        |s: &mut App, d: &mut Drag, _: &mut Tx| match d.phase {
            Phase::Down => s.drag_from = s.sidebar_width,
            Phase::Move => s.sidebar_width = (s.drag_from + d.dx).clamp(240.0, 440.0),
            Phase::Up => {}
        },
    )
}
