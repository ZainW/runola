//! What's new: a sheet shown once after an update that brings something worth stopping for.
//! Someone setting Runola up for the first time gets the walkthrough instead, never this.

use rune::{El, ScrollSpec, Tx, col, el, icon, row, text};

use crate::app::{App, Page};
use crate::ui::components::{Chrome, ChromeButton, action_button};
use crate::ui::icons as I;
use crate::ui::theme::{LineHeight as _, MEDIUM, Pal, SEMIBOLD, mono, serif, shade, ui};

/// The release the sheet is about. When a later release has news worth a sheet, change the
/// sheet and this, and everyone sees it once more.
pub const RELEASE: &str = "0.4";

/// Where the release last shown is noted: in the state folder, not the settings, so an older
/// Runola reading the settings never trips over it.
fn noted() -> Option<std::path::PathBuf> {
    runola_core::paths::state_dir().ok().map(|dir| dir.join("whats-new-seen"))
}

/// Whether this release's sheet is still to be shown.
pub fn due() -> bool {
    noted().is_some_and(|path| std::fs::read_to_string(path).map_or(true, |seen| seen.trim() != RELEASE))
}

/// Notes that this release's sheet has been shown, or isn't needed.
pub fn seen() {
    let Some(path) = noted() else { return };
    if let Err(e) = runola_core::fsx::write_atomic(&path, RELEASE.as_bytes(), false) {
        // It shows once more next time; nothing else is lost.
        log::warn!("couldn't note that What's new was seen: {e:#}");
    }
}

/// Puts the sheet away for good.
pub fn close(s: &mut App, tx: &mut Tx) {
    tx.instant();
    if s.engine.is_some() {
        seen();
    }
    s.whats_new = false;
}

/// Puts the sheet away and opens Settings where the models are chosen.
fn to_settings(s: &mut App, tx: &mut Tx) {
    close(s, tx);
    crate::ui::actions::open_settings_at(s, tx, Page::Transcription);
}

/// The scrim and the sheet, as layers over the window.
pub fn sheet(p: &Pal) -> Vec<El> {
    let head = col()
        .w_full()
        .gap(8.0)
        .child(text(format!("What’s new in Runola {RELEASE}")).font(mono(11.0, MEDIUM)).color(p.accent))
        .child(text("Cohere Transcribe 2 is here").font(serif(26.0, SEMIBOLD)).color(p.text).wrap())
        .child(
            text("Cohere’s new speech model came out on 7 December, and it now transcribes your meetings on this computer, with nothing uploaded. It replaces Cohere Transcribe 03-2026, and brings a small, fast sibling.")
                .font(ui(13.0, 400.0).lines(1.5))
                .color(p.secondary)
                .wrap(),
        );

    let points = col()
        .w_full()
        .gap(10.0)
        .child(point(
            p,
            &I::DOWNLOAD,
            "Already using Cohere? You’ve been moved up",
            "Transcribe 2 downloads with your next meeting, or now from Settings. Opening Settings also removes the old 2.4 GB model.",
        ))
        .child(point(
            p,
            &I::GLOBE,
            "It finds the language",
            "No need to pick one first. Name one of its 14 languages in Settings if every meeting is in it.",
        ))
        .child(point(
            p,
            &I::BOLT,
            "New: Transcribe 2 Nano",
            "670 MB, about as quick as Parakeet, and more accurate than the model it replaces.",
        ));

    let content = col()
        .key("whats-new-content")
        .w_full()
        .gap(14.0)
        .child(head)
        .child(accuracy(p))
        .child(points)
        .child(speakers(p))
        // In a short window the sheet scrolls and the buttons stay put.
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false });

    let footer = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            ChromeButton::new("whats-new-settings", "Choose a model…")
                .style(Chrome::Text)
                .build(p)
                .on_press_tx(to_settings),
        )
        .child(el().grow(1.0))
        .child(action_button(p, "whats-new-done", None, "Got it", true, true).autofocus().on_press_tx(close));

    let body = col()
        .key("whats-new")
        .role("dialog")
        .label("What’s new in Runola")
        .w(580.0)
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
        el().key("whats-new-scrim")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .fill(shade(0.25))
            .a11y_hidden()
            .transition(rune::Transition::opacity().springs(rune::tok::motion::pair::SNAP)),
        col()
            .key("whats-new-layer")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .padding(16.0)
            .center()
            .child(body)
            .transition(rune::Transition::scale(0.97).springs(rune::tok::motion::pair::SNAP)),
    ]
}

/// A figure: a well with a caption under it.
/// The well is one image to a screen reader, read as `label`.
fn figure(p: &Pal, key: &str, inner: El, label: &str, caption: &str) -> El {
    col()
        .key(key.to_string())
        .w_full()
        .gap(8.0)
        .child(
            col()
                .role("image")
                .label(label.to_string())
                .w_full()
                .padding(16.0)
                .gap(12.0)
                .radius(10.0)
                .fill(p.well)
                .border(1.0, p.line)
                .child(inner),
        )
        .child(text(caption.to_string()).font(ui(11.0, 400.0).lines(1.5)).color(p.secondary).wrap())
}

/// Error rates for the old model and the two new ones, as bars on one scale.
fn accuracy(p: &Pal) -> El {
    // The transcribe.cpp maintainers measured all three models at Q8_0 on 14 FLEURS languages.
    // They counted errors by character for Chinese, Japanese and Korean, and by word elsewhere.
    let rates: [(&str, f32, rune::Color); 3] = [
        ("Transcribe 03-2026", 6.71, p.strong_line),
        ("Transcribe 2 Nano", 5.67, p.accent.alpha(0.55)),
        ("Transcribe 2", 4.31, p.accent),
    ];
    let scale = 7.0;
    let mut bars =
        col().w_full().gap(10.0).child(text("Error rate, %").font(ui(12.0, MEDIUM)).color(p.text)).a11y_hidden();
    for (name, rate, color) in rates {
        bars = bars.child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(text(name).font(ui(12.0, 400.0)).color(p.secondary).w(132.0).single_line())
                .child(
                    row()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .h(12.0)
                        .radius(6.0)
                        .fill(p.line.alpha(0.5))
                        .child(el().h_full().w_frac(rate / scale).radius(6.0).fill(color)),
                )
                .child(text(format!("{rate:.1}")).font(mono(11.5, MEDIUM)).color(p.text).w(28.0).single_line()),
        );
    }
    figure(
        p,
        "whats-new-accuracy",
        bars,
        "Average error rate on FLEURS: Transcribe 03-2026 6.7%, Transcribe 2 Nano 5.7%, Transcribe 2 4.3%.",
        "A third fewer mistakes than 03-2026. Error rate averaged over the 14 languages of the FLEURS test set, counted by word, and by character for Chinese, Japanese and Korean. Lower is better.",
    )
}

/// Two people talking over a recording, each word marked in its speaker's colour, as the
/// transcript now has them.
fn speakers(p: &Pal) -> El {
    let (you, sam) = (p.voice(None), p.voice(Some(0)));
    // Heights of the recording's bars, as said by whom: a made-up exchange, drawn the same
    // every time.
    let heights = [
        5.0, 9.0, 14.0, 20.0, 12.0, 17.0, 24.0, 15.0, 10.0, 18.0, 22.0, 13.0, 8.0, 4.0, 3.0, 6.0, 12.0, 21.0, 26.0,
        17.0, 11.0, 19.0, 14.0, 7.0, 5.0, 9.0, 16.0, 23.0, 15.0, 9.0, 13.0, 18.0, 11.0, 6.0, 3.0,
    ];
    let spoke = |i: usize| if (14..24).contains(&i) { sam } else { you };
    let mut wave = row().w_full().h(30.0).gap(3.0).center_y();
    for (i, height) in heights.iter().enumerate() {
        wave = wave.child(el().grow(1.0).h(*height).radius(1.5).fill(spoke(i)));
    }
    let said: [(&str, bool); 12] = [
        ("Can", true),
        ("we", true),
        ("ship", true),
        ("Thursday?", true),
        ("Thursday", false),
        ("works.", false),
        ("Great,", true),
        ("I’ll", true),
        ("tell", true),
        ("the", true),
        ("team", true),
        ("now.", true),
    ];
    let mut words = row().w_full().gap(6.0).flex_wrap();
    for (word, mine) in said {
        let color = if mine { you } else { sam };
        words = words.child(
            col()
                .gap(3.0)
                .child(text(word).font(ui(12.5, 400.0)).color(p.text).single_line())
                .child(el().w_full().h(2.0).radius(1.0).fill(color)),
        );
    }
    let legend = row().gap(14.0).center_y().child(swatch(p, you, "You")).child(swatch(p, sam, "Speaker 1"));
    figure(
        p,
        "whats-new-speakers",
        col().w_full().gap(12.0).a11y_hidden().child(legend).child(wave).child(words),
        "A recording of two people, each word marked with who said it. You: “Can we ship Thursday?” Speaker 1: “Thursday works.” You: “Great, I’ll tell the team now.”",
        "Cohere Transcribe 2 says when each word was spoken, so a two-word reply lands with the person who said it.",
    )
}

fn swatch(p: &Pal, color: rune::Color, name: &str) -> El {
    row()
        .gap(6.0)
        .center_y()
        .child(el().size(8.0, 8.0).radius(4.0).fill(color))
        .child(text(name.to_string()).font(ui(11.5, MEDIUM)).color(p.secondary).single_line())
}

/// One thing that changed, with its icon.
fn point(p: &Pal, glyph: &'static rune::Icon, title: &str, words: &str) -> El {
    row()
        .w_full()
        .gap(12.0)
        .child(el().size(28.0, 28.0).radius(7.0).fill(p.hover).center().child(icon(glyph, 14.0).color(p.secondary)))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(3.0)
                .pt(1.0)
                .child(text(title.to_string()).font(ui(13.0, SEMIBOLD)).color(p.text).wrap())
                .child(text(words.to_string()).font(ui(12.5, 400.0).lines(1.5)).color(p.secondary).wrap()),
        )
}
