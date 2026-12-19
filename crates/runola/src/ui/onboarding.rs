//! The first-run walkthrough: what Runola does, where meetings are kept, where they are
//! transcribed and with what, then who writes the notes, a plan you already pay for first. It
//! saves only when finished; skipping it keeps the defaults. Settings → Transcription opens it
//! again.

use rune::{El, PopupItem, PopupMenu, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::ScrollBar as _;
use rune_kit::{Kit, TextInput};
use runola_core::config::{Config, LocalModel, NotesProvider, SttEngine, language_choices, language_name};
use runola_core::notes::plans::{self, Plan};

use crate::app::{App, NotesPick, Onboarding, WalkNotes, WalkStep};
use crate::ui::components::{Chrome, ChromeButton, action_button, keys};
use crate::ui::icons as I;
use crate::ui::theme::{MEDIUM, Pal, SEMIBOLD, mono, serif, shade, ui};

/// How tall the walkthrough's sheet stands on its shorter steps.
const SHEET_HEIGHT: f32 = 588.0;
const SHEET_PADDING: f32 = 28.0;
const SHEET_GAP: f32 = 24.0;

/// The scrim and the walkthrough, as layers over the window.
pub fn sheet(p: &Pal, k: &Kit, walk: &Onboarding) -> Vec<El> {
    let (title, about, body): (&str, String, Vec<El>) = match walk.step {
        WalkStep::Welcome => (
            "Welcome to Runola",
            "Runola records your calls and writes them up. While a meeting runs you jot down what matters; when it ends, Runola transcribes it, tells the voices apart, and turns your jottings into full notes.".into(),
            vec![
                point(p, &I::MIC, "You are recorded from your microphone, everyone else from what the computer plays."),
                point(p, &I::FOLDER, "Each meeting is a plain folder: your notes, the transcript, the written-up notes and the audio."),
                point(p, &I::GEAR, "A few choices and you’re set. Everything here can be changed later in Settings."),
            ],
        ),
        WalkStep::Folder => {
            let mut body = vec![crate::ui::settings::folder_picker(p, "onboard-library", &walk.library, |s, tx| {
                crate::ui::settings::choose_library(s, tx, walk_folder)
            })];
            match walk.default_library.clone().filter(|dir| *dir != walk.library) {
                Some(default) => body.push(
                    row().w_full().child(
                        ChromeButton::new("onboard-library-default", "Use the default folder")
                            .style(Chrome::Text)
                            .build(p)
                            .on_press(move |s: &mut App, tx: &mut Tx| {
                                tx.instant();
                                if let Some(walk) = &mut s.onboarding {
                                    walk.library = default.clone();
                                    walk.problem = None;
                                }
                            }),
                    ),
                ),
                None => body.push(note(p, "Pick a folder that already holds other files and Runola makes its own folder inside it.")),
            }
            (
                "Where should meetings be kept?",
                "Every meeting gets its own folder in here. Any folder works, including one you back up or sync.".into(),
                body,
            )
        }
        WalkStep::Where => (
            "Where should meetings be transcribed?",
            "Transcription turns the recording into text and works out who said what. The notes are written from that text afterwards.".into(),
            vec![
                choice(
                    p,
                    "onboard-local",
                    "On this computer",
                    Some("Recommended"),
                    "Recordings never leave it, and it costs nothing. A model downloads once. A long meeting takes a few minutes to write up, and up to four voices are told apart.",
                    None,
                    walk.local,
                    |w| w.local = true,
                ),
                choice(
                    p,
                    "onboard-soniox",
                    "In the cloud, with Soniox",
                    None,
                    "Faster, tells more voices apart, and knows more languages. Needs a Soniox account and API key, and Soniox charges by the hour of audio. Recordings are uploaded when a call ends and deleted once transcribed.",
                    None,
                    !walk.local,
                    |w| w.local = false,
                ),
            ],
        ),
        WalkStep::Details if walk.local => {
            let mut body: Vec<El> = LocalModel::ALL
                .iter()
                .map(|&model| {
                    choice(
                        p,
                        &format!("onboard-model-{model:?}"),
                        model.name(),
                        (model == LocalModel::default()).then_some("Recommended"),
                        model.about(),
                        Some(format!("Downloads about {} the first time", model.download_size())),
                        walk.model == model,
                        move |w| w.model = model,
                    )
                })
                .collect();
            if walk.model.takes_language() {
                body.push(language(p, &walk.language));
            }
            (
                "Which model?",
                "All three run on this computer, and you can switch between them in Settings whenever you like.".into(),
                body,
            )
        }
        WalkStep::Details => {
            let input = TextInput::new(&walk.soniox_key)
                .width(None)
                .label("Soniox API key")
                .secure()
                .on_submit(next)
                .on_edit(|s: &mut App| &mut s.onboarding.as_mut().expect("the walkthrough is open").soniox_key);
            (
                "Your Soniox key",
                "Create a key in the Soniox console (console.soniox.com) and paste it here. It is kept in your system’s keyring.".into(),
                vec![
                    col()
                        .key("onboard-soniox-key")
                        .w_full()
                        .gap(5.0)
                        .child(text("Soniox API key").font(ui(12.0, MEDIUM)).color(p.text))
                        .child(input.build(k)),
                    note(p, "No key yet? Leave it empty. Meetings are transcribed on this computer until you add one in Settings → Transcription."),
                ],
            )
        }
        WalkStep::Notes => (
            "Who should write your notes?",
            "After each call a language model turns your jottings and the transcript into notes. If you already pay for ChatGPT, Claude, Cursor or Copilot, Runola can use that plan. Only text is sent, never audio.".into(),
            notes_step(p, &walk.notes),
        ),
        WalkStep::Ready => {
            let soniox = !walk.local && !walk.soniox_key.text.trim().is_empty();
            let told = walk.model.takes_language() && walk.language != runola_core::config::AUTO_LANGUAGE;
            let transcription = match (soniox, told) {
                (true, _) => "In the cloud, with Soniox.".to_string(),
                (false, true) => {
                    format!("On this computer, with {}, in {}.", walk.model.name(), language_name(&walk.language))
                }
                (false, false) => format!("On this computer, with {}.", walk.model.name()),
            };
            let size = if soniox { None } else { Some(walk.model.download_size()) };
            let mut transcription = transcription;
            if let Some(size) = size {
                transcription.push_str(&format!(" The first meeting downloads about {size}."));
            }
            let folder = crate::ui::settings::tilde(&walk.library);
            (
                "You’re set",
                format!("Start a meeting with New meeting, or {}. Runola can also offer to record when a call starts.", keys("⌘N")),
                vec![
                    summary(p, "Meetings", &format!("Kept in {folder}.")),
                    summary(p, "Transcription", &transcription),
                    summary(p, "Notes", &notes_summary(&walk.notes)),
                    note(p, "You can walk through this again from Settings → Transcription."),
                ],
            )
        }
    };

    let at = walk.step.index();
    let mut dots = row().gap(5.0).center_y().a11y_hidden();
    for i in 0..WalkStep::ALL.len() {
        dots = dots.child(el().size(6.0, 6.0).radius(3.0).fill(if i <= at { p.accent } else { p.line }));
    }
    let progress = row()
        .gap(10.0)
        .center_y()
        .child(dots)
        .child(text(format!("{} of {}", at + 1, WalkStep::ALL.len())).font(mono(11.0, 400.0)).color(p.secondary));

    let mut content = col().key(format!("onboard-step-{:?}", walk.step)).w_full().gap(16.0).child(
        col()
            .w_full()
            .gap(8.0)
            .child(text(title.to_string()).font(serif(24.0, SEMIBOLD)).color(p.text).wrap())
            .child(text(about).font(ui(13.0, 400.0)).color(p.secondary).wrap()),
    );
    let mut list = col().w_full().gap(10.0);
    for part in body {
        list = list.child(part);
    }
    content = content.child(list);
    // In a short window the step scrolls and the buttons stay put.
    let content = content.shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).scroll_bar(k);

    let mut footer = row().w_full().gap(8.0).center_y();
    footer = match walk.step {
        WalkStep::Welcome => {
            footer.child(ChromeButton::new("onboard-skip", "Skip for now").style(Chrome::Text).build(p).on_press(skip))
        }
        _ => footer.child(ChromeButton::new("onboard-back", "Back").style(Chrome::Text).build(p).on_press(back)),
    };
    footer = match &walk.problem {
        Some(problem) => {
            footer.child(text(problem.clone()).font(ui(12.0, 400.0)).color(p.red).wrap().grow(1.0).shrink().min_w(0.0))
        }
        None => footer.child(el().grow(1.0)),
    };
    footer = match walk.step {
        WalkStep::Welcome => {
            footer.child(action_button(p, "onboard-next", None, "Get started", true, true).autofocus().on_press(next))
        }
        WalkStep::Ready => {
            footer.child(action_button(p, "onboard-next", None, "Start using Runola", true, true).on_press(finish))
        }
        _ => footer.child(action_button(p, "onboard-next", None, "Continue", true, true).on_press(next)),
    };

    // The step keeps its own height, so a tall one grows the sheet; what is left over goes above
    // the buttons.
    let step = col()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .child(progress.mb(SHEET_GAP))
        .child(content)
        .child(el().grow(1.0))
        .child(footer.mt(SHEET_GAP));
    let body = row()
        .key("onboarding")
        .role("dialog")
        .label("Set up Runola")
        .w(560.0)
        .shrink()
        .min_h(0.0)
        .padding(SHEET_PADDING)
        .radius(12.0)
        .fill(p.elevated)
        .border(1.0, p.line)
        .shadow(12.0, 40.0, shade(if p.dark { 0.5 } else { 0.18 }))
        // Holds a short step's sheet open to the usual height, so Continue keeps its place; a step
        // with more to show grows past it, and a short window can still squeeze it.
        .child(el().h(SHEET_HEIGHT - 2.0 * SHEET_PADDING).shrink().min_h(0.0))
        .child(step)
        // A stray click outside shouldn't end the walkthrough for good; Escape and Skip still do.
        .modal_tx(false, |s: &mut App, tx: &mut Tx| skip(s, tx));
    vec![
        el().key("onboarding-scrim")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .fill(shade(0.25))
            .a11y_hidden()
            .transition(rune::Transition::opacity().springs(rune::tok::motion::pair::SNAP)),
        col()
            .key("onboarding-layer")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .padding(16.0)
            .center()
            .child(body)
            .transition(rune::Transition::scale(0.97).springs(rune::tok::motion::pair::SNAP)),
    ]
}

/// One line of the welcome, with its icon.
fn point(p: &Pal, glyph: &'static rune::Icon, words: &str) -> El {
    row()
        .w_full()
        .gap(12.0)
        .child(el().size(28.0, 28.0).radius(7.0).fill(p.hover).center().child(icon(glyph, 14.0).color(p.secondary)))
        .child(text(words.to_string()).font(ui(13.0, 400.0)).color(p.text).wrap().grow(1.0).shrink().min_w(0.0).pt(5.0))
}

/// One of a set of choices, as a card with a radio mark: what it is, what choosing it means.
#[allow(clippy::too_many_arguments)]
fn choice(
    p: &Pal,
    key: &str,
    title: &str,
    badge: Option<&str>,
    about: &str,
    meta: Option<String>,
    chosen: bool,
    pick: impl Fn(&mut Onboarding) + 'static,
) -> El {
    let mut mark = el()
        .size(16.0, 16.0)
        .radius(8.0)
        .border(if chosen { 5.0 } else { 1.5 }, if chosen { p.accent } else { p.strong_line });
    if chosen {
        mark = mark.fill(p.paper);
    }
    let mut heading =
        row().gap(8.0).center_y().child(text(title.to_string()).font(ui(13.0, SEMIBOLD)).color(p.text).single_line());
    if let Some(badge) = badge {
        heading = heading.child(
            el().h(20.0)
                .px(7.0)
                .radius(5.0)
                .fill(p.accent.alpha(0.12))
                .center()
                .child(text(badge.to_string()).font(ui(11.0, MEDIUM)).color(p.accent_ink).single_line()),
        );
    }
    let mut words = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(5.0)
        .child(heading)
        .child(text(about.to_string()).font(ui(12.5, 400.0)).color(p.secondary).wrap());
    if let Some(meta) = meta {
        words = words.child(text(meta).font(mono(11.0, 400.0)).color(p.secondary).single_line());
    }
    let card = row()
        .key(key.to_string())
        .role("radio")
        .label(title.to_string())
        .focusable(true)
        .keyboard_focus_only()
        .checked(chosen)
        .w_full()
        .padding(14.0)
        .gap(12.0)
        .radius(10.0)
        .fill(if chosen { p.paper } else { p.elevated })
        .border(1.0, if chosen { p.accent } else { p.line })
        .child(el().pt(1.0).child(mark))
        .child(words);
    // The chosen card keeps its fill under the pointer, as the current Settings page does.
    let card = if chosen { card } else { card.hover(p.hover).press(p.hover) };
    card.on_press(move |s: &mut App, tx: &mut Tx| {
        tx.instant();
        if let Some(walk) = &mut s.onboarding {
            pick(walk);
        }
    })
}

fn walk_folder(s: &mut App) -> Option<(&mut std::path::PathBuf, &mut Option<String>)> {
    s.onboarding.as_mut().map(|w| (&mut w.library, &mut w.problem))
}

/// The language picker, for a model that must be told.
fn language(p: &Pal, code: &str) -> El {
    col()
        .w_full()
        .gap(5.0)
        .pt(4.0)
        .child(text("Language").font(ui(12.0, MEDIUM)).color(p.text))
        .child(crate::ui::settings::picker(
            p,
            "onboard-language",
            "Language",
            language_name(code).to_string(),
            None,
            pick_language,
        ))
        .child(note(p, LANGUAGE_NOTE))
}

// MARK: Notes

/// The choices for who writes the notes: the plans whose apps are here, then what runs here,
/// then later; the model for the one chosen; and how to add a plan whose app isn't here.
fn notes_step(p: &Pal, notes: &WalkNotes) -> Vec<El> {
    let Some(found) = &notes.found else {
        return vec![
            note(p, "Looking for the apps of ChatGPT, Claude, Cursor and Copilot on this computer…"),
            later_card(p, notes),
        ];
    };
    let mut body = Vec::new();
    // The one chosen for you when nothing was, so it is the one recommended.
    let best =
        found.plans.iter().find(|f| f.signed_in == Some(true)).or_else(|| found.plans.iter().find(|f| f.usable()));
    for app in &found.plans {
        let plan = app.plan;
        let chosen = notes.pick == NotesPick::Plan(plan);
        let meta = match app.signed_in {
            Some(true) => format!("Through {} · signed in", plan.app()),
            Some(false) => format!("Through {} · not signed in yet", plan.app()),
            None => format!("Through {}", plan.app()),
        };
        let about = match app.signed_in {
            Some(false) => format!(
                "{} is installed but not signed in. Run `{}` in a terminal, then Look again.",
                plan.app(),
                plan.sign_in()
            ),
            _ => format!(
                "Writes with your {} plan, so there is nothing more to pay. It counts toward your plan’s usage.",
                plan.name()
            ),
        };
        let recommended = best.is_some_and(|b| b.plan == plan);
        let first = app.recommended().map(|m| m.id.clone()).unwrap_or_default();
        body.push(choice(
            p,
            &format!("onboard-notes-{}", plan.id()),
            &format!("Your {} plan", plan.name()),
            recommended.then_some("Recommended"),
            &about,
            Some(meta),
            chosen,
            move |w| {
                if w.notes.pick != NotesPick::Plan(plan) {
                    w.notes.model = first.clone();
                }
                w.notes.pick = NotesPick::Plan(plan);
                w.notes.picked = true;
            },
        ));
        if chosen {
            body.push(plan_model(p, notes, app));
        }
    }
    if let Ok((_, catalog)) = &found.opencode {
        let model = catalog.default.as_ref().map(|m| format!("Its default model now: {}", m.name));
        body.push(choice(
            p,
            "onboard-notes-opencode",
            "OpenCode on this computer",
            None,
            "Writes with a model OpenCode is signed in to. Keep OpenCode open when a meeting ends.",
            model,
            notes.pick == NotesPick::OpenCode,
            |w| {
                w.notes.pick = NotesPick::OpenCode;
                w.notes.picked = true;
            },
        ));
    }
    for server in found.servers.iter().filter(|s| !s.models.is_empty()) {
        let preset = server.preset;
        let first = server.models[0].id.clone();
        let chosen = notes.pick == NotesPick::Server(preset);
        body.push(choice(
            p,
            &format!("onboard-notes-{preset:?}"),
            &format!("{}, on this computer", preset.name()),
            None,
            "Nothing leaves this computer. Notes are only as good as the model, and a long meeting takes a capable machine.",
            Some(format!("{} models", server.models.len())),
            chosen,
            move |w| {
                if w.notes.pick != NotesPick::Server(preset) {
                    w.notes.model = first.clone();
                }
                w.notes.pick = NotesPick::Server(preset);
                w.notes.picked = true;
            },
        ));
        if chosen {
            let value = notes.model.clone();
            body.push(
                col()
                    .w_full()
                    .gap(5.0)
                    .pl(28.0)
                    .child(text("Model").font(ui(12.0, MEDIUM)).color(p.text))
                    .child(crate::ui::settings::picker(p, "onboard-notes-model", "Model", value, None, pick_model)),
            );
        }
    }
    body.push(later_card(p, notes));
    let missing: Vec<Plan> = Plan::ALL.into_iter().filter(|plan| found.plan(*plan).is_none()).collect();
    if !missing.is_empty() {
        body.push(add_a_plan(p, &missing, notes.looking.is_some()));
    } else if found.plans.iter().any(|f| f.signed_in == Some(false)) {
        body.push(row().w_full().child(look_again(notes.looking.is_some()).build(p).on_press(look)));
    }
    body
}

fn later_card(p: &Pal, notes: &WalkNotes) -> El {
    choice(
        p,
        "onboard-notes-later",
        "Decide later",
        None,
        "Choose in Settings → Notes, where an API key works too. Meetings are still recorded and transcribed until then.",
        None,
        notes.pick == NotesPick::Later,
        |w| {
            w.notes.pick = NotesPick::Later;
            w.notes.picked = true;
        },
    )
}

/// The model for the chosen plan, the recommended one marked, and a way to try it.
fn plan_model(p: &Pal, notes: &WalkNotes, app: &plans::Found) -> El {
    let chosen = app.model(&notes.model);
    let value = app.label(&notes.model);
    let mut c = col()
        .w_full()
        .gap(5.0)
        .pl(28.0)
        .child(text("Model").font(ui(12.0, MEDIUM)).color(p.text))
        .child(crate::ui::settings::picker(p, "onboard-notes-model", "Model", value, None, pick_model));
    if let Some(about) = chosen.map(|m| m.about.as_str()).filter(|a| !a.is_empty()) {
        c = c.child(note(p, about));
    }
    if app.plan == Plan::Copilot {
        c = c
            .child(note(p, "Copilot lists every model it knows; your plan may not offer them all. Try it to be sure."));
    }
    let status = match (&notes.trying, &notes.trial) {
        (Some((pick, model, _)), _) if *pick == notes.pick && *model == notes.model => {
            Some((format!("Asking {}…", app.plan.app()), p.secondary))
        }
        (_, Some((pick, model, result))) if *pick == notes.pick && *model == notes.model => Some(match result {
            Ok(()) => ("It works. Your notes will be written this way.".to_string(), p.green),
            Err(why) => (why.clone(), p.red),
        }),
        _ => None,
    };
    let mut trial = row()
        .w_full()
        .gap(10.0)
        .center_y()
        .pt(2.0)
        .child(ChromeButton::new("onboard-notes-try", "Try it").style(Chrome::Text).build(p).on_press(try_it));
    if let Some((words, color)) = status {
        trial = trial.child(text(words).font(ui(12.0, 400.0)).color(color).wrap().grow(1.0).shrink().min_w(0.0));
    }
    c.child(trial)
}

/// How to use a plan whose app isn't here: install it, sign in, look again.
fn add_a_plan(p: &Pal, missing: &[Plan], looking: bool) -> El {
    let names: Vec<&str> = missing.iter().map(|plan| plan.name()).collect();
    let mut c = col()
        .key("onboard-notes-add")
        .w_full()
        .gap(8.0)
        .padding(14.0)
        .radius(10.0)
        .border(1.0, p.line)
        .child(text(format!("Have a {} plan?", or_list(&names))).font(ui(12.5, MEDIUM)).color(p.text))
        .child(note(p, "Install its free app in a terminal and sign in with your plan, then Look again."));
    for plan in missing {
        c = c.child(
            row()
                .w_full()
                .gap(12.0)
                .child(text(plan.name()).font(ui(12.0, MEDIUM)).color(p.secondary).w(96.0).single_line())
                .child(
                    text(format!("{}\n{}", plan.install(), plan.sign_in()))
                        .font(mono(11.0, 400.0))
                        .color(p.secondary)
                        .wrap()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .selectable(true),
                ),
        );
    }
    c.child(row().w_full().pt(2.0).child(look_again(looking).build(p).on_press(look)))
}

fn look_again(looking: bool) -> ChromeButton {
    ChromeButton::new("onboard-notes-look", if looking { "Looking…" } else { "Look again" }).style(Chrome::Text)
}

/// "A, B or C".
fn or_list(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

/// What the Ready step says about the notes.
fn notes_summary(notes: &WalkNotes) -> String {
    let found = notes.found.as_ref();
    match notes.pick {
        NotesPick::Plan(plan) => {
            let model = found
                .and_then(|f| f.plan(plan))
                .and_then(|app| app.model(&notes.model))
                .map_or_else(|| notes.model.clone(), |m| m.name.clone());
            let with = if model.is_empty() { String::new() } else { format!(", with {model}") };
            format!("Written with your {} plan through {}{with}.", plan.name(), plan.app())
        }
        NotesPick::OpenCode => "Written by the OpenCode on this computer, with its default model.".into(),
        NotesPick::Server(preset) => format!("Written on this computer by {}, with {}.", preset.name(), notes.model),
        NotesPick::Later => "Choose who writes them in Settings → Notes.".into(),
    }
}

/// The models of the chosen plan or model server, the recommended one first and marked.
fn pick_model(s: &mut App, tx: &mut Tx) {
    let Some(walk) = &s.onboarding else { return };
    let notes = &walk.notes;
    let Some(found) = &notes.found else { return };
    let items: Vec<PopupItem> = match notes.pick {
        NotesPick::Plan(plan) => {
            let Some(app) = found.plan(plan) else { return };
            app.models
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    let name = if m.id.is_empty() { format!("{}’s default", plan.app()) } else { m.name.clone() };
                    let title = if i == 0 { format!("{name} (recommended)") } else { name };
                    PopupItem::new(model_item(&m.id), title).checked(m.id == notes.model)
                })
                .collect()
        }
        NotesPick::Server(preset) => {
            let Some(server) = found.server(preset) else { return };
            server
                .models
                .iter()
                .map(|m| PopupItem::new(model_item(&m.id), m.id.clone()).checked(m.id == notes.model))
                .collect()
        }
        _ => return,
    };
    tx.popup_menu(PopupMenu::new().items(items), "onboard-notes-model", |s: &mut App, picked, _| {
        if let (Some(picked), Some(walk)) = (picked, &mut s.onboarding) {
            walk.notes.model = if picked == DEFAULT_MODEL { String::new() } else { picked.to_string() };
            walk.notes.picked = true;
        }
    });
}

/// A menu item's id may not be empty: the app's own default has this one.
const DEFAULT_MODEL: &str = "runola:default";

fn model_item(id: &str) -> String {
    if id.is_empty() { DEFAULT_MODEL.to_string() } else { id.to_string() }
}

/// Asks the chosen plan's app for a word, to see that it is signed in and offers the model.
fn try_it(s: &mut App, tx: &mut Tx) {
    let Some(walk) = &mut s.onboarding else { return };
    let notes = &mut walk.notes;
    let NotesPick::Plan(plan) = notes.pick else { return };
    let Some(app) = notes.found.as_ref().and_then(|f| f.plan(plan)).cloned() else { return };
    if notes.trying.is_some() {
        return;
    }
    let model = notes.model.clone();
    let (sender, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let model = (!model.is_empty()).then_some(model.as_str());
        let _ = sender.send(plans::try_it(&app, model));
    });
    notes.trial = None;
    notes.trying = Some((notes.pick, notes.model.clone(), rx));
    tx.wake_after(std::time::Duration::from_millis(150));
}

/// Looks again for what can write notes, after an app was installed or signed in to.
fn look(s: &mut App, tx: &mut Tx) {
    let Some(walk) = &mut s.onboarding else { return };
    if walk.notes.looking.is_some() || s.engine.is_none() {
        return;
    }
    let (sender, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(runola_core::notes::discover());
    });
    walk.notes.looking = Some(rx);
    tx.wake_after(std::time::Duration::from_millis(150));
}

/// Lands what was being looked for, or tried, in the background. Says whether anything changed.
pub fn poll(s: &mut App, tx: &mut Tx) -> bool {
    use std::sync::mpsc::TryRecvError;
    let Some(walk) = &mut s.onboarding else { return false };
    let notes = &mut walk.notes;
    let mut changed = false;
    if let Some(looking) = &notes.looking {
        match looking.try_recv() {
            Ok(found) => {
                notes.land(found);
                changed = true;
            }
            Err(TryRecvError::Empty) => tx.wake_after(std::time::Duration::from_millis(150)),
            Err(TryRecvError::Disconnected) => {
                notes.looking = None;
                changed = true;
            }
        }
    }
    if let Some((pick, model, trying)) = &notes.trying {
        match trying.try_recv() {
            Ok(result) => {
                notes.trial = Some((*pick, model.clone(), result));
                notes.trying = None;
                changed = true;
            }
            Err(TryRecvError::Empty) => tx.wake_after(std::time::Duration::from_millis(150)),
            Err(TryRecvError::Disconnected) => {
                notes.trying = None;
                changed = true;
            }
        }
    }
    changed
}

/// Saves who writes the notes into `config`, as the walkthrough chose. Later leaves it alone.
fn save_notes(notes: &WalkNotes, config: &mut Config) {
    match notes.pick {
        NotesPick::Plan(plan) => {
            config.notes.provider = Some(NotesProvider::Plan);
            config.notes.plan = plan.id().to_string();
            config.notes.plan_model = notes.model.clone();
        }
        NotesPick::OpenCode => config.notes.provider = Some(NotesProvider::Opencode),
        NotesPick::Server(preset) => {
            config.notes.provider = Some(NotesProvider::Endpoint);
            config.notes.base_url = preset.base_url().to_string();
            config.notes.model = notes.model.clone();
        }
        NotesPick::Later => {}
    }
}

fn summary(p: &Pal, label: &str, words: &str) -> El {
    row()
        .w_full()
        .gap(16.0)
        .padding(14.0)
        .radius(10.0)
        .border(1.0, p.line)
        .child(text(label.to_string()).font(ui(12.5, MEDIUM)).color(p.text).w(96.0).single_line())
        .child(text(words.to_string()).font(ui(12.5, 400.0)).color(p.secondary).wrap().grow(1.0).shrink().min_w(0.0))
}

fn note(p: &Pal, words: &str) -> El {
    text(words.to_string()).font(ui(11.5, 400.0)).color(p.secondary).wrap()
}

/// What the language picker says under it, here and in Settings.
pub const LANGUAGE_NOTE: &str = "Cohere Transcribe finds the language by itself. Name it if every meeting is in one: that helps with short or noisy recordings.";

/// Offers finding the language, then the languages Cohere Transcribe takes. Used by Settings
/// too.
pub fn language_menu(chosen: &str) -> PopupMenu {
    PopupMenu::new().items(language_choices().map(|(code, name)| PopupItem::new(code, name).checked(code == chosen)))
}

fn pick_language(s: &mut App, tx: &mut Tx) {
    let Some(walk) = &s.onboarding else { return };
    tx.popup_menu(language_menu(&walk.language), "onboard-language", |s: &mut App, picked, _| {
        if let (Some(code), Some(walk)) = (picked, &mut s.onboarding) {
            walk.language = code.to_string();
        }
    });
}

fn next(s: &mut App, tx: &mut Tx) {
    tx.instant();
    if let Some(walk) = &mut s.onboarding {
        walk.step = WalkStep::ALL[(walk.step.index() + 1).min(WalkStep::ALL.len() - 1)];
        walk.problem = None;
    }
}

fn back(s: &mut App, tx: &mut Tx) {
    tx.instant();
    if let Some(walk) = &mut s.onboarding {
        walk.step = WalkStep::ALL[walk.step.index().saturating_sub(1)];
        walk.problem = None;
    }
}

/// Saves what was chosen, and that the walkthrough is done.
fn finish(s: &mut App, _: &mut Tx) {
    let Some(walk) = &mut s.onboarding else { return };
    if s.engine.is_some() {
        let (library, changed) = (walk.library.clone(), walk.library != walk.library_was);
        if let Err(why) = s.move_library(&library) {
            if let Some(walk) = &mut s.onboarding {
                walk.problem = Some(why);
            }
            return;
        }
        let Some(walk) = &mut s.onboarding else { return };
        let mut config = Config::load_file().unwrap_or_default();
        if changed {
            config.library = Some(library);
        }
        config.stt.engine = if walk.local { SttEngine::Local } else { SttEngine::Soniox };
        config.stt.local.model = walk.model;
        config.stt.local.language = walk.language.clone();
        if !walk.local && (!walk.loading_key || !walk.soniox_key.text.is_empty()) {
            config.stt.soniox.api_key = walk.soniox_key.text.trim().to_string();
        }
        save_notes(&walk.notes, &mut config);
        config.onboarded = true;
        if let Err(e) = config.save() {
            walk.problem = Some(format!("Couldn’t save: {e:#}"));
            return;
        }
    }
    s.transcribes_here = s.engine.is_some() && crate::engine::Engine::transcribes_here();
    s.models_here = s.engine.is_some() && crate::engine::Engine::local_models_present();
    s.onboarding = None;
}

/// Closes the walkthrough, keeping the settings as they are, and doesn't open it again.
pub fn skip(s: &mut App, _: &mut Tx) {
    if s.onboarding.is_none() {
        return;
    }
    if s.engine.is_some() {
        let saved = Config::load_file().and_then(|mut config| {
            config.onboarded = true;
            config.save()
        });
        if let Err(e) = saved {
            // It will show again next time; nothing else is lost.
            log::warn!("couldn't note that the walkthrough was skipped: {e:#}");
        }
    }
    s.onboarding = None;
}

/// Opens the walkthrough again, from Settings: saves the sheet first, as Done would.
pub fn again(s: &mut App, tx: &mut Tx) {
    crate::ui::actions::close_settings(s, tx);
    if s.settings.is_some() {
        // Saving failed; the sheet says why.
        return;
    }
    let config = match &s.engine {
        Some(_) => Config::load_file().unwrap_or_default(),
        None => Config::default(),
    };
    let walk = Onboarding::from(&config);
    let walk = if s.engine.is_some() { walk.looking() } else { walk };
    s.onboarding = Some(match &s.engine {
        Some(engine) => walk.kept_in(engine.library_root()),
        None => walk,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures;

    fn walk(config: &Config) -> WalkNotes {
        let mut walk = Onboarding::from(config);
        walk.notes.land(fixtures::walk_notes());
        walk.notes
    }

    #[test]
    fn a_late_keyring_reply_fills_a_blank_key_but_keeps_what_was_typed() {
        let mut saved = Config::default();
        saved.stt.soniox.api_key = "saved".into();
        saved.notes.api_key = "already chosen".into();
        for (typed, expected) in [("", "saved"), ("new", "new")] {
            let mut walk = Onboarding::from(&Config::default());
            walk.loading_key = true;
            walk.soniox_key.text = typed.into();
            walk.finish_loading(Some(saved.clone()));
            assert_eq!(walk.soniox_key.text, expected);
            assert!(walk.notes.picked);
            assert!(!walk.loading_key);
        }
    }

    #[test]
    fn a_first_run_chooses_a_signed_in_plan_and_its_recommended_model() {
        let notes = walk(&Config::default());
        assert_eq!(notes.pick, NotesPick::Plan(Plan::ChatGpt));
        assert_eq!(notes.model, "gpt-6.2-sol");
        assert!(notes_summary(&notes).contains("ChatGPT plan through Codex, with GPT-6.2-Sol"));
    }

    #[test]
    fn a_first_run_with_no_plan_falls_back_to_opencode_then_later() {
        let mut found = fixtures::walk_notes();
        found.plans.clear();
        let mut notes = Onboarding::from(&Config::default()).notes;
        notes.land(found.clone());
        assert_eq!(notes.pick, NotesPick::OpenCode);
        found.opencode = Err("not running".into());
        let mut notes = Onboarding::from(&Config::default()).notes;
        notes.land(found);
        assert_eq!(notes.pick, NotesPick::Later);
    }

    #[test]
    fn what_was_already_chosen_isnt_replaced_by_what_is_found() {
        let mut config = Config::default();
        config.notes.provider = Some(NotesProvider::Plan);
        config.notes.plan = "claude".into();
        config.notes.plan_model = "opus".into();
        let notes = walk(&config);
        assert_eq!((notes.pick, notes.model.as_str()), (NotesPick::Plan(Plan::Claude), "opus"));
    }

    #[test]
    fn finishing_saves_the_plan_and_later_leaves_the_settings_alone() {
        let mut notes = walk(&Config::default());
        let mut config = Config::default();
        save_notes(&notes, &mut config);
        assert_eq!(config.notes.provider, Some(NotesProvider::Plan));
        assert_eq!((config.notes.plan.as_str(), config.notes.plan_model.as_str()), ("chatgpt", "gpt-6.2-sol"));

        notes.pick = NotesPick::Later;
        let mut untouched = Config::default();
        save_notes(&notes, &mut untouched);
        assert_eq!(untouched.notes.provider, None);
    }

    #[test]
    fn the_missing_plans_are_named_as_people_say_them() {
        assert_eq!(or_list(&["Cursor"]), "Cursor");
        assert_eq!(or_list(&["Claude", "Cursor", "Copilot"]), "Claude, Cursor or Copilot");
    }
}
