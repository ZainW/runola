//! A question that must be answered before something goes ahead, as a layer over the window:
//! the same scrim and surface as the other sheets, and the keyboard stays inside it. Cancel has
//! the focus, so Enter alone never does the thing asked about.

use std::rc::Rc;

use rune::{El, Tx, col, el, row, text};

use crate::app::App;
use crate::ui::components::{action_button, destructive_button};
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{Pal, SEMIBOLD, shade, ui};

/// What saying yes does.
pub type Then = Rc<dyn Fn(&mut App, &mut Tx)>;

/// What is being asked, and what saying yes does.
#[derive(Clone)]
pub struct Confirm {
    pub title: String,
    pub body: String,
    /// The words on the button that goes ahead.
    pub button: String,
    pub then: Then,
    copy: Option<Then>,
}

impl Confirm {
    pub fn new(
        title: impl Into<String>,
        body: impl Into<String>,
        button: impl Into<String>,
        then: impl Fn(&mut App, &mut Tx) + 'static,
    ) -> Self {
        Confirm { title: title.into(), body: body.into(), button: button.into(), then: Rc::new(then), copy: None }
    }

    pub fn with_copy(mut self, copy: impl Fn(&mut App, &mut Tx) + 'static) -> Self {
        self.copy = Some(Rc::new(copy));
        self
    }
}

/// Puts the question away, doing nothing.
pub fn cancel(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.confirm = None;
}

/// Goes ahead with what was asked.
fn accept(s: &mut App, tx: &mut Tx) {
    tx.instant();
    if let Some(confirm) = s.confirm.take() {
        (confirm.then)(s, tx);
    }
}

/// The scrim and a card over the window with `body` in it, the keyboard kept inside; `close`
/// is what Escape and a click outside do.
pub fn modal(p: &Pal, key: &str, label: &str, body: El, close: fn(&mut App, &mut Tx)) -> Vec<El> {
    let card = col()
        .key(key.to_string())
        .role("alertdialog")
        .label(label.to_string())
        .w_full()
        .max_w(460.0)
        .shrink()
        .min_h(0.0)
        .padding(24.0)
        .gap(14.0)
        .radius(12.0)
        .fill(p.elevated)
        .border(1.0, p.line)
        .shadow(12.0, 40.0, shade(if p.dark { 0.5 } else { 0.18 }))
        .child(body)
        .modal_tx(false, close);
    vec![
        el().key(format!("{key}-scrim")).absolute(0.0, 0.0).w_full().h_full().fill(shade(0.25)).a11y_hidden(),
        col().key(format!("{key}-layer")).absolute(0.0, 0.0).w_full().h_full().padding(16.0).center().child(card),
    ]
}

/// The scrim and the question, as layers over the window.
pub fn layers(p: &Pal, confirm: &Confirm) -> Vec<El> {
    let buttons = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .children(confirm.copy.clone().map(|copy| {
            action_button(p, "confirm-copy-notes", None, "Copy notes", false, true)
                .on_press(move |s: &mut App, tx: &mut Tx| copy(s, tx))
        }))
        .child(el().grow(1.0))
        .child(action_button(p, "confirm-cancel", None, "Cancel", false, true).autofocus().on_press(cancel))
        .child(destructive_button(p, "confirm-accept", &confirm.button).on_press(accept));
    let body = col()
        .w_full()
        .gap(14.0)
        .child(text(confirm.title.clone()).font(ui(15.0, SEMIBOLD)).color(p.text).wrap())
        .child(text(confirm.body.clone()).font(ui(12.5, 400.0).lines(1.5)).color(p.secondary).wrap())
        .child(buttons);
    modal(p, "confirm", &confirm.title, body, cancel)
}

/// "A, B and C": titles for a sentence.
pub fn list(titles: &[String]) -> String {
    match titles {
        [] => String::new(),
        [one] => format!("“{one}”"),
        [rest @ .., last] => {
            format!("{} and “{last}”", rest.iter().map(|t| format!("“{t}”")).collect::<Vec<_>>().join(", "))
        }
    }
}
