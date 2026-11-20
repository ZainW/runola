//! The card when no meeting is open: start recording, the meetings still waiting for their
//! notes, and whether Runola is listening for calls.

use rune::{El, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{Kit, Spinner};

use crate::app::{App, Meeting, SILENT, Stage, WRITTEN_ELSEWHERE};
use crate::ui::components::{action_button, keys, rule};
use crate::ui::icons as I;
use crate::ui::theme::{MEDIUM, Pal, SEMIBOLD, mono, serif, shortcut, ui};

/// How many waiting meetings the card lists; the sidebar has the rest.
const LISTED: usize = 6;

pub fn home(s: &App, p: &Pal, k: &Kit) -> El {
    let mut c = col()
        .key("home-rows")
        .w_full()
        .max_w(520.0)
        .child(text("Runola").font(serif(30.0, SEMIBOLD)).color(p.text).pb(18.0))
        .child(start(s, p))
        .child(detection(s, p).pt(14.0));
    let waiting: Vec<&Meeting> = s.meetings.iter().filter(|m| waits(m)).collect();
    if !waiting.is_empty() {
        c = c.child(
            text("Waiting for notes").font(ui(11.5, MEDIUM)).color(p.tertiary).single_line().pt(40.0).pb(8.0).px(2.0),
        );
        let mut list = col().key("waiting-list").w_full().radius(10.0).border(1.0, p.line).clip_rounded(10.0);
        for (i, m) in waiting.iter().take(LISTED).enumerate() {
            if i > 0 {
                list = list.child(rule(p));
            }
            list = list.child(waiting_row(p, k, m));
        }
        c = c.child(list);
        if waiting.len() > LISTED {
            c = c.child(
                text(format!("And {} more in the sidebar.", waiting.len() - LISTED))
                    .font(ui(12.0, 400.0))
                    .color(p.tertiary)
                    .pt(10.0)
                    .px(2.0),
            );
        }
    }
    col()
        .key("home")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(col().w_full().items_center().px(36.0).pt(84.0).pb(48.0).child(c))
        .scroll(ScrollSpec { stick_bottom: false })
}

/// Has audio and no notes: being written up now, or left unfinished.
fn waits(m: &Meeting) -> bool {
    !m.rewriting && matches!(m.stage, Stage::Unfinished | Stage::Transcribing | Stage::Writing)
}

/// The one thing to do from here, or the way back to the recording under way.
fn start(s: &App, p: &Pal) -> El {
    if let Some(id) = s.live.as_ref().map(|l| l.id.clone()) {
        return row().child(
            action_button(p, "home-recording", Some(&I::DISC), "Back to the recording", true, true).on_press_tx(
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
            .on_press_tx(crate::ui::actions::new_meeting),
    );
    r = r.child(text(keys("⌘N")).font(shortcut(11.0)).color(p.tertiary).single_line());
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
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(text(m.date.clone()).font(mono(11.0, 400.0)).color(p.tertiary).single_line())
                .child(text("·").font(ui(11.5, 400.0)).color(p.tertiary))
                .child(text(why).font(ui(12.0, 400.0)).color(tint).single_line().truncate().shrink().min_w(0.0)),
        );
    let id = m.id.clone();
    let mut r = row()
        .key(format!("waiting-{}", m.id))
        .role("button")
        .label(format!("Open {}", m.title))
        .w_full()
        .gap(10.0)
        .pl(12.0)
        .pr(8.0)
        .py(9.0)
        .center_y()
        .hover(p.hover)
        .child(el().w(14.0).center().child(lead))
        .child(words)
        .on_press_tx(move |s: &mut App, tx: &mut Tx| {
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
        r = r.child(action_button(p, format!("retry-{}", m.id), Some(glyph), title, false, true).on_press_tx(
            move |s: &mut App, tx: &mut Tx| {
                tx.instant();
                s.write_up(&id);
            },
        ));
    }
    r
}
