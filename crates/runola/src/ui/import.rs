//! A recording made elsewhere, becoming a meeting: how much of the file has been read, or why
//! it couldn't be. Once it is in, it is a meeting like any other, written up the same way.

use rune::{El, Tx, col, el, icon, row, text};
use rune_kit::{Kit, Spinner};

use crate::app::{App, Import};
use crate::ui::actions;
use crate::ui::components::{action_button, keys, level_bar};
use crate::ui::icons as I;
use crate::ui::meeting::status_box;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{BOLD, MEDIUM, Pal, READING_WIDTH, SEMIBOLD, mono, serif, shade, ui};

/// The import on the card, where a meeting would be: what the meeting will be called, and
/// how far the file has been read, or why it couldn't be.
pub fn card(p: &Pal, k: &Kit, import: &Import) -> El {
    let label = match import.failed {
        Some(_) => format!("Not imported · {}", import.name),
        None => format!("Importing {}", import.name),
    };
    let mut page = col()
        .key("import-page")
        .w_full()
        .px(36.0)
        .pt(30.0)
        .pb(48.0)
        .gap(14.0)
        .child(text(label).font(mono(11.5, 400.0)).color(p.secondary).single_line().truncate().max_w(READING_WIDTH))
        .child(
            text(import.title.clone())
                .font(serif(27.0, BOLD).lines(1.3))
                .color(p.text)
                .wrap()
                .w_full()
                .max_w(READING_WIDTH),
        );
    let (status, buttons) = match &import.failed {
        None => {
            let percent = (import.progress * 100.0).floor() as u32;
            let doing = match import.stopping {
                true => "Stopping…".to_string(),
                false => format!("Reading the recording… {percent}%"),
            };
            // As the write-up's banner: its words change with every percent, so the bar carries
            // the value for a screen reader rather than the box being a live region.
            let done = import.progress.clamp(0.0, 1.0);
            let bar = level_bar(p, "import-progress", done, 160.0)
                .role("progressbar")
                .label("Reading the recording")
                .range_value(f64::from(done), 0.0, 1.0)
                .a11y_value(format!("{percent}%"));
            let status = col().w_full().max_w(READING_WIDTH).child(
                status_box(
                    p,
                    "importing",
                    Spinner::new().size(16.0).build(k),
                    doing,
                    format!("{} stays where it is.", import.name),
                    Some(bar),
                )
                .live_region(rune::LiveRegion::Off),
            );
            let stop = action_button(p, "stop-import", None, "Stop importing", false, !import.stopping).on_press_tx(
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
                None,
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
    let shown = s.import_in_sight();
    let (line, tint, label) = match (&import.failed, import.stopping) {
        (Some(_), _) => ("Couldn’t import it".to_string(), p.amber, format!("Couldn’t import {}", import.name)),
        (None, true) => ("Stopping…".to_string(), p.secondary, format!("Stopping the import of {}", import.name)),
        (None, false) => (
            format!("Importing… {}%", (import.progress * 100.0).floor() as u32),
            p.secondary,
            format!("Importing {}", import.name),
        ),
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
    el().key("import-row")
        .role("button")
        .label(label)
        .focusable(true)
        .keyboard_focus_only()
        .w_full()
        .child(card)
        .on_press_tx(|s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.show_import();
        })
}

/// Over the whole window while a recording is dragged in: the window steps back behind a
/// scrim so the accent outline is what reads.
pub fn drop_layer(p: &Pal) -> El {
    el().key("drop-layer")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(p.chrome.alpha(0.82))
        .padding(8.0)
        .inert()
        .transition(rune::Transition::opacity().springs(rune::tok::motion::pair::SNAP))
        .child(
            el().w_full().h_full().radius(14.0).fill(p.accent.alpha(0.05)).border(2.0, p.accent).center().child(
                row()
                    .h(44.0)
                    .px(18.0)
                    .gap(10.0)
                    .radius(22.0)
                    .center_y()
                    .fill(p.elevated)
                    .border(1.0, p.line)
                    .shadow(4.0, 14.0, shade(if p.dark { 0.4 } else { 0.1 }))
                    .child(icon(&I::IMPORT, 15.0).color(p.accent))
                    .child(text("Drop to import").font(ui(13.0, SEMIBOLD)).color(p.text).single_line()),
            ),
        )
}
