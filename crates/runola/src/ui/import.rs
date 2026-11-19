//! A recording made elsewhere, becoming a meeting: how much of the file has been read, or why
//! it couldn't be. Once it is in, it is a meeting like any other, written up the same way.

use rune::{El, Tx, col, el, icon, row, text};
use rune_kit::{Kit, Spinner};

use crate::app::{App, Import};
use crate::ui::actions;
use crate::ui::components::{action_button, keys, progress_bar};
use crate::ui::icons as I;
use crate::ui::meeting::status_box;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{BOLD, MEDIUM, Pal, READING_WIDTH, mono, serif, ui};

/// The import on the card, where a meeting would be.
pub fn card(p: &Pal, k: &Kit, import: &Import) -> El {
    let label = if import.failed.is_some() { "Not imported" } else { "Importing a recording" };
    let mut page = col()
        .key("import-page")
        .w_full()
        .px(36.0)
        .pt(30.0)
        .pb(48.0)
        .gap(14.0)
        .child(text(label).font(mono(11.5, 400.0)).color(p.tertiary).single_line())
        .child(
            text(import.name.clone())
                .font(serif(27.0, BOLD).lines(1.3))
                .color(p.text)
                .wrap()
                .w_full()
                .max_w(READING_WIDTH),
        );
    let (status, buttons) = match &import.failed {
        None => {
            let percent = (import.progress * 100.0).floor() as u32;
            let status = status_box(
                p,
                "importing",
                Spinner::new().size(16.0).build(k),
                format!("Reading the recording… {percent}%"),
                format!(
                    "Its sound is copied into your library as one track. {} stays where it is, unchanged.",
                    import.name
                ),
            );
            let status = col()
                .w_full()
                .max_w(READING_WIDTH)
                .gap(10.0)
                .child(status)
                .child(progress_bar(p, "import-progress", import.progress))
                .child(
                    text("Then it is transcribed and the notes are written, as after a call. With no microphone of yours in it, nobody is “Me”: name the voices once the transcript is in.")
                        .font(ui(12.0, 400.0))
                        .color(p.secondary)
                        .wrap(),
                );
            let stop = action_button(p, "stop-import", None, "Stop importing", false, true).on_press_tx(
                |s: &mut App, tx: &mut Tx| {
                    tx.instant();
                    s.dismiss_import();
                },
            );
            (status, row().gap(8.0).child(stop))
        }
        Some(why) => {
            let status = col().w_full().max_w(READING_WIDTH).child(status_box(
                p,
                "import-failed",
                icon(&I::WARNING, 15.0).color(p.amber),
                "This recording couldn’t be imported.".to_string(),
                format!("{why} Nothing was added to your library."),
            ));
            let again = action_button(p, "import-again", Some(&I::IMPORT), "Choose another file…", true, true)
                .help(keys("Import recording  ⌘O"))
                .on_press_tx(actions::import_recording);
            let dismiss = action_button(p, "dismiss-import", None, "Dismiss", false, true).on_press_tx(
                |s: &mut App, tx: &mut Tx| {
                    tx.instant();
                    s.dismiss_import();
                },
            );
            (status, row().gap(8.0).child(again).child(dismiss))
        }
    };
    page = page.child(el().w_full().pt(8.0).child(status)).child(buttons.pt(4.0));
    col().key("import").w_full().h_full().min_h(0.0).child(page)
}

/// The import in the sidebar, under New meeting, so it can be found again from a meeting.
pub fn sidebar_row(s: &App, p: &Pal, import: &Import) -> El {
    let shown = s.selected.is_none();
    let (line, tint) = match &import.failed {
        Some(_) => ("Couldn’t import it".to_string(), p.amber),
        None => (format!("Importing… {}%", (import.progress * 100.0).floor() as u32), p.secondary),
    };
    let glyph = if import.failed.is_some() { &I::WARNING } else { &I::IMPORT };
    let card = row()
        .key("card")
        .w_full()
        .h(42.0)
        .px(10.0)
        .gap(9.0)
        .center_y()
        .radius(8.0)
        .child(el().size(20.0, 20.0).center().child(icon(glyph, 13.0).color(tint)))
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(text(import.name.clone()).font(ui(12.5, MEDIUM)).color(p.text).single_line().truncate())
                .child(text(line).font(ui(11.5, 400.0).features("'tnum' 1")).color(tint).single_line()),
        );
    let card = if shown { card.fill(p.selected) } else { card.hover(p.hover).press(p.hover) };
    el().key("import-row").role("button").label(format!("Importing {}", import.name)).w_full().child(card).on_press_tx(
        |s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.show_import();
        },
    )
}

/// Over the whole window while a recording is dragged in.
pub fn drop_layer(p: &Pal) -> El {
    el().key("drop-layer").absolute(0.0, 0.0).w_full().h_full().padding(6.0).inert().child(
        el().w_full()
            .h_full()
            .radius(14.0)
            .fill(p.accent.alpha(0.06))
            .border(2.0, p.accent.alpha(0.55))
            .center()
            .child(
                row()
                    .h(40.0)
                    .px(16.0)
                    .gap(9.0)
                    .radius(20.0)
                    .center_y()
                    .fill(p.elevated)
                    .border(1.0, p.line)
                    .child(icon(&I::IMPORT, 14.0).color(p.accent))
                    .child(
                        text("Drop to make a meeting of this recording")
                            .font(ui(12.5, MEDIUM))
                            .color(p.text)
                            .single_line(),
                    ),
            ),
    )
}
