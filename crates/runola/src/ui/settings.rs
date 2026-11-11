//! The settings sheet: the two services Runola talks to, and what each one is sent.

use rune::{El, ScrollSpec, TextEdit, Tx, col, el, icon, row, text};
use rune_kit::{Kit, TextInput};

use crate::app::{App, SettingsDraft};
use crate::ui::components::{Chrome, ChromeButton, action_button};
use crate::ui::icons as I;
use crate::ui::theme::{MEDIUM, Pal, SEMIBOLD, serif, shade, ui};

/// The scrim and the sheet, as layers over the window.
pub fn sheet(s: &App, p: &Pal, k: &Kit, draft: &SettingsDraft) -> Vec<El> {
    let soniox_env = std::env::var_os("SONIOX_API_KEY").is_some_and(|v| !v.is_empty());
    let notes_env = ["RUNOLA_NOTES_API_KEY", "OPENCODE_API_KEY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty()));
    let from_env = "A key set in the environment is being used instead of this one.";

    // The microphone is yours to choose. Everyone else needs no choosing: they come from
    // whatever the computer plays.
    let chosen = match &draft.microphone {
        None => "System default".to_string(),
        Some(id) => draft
            .microphones
            .iter()
            .find(|(known, _)| known == id)
            .map_or_else(|| "A microphone that isn’t connected".to_string(), |(_, name)| name.clone()),
    };
    let picker = row()
        .key("microphone")
        .role("button")
        .label(format!("Microphone: {chosen}"))
        .w_full()
        .h(32.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(7.0)
        .fill(p.paper)
        .border(1.0, p.line)
        .hover(p.hover)
        .press(p.hover)
        .child(icon(&I::MIC, 13.0).color(p.secondary))
        .child(text(chosen).font(ui(13.0, 400.0)).color(p.text).single_line().truncate().grow(1.0).shrink().min_w(0.0))
        .child(icon(&I::CHEVRON_UP_DOWN, 11.0).color(p.tertiary))
        .on_press_tx(crate::ui::actions::pick_microphone);
    let system_audio = if cfg!(target_os = "macos") {
        "You are recorded from this microphone. Everyone else is recorded from what the Mac plays, which needs macOS 14.6 or later and your permission the first time."
    } else {
        "You are recorded from this microphone. Everyone else is recorded from what the computer plays, whichever output that is."
    };
    let recording = section(p, "Recording", system_audio, vec![picker]);

    let engine = |key: &str, title: &str, local: bool| {
        ChromeButton::new(key, title).style(Chrome::Text).on(draft.local == local).build(p).on_press(
            move |s: &mut App| {
                if let Some(draft) = &mut s.settings {
                    draft.local = local;
                }
            },
        )
    };
    let choice = row().key("engine").gap(2.0).child(engine("engine-soniox", "Soniox", false)).child(engine(
        "engine-local",
        "On this machine",
        true,
    ));
    let transcription = if draft.local {
        section(
            p,
            "Transcription",
            "Recordings never leave this computer. The first meeting downloads about 880 MB of models. It tells at most four voices apart, and on a slow computer a long meeting takes a few minutes.",
            vec![choice],
        )
    } else {
        section(
            p,
            "Transcription",
            "Recordings are uploaded to Soniox to be transcribed, then deleted there. Nothing is uploaded until a call ends.",
            vec![
                choice,
                field(
                    p,
                    k,
                    Field {
                        label: "Soniox API key",
                        key: "soniox-key",
                        secret: true,
                        note: soniox_env.then_some(from_env),
                    },
                    &draft.soniox_key,
                    |s| &mut s.soniox_key,
                ),
            ],
        )
    };
    let notes = section(
        p,
        "Notes",
        "Only your notes and the transcript are sent, never audio. Any OpenAI-compatible endpoint works, including one on this machine.",
        vec![
            field(
                p,
                k,
                Field { label: "Endpoint", key: "notes-url", secret: false, note: None },
                &draft.notes_url,
                |s| &mut s.notes_url,
            ),
            field(
                p,
                k,
                Field { label: "Model", key: "notes-model", secret: false, note: None },
                &draft.notes_model,
                |s| &mut s.notes_model,
            ),
            field(
                p,
                k,
                Field { label: "API key", key: "notes-key", secret: true, note: notes_env.then_some(from_env) },
                &draft.notes_key,
                |s| &mut s.notes_key,
            ),
        ],
    );
    let mut footer = row().w_full().pt(18.0).gap(12.0).center_y();
    footer =
        match (&draft.problem, &s.engine) {
            (Some(problem), _) => footer
                .child(text(problem.clone()).font(ui(12.0, 400.0)).color(p.red).wrap().grow(1.0).shrink().min_w(0.0)),
            (None, None) => footer
                .child(text("This is a preview: nothing is saved.").font(ui(12.0, 400.0)).color(p.tertiary).grow(1.0)),
            (None, Some(_)) => footer.child(el().grow(1.0)),
        };
    footer = footer.child(
        action_button(p, "settings-done", None, "Done", true, true).on_press_tx(crate::ui::actions::close_settings),
    );

    let body = col()
        .key("settings")
        .role("dialog")
        .label("Settings")
        .w(480.0)
        // Shrinks to fit the window; the sections scroll inside.
        .shrink()
        .min_h(0.0)
        .padding(24.0)
        .radius(12.0)
        .fill(p.elevated)
        .border(1.0, p.line)
        .shadow(12.0, 40.0, shade(if p.dark { 0.5 } else { 0.18 }))
        .child(
            row()
                .w_full()
                .pb(18.0)
                .center_y()
                .child(text("Settings").font(serif(22.0, SEMIBOLD)).color(p.text))
                .child(el().grow(1.0))
                .child(
                    ChromeButton::new("close-settings", "Close")
                        .icon(&I::CLOSE, 13.0)
                        .build(p)
                        .on_press_tx(crate::ui::actions::close_settings),
                ),
        )
        .child(
            col()
                .key("settings-sections")
                .w_full()
                .shrink()
                .min_h(0.0)
                .gap(22.0)
                .child(recording)
                .child(transcription)
                .child(notes)
                .scroll(ScrollSpec { stick_bottom: false }),
        )
        .child(footer)
        .modal_tx(true, |s: &mut App, tx: &mut Tx| crate::ui::actions::close_settings(s, tx));
    vec![
        el().key("settings-scrim").absolute(0.0, 0.0).w_full().h_full().fill(shade(0.25)).a11y_hidden(),
        col().key("settings-layer").absolute(0.0, 0.0).w_full().h_full().padding(16.0).center().child(body),
    ]
}

fn section(p: &Pal, title: &str, about: &str, fields: Vec<El>) -> El {
    let mut c = col()
        .w_full()
        .gap(10.0)
        .child(text(title.to_uppercase()).font(ui(10.5, SEMIBOLD).tracking(0.6)).color(p.tertiary))
        .child(text(about.to_string()).font(ui(12.5, 400.0)).color(p.secondary).wrap());
    for f in fields {
        c = c.child(f);
    }
    c
}

/// A labelled field in the sheet.
struct Field<'a> {
    label: &'a str,
    key: &'a str,
    /// Masked, as a key should be.
    secret: bool,
    /// A caution shown under it.
    note: Option<&'a str>,
}

fn field(
    p: &Pal,
    k: &Kit,
    f: Field<'_>,
    edit: &TextEdit,
    get: impl Fn(&mut SettingsDraft) -> &mut TextEdit + 'static,
) -> El {
    let mut input = TextInput::new(edit)
        .width(None)
        .label(f.label)
        .on_edit(move |s: &mut App| get(s.settings.as_mut().expect("the settings sheet is open")));
    if f.secret {
        input = input.secure();
    }
    let mut c = col()
        .key(f.key.to_string())
        .w_full()
        .gap(5.0)
        .child(text(f.label.to_string()).font(ui(12.0, MEDIUM)).color(p.text))
        .child(input.build(k));
    if let Some(note) = f.note {
        c = c.child(text(note.to_string()).font(ui(11.5, 400.0)).color(p.amber).wrap());
    }
    c
}
