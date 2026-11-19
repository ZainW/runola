//! The first-run walkthrough: what Runola does, where meetings are kept, then where they are
//! transcribed and with what. It saves only when finished; skipping it keeps the defaults. Settings → Transcription
//! opens it again.

use rune::{El, PopupItem, PopupMenu, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{Kit, TextInput};
use runola_core::config::{COHERE_LANGUAGES, Config, LocalModel, SttEngine, language_name};

use crate::app::{App, Onboarding, WalkStep};
use crate::ui::components::{Chrome, ChromeButton, action_button, keys};
use crate::ui::icons as I;
use crate::ui::theme::{MEDIUM, Pal, SEMIBOLD, mono, serif, shade, ui};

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
                            .on_press_tx(move |s: &mut App, tx: &mut Tx| {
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
            if walk.model.needs_language() {
                body.push(language(p, &walk.language));
            }
            (
                "Which model?",
                "Both run on this computer, and you can switch between them in Settings whenever you like.".into(),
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
        WalkStep::Ready => {
            let soniox = !walk.local && !walk.soniox_key.text.trim().is_empty();
            let transcription = match (soniox, walk.model.needs_language()) {
                (true, _) => "In the cloud, with Soniox.".to_string(),
                (false, true) => format!("On this computer, with Cohere Transcribe, in {}.", language_name(&walk.language)),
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
                    summary(
                        p,
                        "Notes",
                        "Written from the transcript by a language model: the OpenCode running on this computer if there is one. Choose another, including one on this computer, in Settings → Notes.",
                    ),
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
        .child(text(format!("{} of {}", at + 1, WalkStep::ALL.len())).font(mono(11.0, 400.0)).color(p.tertiary));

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
    let content = content.shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false });

    let mut footer = row().w_full().gap(8.0).center_y();
    footer = match walk.step {
        WalkStep::Welcome => footer
            .child(ChromeButton::new("onboard-skip", "Skip for now").style(Chrome::Text).build(p).on_press_tx(skip)),
        _ => footer.child(ChromeButton::new("onboard-back", "Back").style(Chrome::Text).build(p).on_press_tx(back)),
    };
    footer = match &walk.problem {
        Some(problem) => {
            footer.child(text(problem.clone()).font(ui(12.0, 400.0)).color(p.red).wrap().grow(1.0).shrink().min_w(0.0))
        }
        None => footer.child(el().grow(1.0)),
    };
    footer = match walk.step {
        WalkStep::Welcome => footer
            .child(action_button(p, "onboard-next", None, "Get started", true, true).autofocus().on_press_tx(next)),
        WalkStep::Ready => {
            footer.child(action_button(p, "onboard-next", None, "Start using Runola", true, true).on_press_tx(finish))
        }
        _ => footer.child(action_button(p, "onboard-next", None, "Continue", true, true).on_press_tx(next)),
    };

    let body = col()
        .key("onboarding")
        .role("dialog")
        .label("Set up Runola")
        .w(560.0)
        .shrink()
        .min_h(0.0)
        .padding(28.0)
        .gap(24.0)
        .radius(12.0)
        .fill(p.elevated)
        .border(1.0, p.line)
        .shadow(12.0, 40.0, shade(if p.dark { 0.5 } else { 0.18 }))
        .clip_rounded(12.0)
        .child(progress)
        .child(content)
        .child(footer)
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
                .child(text(badge.to_string()).font(ui(11.0, MEDIUM)).color(p.accent).single_line()),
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
        words = words.child(text(meta).font(mono(11.0, 400.0)).color(p.tertiary).single_line());
    }
    let card = row()
        .key(key.to_string())
        .role("radio")
        .label(title.to_string())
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
    card.on_press_tx(move |s: &mut App, tx: &mut Tx| {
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
        .child(text("Meetings are spoken in").font(ui(12.0, MEDIUM)).color(p.text))
        .child(crate::ui::settings::picker(
            p,
            "onboard-language",
            "Meetings are spoken in",
            language_name(code).to_string(),
            None,
            pick_language,
        ))
        .child(note(p, "Cohere Transcribe has to be told the language, and transcribes only that one."))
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
    text(words.to_string()).font(ui(11.5, 400.0)).color(p.tertiary).wrap()
}

/// Offers the languages Cohere Transcribe takes. Used by Settings too, through `apply`.
pub fn language_menu(chosen: &str) -> PopupMenu {
    PopupMenu::new()
        .items(COHERE_LANGUAGES.iter().map(|(code, name)| PopupItem::new(*code, *name).checked(*code == chosen)))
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
        if !walk.local {
            config.stt.soniox.api_key = walk.soniox_key.text.trim().to_string();
        }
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
    s.onboarding = Some(match &s.engine {
        Some(engine) => walk.kept_in(engine.library_root()),
        None => walk,
    });
}
