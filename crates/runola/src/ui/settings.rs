//! The settings sheet: the services Runola talks to, and what each one is sent.

use std::path::{Path, PathBuf};
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

use rune::{Color, El, ScrollSpec, TextEdit, Tx, col, el, icon, row, text};
use rune_kit::{Kit, TextInput};
use runola_core::config::{Config, LocalModel, NotesProvider};
use runola_core::notes::local::{self, Preset};
use runola_core::notes::templates;
use runola_core::retention::{self, KeepAudio};

use crate::app::{App, ModelFetch, NotesDraft, NotesVia, Page, SettingsDraft, View};
use crate::ui::components::{Chrome, ChromeButton, action_button, destructive_button, rule};
use crate::ui::icons as I;
use crate::ui::theme::{MEDIUM, Pal, SEMIBOLD, mono, serif, shade, shortcut, ui};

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
        .focusable(true)
        .keyboard_focus_only()
        .fill(p.paper)
        .border(1.0, p.line)
        .hover(p.hover)
        .press(p.hover)
        .child(icon(&I::MIC, 13.0).color(p.secondary))
        .child(text(chosen).font(ui(13.0, 400.0)).color(p.text).single_line().truncate().grow(1.0).shrink().min_w(0.0))
        .child(icon(&I::CHEVRON_UP_DOWN, 11.0).color(p.tertiary))
        .on_press(crate::ui::actions::pick_microphone);
    let system_audio = if cfg!(target_os = "macos") {
        "You are recorded from this microphone. Everyone else is recorded from what the Mac plays, which needs your permission the first time."
    } else {
        "You are recorded from this microphone. Everyone else is recorded from what the computer plays, whichever output that is."
    };
    // What the folder takes, beside its name: only for the folder measured, the one in use.
    let used = (draft.library == draft.library_was).then(|| {
        text(room_taken(draft.recording.footprint.as_ref())).font(ui(11.5, 400.0)).color(p.secondary).single_line()
    });
    let folder = labelled_beside(
        p,
        "Meetings are kept in",
        used,
        folder_picker(p, "library", &draft.library, |s, tx| choose_library(s, tx, draft_folder)),
        Some(if draft.library == draft.library_was {
            ("Each meeting is a folder of plain files in here.".into(), p.secondary)
        } else {
            (
                "Meetings already recorded stay in the old folder. Move their folders here to keep them in the list."
                    .into(),
                p.amber,
            )
        }),
    );
    let mut fields = vec![labelled(p, "Microphone", picker, None), folder];
    fields.extend(recording_page(p, k, draft));
    let recording = section(p, "Recording", system_audio, fields);

    let engine = |key: &str, title: &str, local: bool| {
        ChromeButton::new(key, title).style(Chrome::Text).on(draft.local == local).build(p).on_press(
            move |s: &mut App| {
                if let Some(draft) = &mut s.settings {
                    draft.local = local;
                }
            },
        )
    };
    let choice = row().key("engine").gap(2.0).child(engine("engine-local", "On this machine", true)).child(engine(
        "engine-soniox",
        "Soniox",
        false,
    ));
    let again = row().w_full().pt(6.0).child(
        action_button(p, "onboarding-again", None, "Walk through setup again", false, true)
            .on_press(crate::ui::onboarding::again),
    );
    let transcription = if draft.local {
        let model = draft.local_model;
        let mut fields = Vec::new();
        if draft.freed > 0 {
            fields.push(upgraded(p, draft));
        }
        fields.push(choice);
        fields.push(labelled(
            p,
            "Model",
            self::picker(p, "local-model", "Model", model.name().to_string(), None, pick_local_model),
            Some((model.about().to_string(), p.secondary)),
        ));
        fields.extend(model_download(p, draft));
        if model.takes_language() {
            fields.push(labelled(
                p,
                "Language",
                self::picker(
                    p,
                    "local-language",
                    "Language",
                    runola_core::config::language_name(&draft.language).to_string(),
                    None,
                    pick_local_language,
                ),
                Some((crate::ui::onboarding::LANGUAGE_NOTE.into(), p.secondary)),
            ));
        }
        let next_call = starts_next_call(s);
        let mut live = vec![crate::ui::assistants::switch_row(
            p,
            k,
            "live-transcript-switch",
            "Show a rough transcript during calls",
            &live_about(draft, next_call),
            draft.live,
            toggle_live,
        )];
        if let ModelFetch::Failed(why) = &draft.live_fetch {
            live.push(
                row()
                    .key("live-fetch-failed")
                    .w_full()
                    .px(12.0)
                    .py(10.0)
                    .gap(12.0)
                    .center_y()
                    .child(
                        text(format!("Couldn’t download the models: {why}"))
                            .font(ui(11.5, 400.0))
                            .color(p.red)
                            .wrap()
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0),
                    )
                    .child(
                        action_button(p, "live-fetch-again", None, "Try again", false, true)
                            .on_press(|s: &mut App| fetch_models(s)),
                    ),
            );
        }
        fields.push(crate::ui::assistants::rows(p, "live-transcript", live));
        fields.push(again);
        section(
            p,
            "Transcription",
            "Recordings never leave this computer. It tells at most four voices apart, and on a slow computer a long meeting takes a few minutes.",
            fields,
        )
    } else {
        section(
            p,
            "Transcription",
            if draft.soniox_key.text.trim().is_empty() && !soniox_env {
                "Recordings are uploaded to Soniox to be transcribed, then deleted there. Until you add a key, meetings are still transcribed on this computer."
            } else {
                "Recordings are uploaded to Soniox to be transcribed, then deleted there. Nothing is uploaded until a call ends."
            },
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
                        hint: draft.notes.no_keyring.then_some(NO_KEYRING),
                    },
                    &draft.soniox_key,
                    |s| &mut s.soniox_key,
                ),
                again,
            ],
        )
    };
    let notes = notes_page(p, k, draft, notes_env.then_some(from_env));
    let mut footer = row().w_full().px(24.0).pt(12.0).pb(12.0).gap(12.0).center_y();
    footer = match (&draft.problem, &s.engine) {
        (Some(problem), _) => {
            footer.child(text(problem.clone()).font(ui(12.0, 400.0)).color(p.red).wrap().grow(1.0).shrink().min_w(0.0))
        }
        (None, None) => footer
            .child(text("This is a preview: nothing is saved.").font(ui(12.0, 400.0)).color(p.secondary).grow(1.0)),
        (None, Some(_)) => footer.child(el().grow(1.0)),
    };
    footer = footer.child(
        action_button(p, "settings-done", None, "Done", true, true).on_press(crate::ui::actions::close_settings),
    );

    let page: Vec<El> = match draft.page {
        Page::Recording => vec![recording],
        Page::Transcription => vec![transcription],
        Page::Notes => vec![notes],
        Page::Assistants => crate::ui::assistants::assistants_page(p, k, draft),
        Page::CommandLine => crate::ui::assistants::command_line_page(p, k, draft),
        Page::Updates => updates_page(s, p, k),
        Page::Experimental => experimental_page(s, p, k),
    };
    let mut content = col()
        .key(format!("settings-page-{:?}", draft.page))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(24.0)
        .pt(20.0)
        .pb(24.0)
        .gap(22.0);
    for part in page {
        content = content.child(part);
    }
    let connected = draft.clients.iter().filter(|r| r.link == crate::app::Link::On).count();
    let mut nav = col().key("settings-nav").w(180.0).h_full().px(8.0).py(12.0).gap(2.0).fill(p.paper);
    for each in Page::ALL {
        let current = each == draft.page;
        let mut item = row()
            .key(format!("settings-nav-{each:?}"))
            .role("tab")
            .label(each.title().to_string())
            .checked(current)
            .position_in_set(Page::ALL.iter().position(|p| *p == each).unwrap_or(0) + 1, Page::ALL.len())
            .w_full()
            .h(30.0)
            .px(10.0)
            .gap(8.0)
            .center_y()
            .radius(7.0)
            .focusable(true)
            .keyboard_focus_only()
            .child(
                text(each.title().to_string())
                    // One weight, so choosing a page never shifts its name; colour says which.
                    .font(ui(12.5, 400.0))
                    .color(if current { p.text } else { p.secondary })
                    .grow(1.0),
            );
        if each == Page::Assistants && draft.assistants && connected > 0 {
            item = item.child(text(connected.to_string()).font(mono(11.0, 400.0)).color(p.secondary));
        }
        item = if current { item.fill(p.selected).autofocus() } else { item.hover(p.hover).press(p.hover) };
        nav = nav.child(item.on_press(move |s: &mut App, tx: &mut Tx| {
            // Pages swap at once; a crossfade would show two pages of text together.
            tx.instant();
            if let Some(d) = &mut s.settings {
                d.page = each;
            }
        }));
    }

    let inner = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .radius(12.0)
        .clip_rounded(12.0)
        .child(
            row()
                .w_full()
                .px(24.0)
                .pt(20.0)
                .pb(16.0)
                .center_y()
                .child(text("Settings").font(serif(22.0, SEMIBOLD)).color(p.text))
                .child(el().grow(1.0))
                .child(
                    ChromeButton::new("close-settings", "Close")
                        .icon(&I::CLOSE, 13.0)
                        .build(p)
                        .on_press(crate::ui::actions::close_settings),
                ),
        )
        .child(rule(p))
        .child(
            row().w_full().grow(1.0).min_h(0.0).child(nav).child(el().w(1.0).h_full().fill(p.line)).child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .h_full()
                    .child(content.scroll(ScrollSpec { stick_bottom: false }))
                    .child(rule(p))
                    .child(footer),
            ),
        );
    let body = col()
        .key("settings")
        .role("dialog")
        .label("Settings")
        .w_full()
        .max_w(760.0)
        .h(620.0)
        // Shrinks to fit the window; each page scrolls inside.
        .shrink()
        .min_h(0.0)
        .radius(12.0)
        .fill(p.elevated)
        .border(1.0, p.line)
        .shadow(12.0, 40.0, shade(if p.dark { 0.5 } else { 0.18 }))
        .child(inner)
        // Escape or a click outside puts away a question the sheet is asking before the sheet.
        .modal_tx(true, |s: &mut App, tx: &mut Tx| {
            if !dismiss_question(s) {
                crate::ui::actions::close_settings(s, tx)
            }
        });
    vec![
        el().key("settings-scrim")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .fill(shade(0.25))
            .a11y_hidden()
            .transition(rune::Transition::opacity().springs(rune::tok::motion::pair::SNAP)),
        // The sheet comes in as a surface, on the scrim's timing, and leaves a little faster.
        col()
            .key("settings-layer")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .padding(16.0)
            .center()
            .child(body)
            .transition(rune::Transition::scale(0.97).springs(rune::tok::motion::pair::SNAP)),
    ]
}

/// The version running, whether there is a newer one, and whether to look by itself.
fn updates_page(s: &App, p: &Pal, k: &Kit) -> Vec<El> {
    use crate::updates::Phase;
    use runola_core::update;
    let u = &s.updater;
    let (status, failed) = match &u.phase {
        _ if !update::ENABLED => ("Built from source".to_string(), false),
        Phase::Idle => (String::new(), false),
        Phase::Checking => ("Checking…".into(), false),
        Phase::Current => ("Up to date".into(), false),
        Phase::Downloading(version) => (format!("Downloading {version}…"), false),
        Phase::Ready(staged) => (format!("{} is downloaded. Restarting puts it in place.", staged.version), false),
        Phase::Failed(e) => (format!("Couldn’t check: {e}"), true),
    };
    let mut about = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(2.0)
        .child(text(format!("Runola {}", update::VERSION)).font(ui(12.5, MEDIUM)).color(p.text).single_line());
    if !status.is_empty() {
        about = about.child(text(status).font(ui(11.5, 400.0)).color(if failed { p.red } else { p.secondary }).wrap());
    }
    let button = if u.ready().is_some() {
        action_button(p, "restart-update-settings", None, "Restart to update", true, s.live.is_none())
            .on_press(crate::ui::actions::restart_to_update)
    } else {
        action_button(p, "check-updates", None, "Check now", false, update::ENABLED && !u.busy())
            .on_press(crate::ui::actions::check_for_updates)
    };
    let whats_new = ChromeButton::new("whats-new-again", "What’s new").style(Chrome::Text).build(p).on_press(
        |s: &mut App, tx: &mut Tx| {
            crate::ui::actions::close_settings(s, tx);
            // Unless saving failed, which the sheet says.
            s.whats_new = s.settings.is_none();
        },
    );
    let version = row()
        .key("version")
        .w_full()
        .px(12.0)
        .py(10.0)
        .gap(12.0)
        .center_y()
        .child(about)
        .child(whats_new)
        .child(button);
    let mut out = vec![crate::ui::assistants::heading(
        p,
        "Updates",
        if update::ENABLED {
            "New versions come from runola.wania.app, signed by the release that built them. One downloaded waits for a restart, and never interrupts a recording."
        } else {
            "This copy was built from a checkout, so it updates from git: pull, then run scripts/install.sh again."
        },
    )];
    out.push(crate::ui::assistants::rows(p, "update-rows", vec![version]));
    if update::ENABLED {
        out.push(crate::ui::assistants::rows(
            p,
            "update-automatic",
            vec![crate::ui::assistants::switch_row(
                p,
                k,
                "automatic-updates",
                "Download updates automatically",
                "Looks for a new version every few hours, and downloads it in the background.",
                u.automatic,
                toggle_automatic_updates,
            )],
        ));
    }
    out
}

/// Features still being worked out, each off until turned on here, and saved as it is flipped.
fn experimental_page(s: &App, p: &Pal, k: &Kit) -> Vec<El> {
    vec![
        crate::ui::assistants::heading(
            p,
            "Experimental",
            "Features still being worked out. They may change, or go, in a later version.",
        ),
        crate::ui::assistants::rows(
            p,
            "experimental-rows",
            vec![
                crate::ui::assistants::switch_row(
                    p,
                    k,
                    "experimental-action-items",
                    "Action items",
                    "Tick off what was agreed in each meeting’s notes, and see everything still open on one page.",
                    s.experimental.action_items,
                    toggle_action_items,
                ),
                crate::ui::assistants::switch_row(
                    p,
                    k,
                    "experimental-people",
                    "People",
                    "A page for everyone named in your meetings, with the meetings they were in.",
                    s.experimental.people,
                    toggle_people,
                ),
                crate::ui::assistants::switch_row(
                    p,
                    k,
                    "experimental-spellcheck",
                    "Spellcheck in your notes",
                    if cfg!(target_os = "macos") {
                        "Mark misspelt words in the notepad during a call, in the language of your Mac."
                    } else {
                        "Mark misspelt words in the notepad during a call. Needs a hunspell dictionary installed for your language, which is the one it checks."
                    },
                    s.experimental.spellcheck,
                    toggle_spellcheck,
                ),
            ],
        ),
    ]
}

/// Flips a page only once the change is saved, so the switch never shows what the next launch
/// won't.
fn toggle_action_items(s: &mut App) {
    let on = !s.experimental.action_items;
    if !crate::ui::assistants::change_settings(s, |config| config.experimental.action_items = on) {
        return;
    }
    s.experimental.action_items = on;
    if !on {
        s.leave_page(|view| *view == View::ActionItems);
    }
}

fn toggle_spellcheck(s: &mut App) {
    let on = !s.experimental.spellcheck;
    if crate::ui::assistants::change_settings(s, |config| config.experimental.spellcheck = on) {
        s.experimental.spellcheck = on;
    }
}

fn toggle_people(s: &mut App) {
    let on = !s.experimental.people;
    if !crate::ui::assistants::change_settings(s, |config| config.experimental.people = on) {
        return;
    }
    s.experimental.people = on;
    if !on {
        s.leave_page(|view| matches!(view, View::People | View::Person(_)));
    }
}

/// What the rough transcript switch says: that it is never kept, and how its download stands.
/// `next_call` when it was turned on during a call recorded without it.
fn live_about(draft: &SettingsDraft, next_call: bool) -> String {
    let mut about = String::from("Only shown, never saved. Notes still come from the full transcript after the call.");
    if draft.local_model != LocalModel::Parakeet {
        about.push_str(" Uses Parakeet, whichever model writes the full transcript.");
    }
    match draft.live_fetch {
        ModelFetch::Fetching(Some(percent)) => about.push_str(&format!(" Downloading the models: {percent}%.")),
        ModelFetch::Fetching(None) => about.push_str(" Downloading the models…"),
        ModelFetch::Idle if draft.live_download > 0 => about.push_str(&format!(
            " Turning this on downloads the models first (about {} MB).",
            (draft.live_download + 5_000_000) / 10_000_000 * 10
        )),
        _ => {}
    }
    if next_call {
        about.push_str(" Starts with your next call.");
    }
    about
}

/// Whether the rough transcript is on in the sheet but the call being recorded started without
/// it, so it starts with the next one.
fn starts_next_call(s: &App) -> bool {
    s.settings.as_ref().is_some_and(|draft| draft.live) && s.live.as_ref().is_some_and(|live| live.rough.is_none())
}

/// Turning the rough transcript on downloads its models straight away, so the first call
/// doesn't wait for them.
fn toggle_live(s: &mut App) {
    let Some(draft) = &mut s.settings else { return };
    draft.live = !draft.live;
    if draft.live && draft.live_download > 0 && draft.live_fetch == ModelFetch::Idle {
        fetch_models(s);
    }
}

fn fetch_models(s: &mut App) {
    if let Some(engine) = &s.engine {
        engine.fetch_rough_models();
    }
    if let Some(draft) = &mut s.settings {
        draft.live_fetch = ModelFetch::Fetching(None);
    }
}

fn toggle_automatic_updates(s: &mut App) {
    s.updater.automatic = !s.updater.automatic;
    let on = s.updater.automatic;
    crate::ui::assistants::change_settings(s, |config| config.updates.automatic = on);
}

/// A page: its title and what it's for, then its fields.
fn section(p: &Pal, title: &str, about: &str, fields: Vec<El>) -> El {
    let mut c = col().w_full().gap(12.0).child(crate::ui::assistants::heading(p, title, about));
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
    /// A quieter remark under it, when there is no caution.
    hint: Option<&'a str>,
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
    } else if let Some(hint) = f.hint {
        c = c.child(text(hint.to_string()).font(ui(11.5, 400.0)).color(p.secondary).wrap());
    }
    c
}

// MARK: Recording

/// Measures what the meetings folder takes, on another thread, while the sheet is open. It
/// lands through [`poll`]. Made-up libraries take made-up room.
pub fn measure(s: &mut App) {
    let Some(draft) = &mut s.settings else { return };
    let Some(engine) = &s.engine else {
        draft.recording.footprint = Some(Ok(crate::fixtures::footprint()));
        return;
    };
    let root = engine.library_root().to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let measured = runola_core::store::Library::open(&root).and_then(|library| retention::footprint(&library));
        if let Err(e) = &measured {
            log::warn!("couldn't measure {}: {e:#}", root.display());
        }
        let _ = tx.send(measured.map_err(|e| format!("{e:#}")));
    });
    draft.recording.measuring = Some(rx);
}

fn poll_footprint(s: &mut App, tx: &mut Tx) -> bool {
    let Some(draft) = &mut s.settings else { return false };
    let Some(measuring) = &draft.recording.measuring else { return false };
    draft.recording.footprint = match measuring.try_recv() {
        Ok(measured) => Some(measured),
        Err(TryRecvError::Empty) => {
            tx.wake_after(Duration::from_millis(150));
            return false;
        }
        Err(TryRecvError::Disconnected) => Some(Err("the measuring stopped".into())),
    };
    draft.recording.measuring = None;
    true
}

/// What the folder takes, as said beside its name.
fn room_taken(footprint: Option<&Result<retention::Footprint, String>>) -> String {
    match footprint {
        None => "Measuring…".to_string(),
        Some(Err(_)) => "Couldn’t measure".to_string(),
        Some(Ok(f)) if f.total == 0 => "Empty".to_string(),
        Some(Ok(f)) => format!("{}, {} of it audio", retention::size(f.total), retention::size(f.audio)),
    }
}

/// What the question about keeping recordings for `keep` says, and its button: from the
/// meetings counted, never from anything else.
fn deletes(keep: KeepAudio, due: &[retention::Due]) -> (String, String) {
    let (count, bytes) = (due.len(), due.iter().map(|d| d.bytes).sum::<u64>());
    let meetings = if count == 1 { "1 meeting".to_string() } else { format!("{count} meetings") };
    let recordings = if count == 1 { "1 recording".to_string() } else { format!("{count} recordings") };
    let older = keep.name();
    (
        format!(
            "This deletes the audio of {meetings} older than {older} ({}). From now on, each meeting’s audio goes once it’s {older} old. Transcripts and notes stay.",
            retention::size(bytes)
        ),
        format!("Delete {recordings}"),
    )
}

/// Lands the count of what a newly chosen time would delete: nothing, and it is kept at once;
/// something, and it is asked about.
fn poll_count(s: &mut App, tx: &mut Tx) -> bool {
    let Some(asked) = s.settings.as_mut().and_then(|d| d.recording.asked.as_mut()) else { return false };
    let Some(counting) = &asked.counting else { return false };
    let counted = match counting.try_recv() {
        Ok(counted) => counted,
        Err(TryRecvError::Empty) => {
            tx.wake_after(Duration::from_millis(100));
            return false;
        }
        Err(TryRecvError::Disconnected) => Err("the count stopped".into()),
    };
    asked.counting = None;
    let keep = asked.keep;
    match counted {
        Ok(due) => counted_for(s, tx, keep, due),
        Err(why) => {
            if let Some(draft) = &mut s.settings {
                draft.recording.asked = None;
                draft.problem = Some(format!("Couldn’t count the recordings older than {}: {why}", keep.name()));
            }
        }
    }
    true
}

/// What to do once it is known what `keep` would delete now.
fn counted_for(s: &mut App, tx: &mut Tx, keep: KeepAudio, due: Vec<retention::Due>) {
    if land_count(s, keep, due) {
        // The question takes the keyboard, on its safe answer.
        tx.focus("confirm-keep-cancel", true);
    }
}

/// Keeps `keep` at once if it deletes nothing now, or asks about what it would. Says whether
/// it asked.
fn land_count(s: &mut App, keep: KeepAudio, due: Vec<retention::Due>) -> bool {
    if due.is_empty() {
        set_keep_audio(s, keep, Vec::new());
        return false;
    }
    let Some(asked) = s.settings.as_mut().and_then(|d| d.recording.asked.as_mut()).filter(|a| a.keep == keep) else {
        return false;
    };
    asked.due = Some(due);
    true
}

/// Puts away a question the sheet is asking, if there is one. Says whether there was.
pub fn dismiss_question(s: &mut App) -> bool {
    s.settings.as_mut().and_then(|d| d.recording.asked.take()).is_some()
}

/// How long recordings are kept, offering to record calls, and the shortcuts that record.
fn recording_page(p: &Pal, k: &Kit, draft: &SettingsDraft) -> Vec<El> {
    let r = &draft.recording;
    // The time being asked about shows as chosen, so the question below reads as about it.
    let shown = r.asked.as_ref().map_or(r.keep_audio, |asked| asked.keep);
    let about = match shown.days() {
        None => "Recordings stay until you delete the meeting.".to_string(),
        Some(_) => format!(
            "After {}, a meeting’s audio is deleted, and its transcript and notes stay. Audio is kept for meetings not yet written up, and for meetings marked Keep from Assistants in their More menu.",
            shown.name()
        ),
    };
    let mut kept = col().key("keep-recordings").w_full().gap(8.0).child(labelled(
        p,
        "Keep recordings",
        picker(p, "keep-audio", "Keep recordings", shown.name().to_string(), None, pick_keep_audio),
        Some((about, p.secondary)),
    ));
    if let Some(asked) = &r.asked {
        kept = kept.child(confirm_keep(p, asked));
    }

    let offers = crate::ui::assistants::rows(
        p,
        "calls",
        vec![crate::ui::assistants::switch_row(
            p,
            k,
            "offer-to-record",
            "Offer to record when a call starts",
            if cfg!(target_os = "macos") {
                "When a meeting app such as Zoom, FaceTime or a browser starts using the microphone, Runola asks whether to record it."
            } else {
                "When a meeting app such as Zoom, Teams or a browser starts using the microphone, Runola asks whether to record it."
            },
            r.offer_to_record,
            toggle_offers,
        )],
    );

    // Things to know, not to press: plain lines, without the boxes rows that do something have.
    let shortcut = |title: &str, keys: &str| {
        row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(text(title.to_string()).font(ui(12.5, 400.0)).color(p.text).grow(1.0).shrink().min_w(0.0))
            .child(text(crate::ui::components::keys(keys)).font(shortcut(11.5)).color(p.secondary).single_line())
    };
    let mut shortcuts = col().key("shortcuts").w_full().gap(8.0).child(labelled(
        p,
        "Shortcuts",
        col()
            .key("shortcut-rows")
            .w_full()
            .gap(6.0)
            .pt(2.0)
            .child(shortcut("Start recording", "⌘N"))
            .child(shortcut("Stop and write notes", "⇧⌘R"))
            .child(
                row().w_full().child(
                    ChromeButton::new("all-shortcuts", "All shortcuts…").style(Chrome::Text).build(p).on_press(
                        |s: &mut App, tx: &mut Tx| {
                            crate::ui::actions::close_settings(s, tx);
                            // Unless saving failed, which the sheet says.
                            s.shortcuts = s.settings.is_none();
                        },
                    ),
                ),
            ),
        Some((
            if cfg!(target_os = "macos") {
                "While Runola is in front. From anywhere, the menu bar item starts and stops recording.".into()
            } else {
                "While Runola is in front. To record from anywhere, bind a key in your desktop to this command, which starts recording or stops and writes up:".into()
            },
            p.secondary,
        )),
    ));
    if !cfg!(target_os = "macos") {
        let binding = if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
            "bind = SUPER SHIFT, R, exec, runola --toggle"
        } else {
            "runola --toggle"
        };
        shortcuts = shortcuts.child(crate::ui::assistants::snippet(p, "toggle-binding", binding));
        if draft.cli == Some(false) {
            shortcuts = shortcuts.child(remark(
                "The runola command isn’t on your PATH yet. Put it there on the Command line page.".into(),
                p.amber,
            ));
        }
    }
    vec![kept, offers, shortcuts]
}

/// Asks before another time deletes recordings: how many meetings, and how much room. While
/// they are being counted, says so.
fn confirm_keep(p: &Pal, asked: &crate::app::KeepAsked) -> El {
    let older = asked.keep.name();
    let mut c = col()
        .key("confirm-keep")
        .role("alertdialog")
        .label(format!("Keep recordings for {older}?"))
        .w_full()
        .gap(8.0)
        .px(12.0)
        .py(12.0)
        .radius(10.0)
        .fill(p.well)
        .border(1.0, p.line);
    let Some(due) = &asked.due else {
        return c.child(
            text(format!("Counting the recordings older than {older}…")).font(ui(12.0, 400.0)).color(p.secondary),
        );
    };
    let (body, button) = deletes(asked.keep, due);
    let ids: Vec<String> = due.iter().map(|d| d.id.clone()).collect();
    let keep = asked.keep;
    c = c
        .child(text(format!("Keep recordings for {older}?")).font(ui(12.5, SEMIBOLD)).color(p.text))
        .child(text(body).font(ui(12.0, 400.0)).color(p.text).wrap())
        .child(
            row()
                .gap(8.0)
                .pt(4.0)
                // Both take the keyboard, so the question can be answered from it.
                .child(action_button(p, "confirm-keep-cancel", None, "Cancel", false, true).focusable(true).on_press(
                    |s: &mut App| {
                        dismiss_question(s);
                    },
                ))
                .child(
                    destructive_button(p, "confirm-keep-remove", &button)
                        .focusable(true)
                        .on_press(move |s: &mut App| set_keep_audio(s, keep, ids.clone())),
                ),
        );
    c
}

/// Offers how long to keep recordings. What a choice would delete now is counted off the
/// window's thread; if anything, it is asked about first.
fn pick_keep_audio(s: &mut App, tx: &mut Tx) {
    let Some(draft) = &s.settings else { return };
    let chosen = draft.recording.keep_audio;
    let menu = rune::PopupMenu::new()
        .items(KeepAudio::ALL.iter().map(|k| rune::PopupItem::new(k.id(), k.name()).checked(*k == chosen)));
    tx.popup_menu(menu, "keep-audio", |s: &mut App, picked, tx| {
        let Some(keep) = picked.and_then(KeepAudio::parse) else { return };
        let Some(draft) = &mut s.settings else { return };
        if keep == draft.recording.keep_audio {
            draft.recording.asked = None;
            return;
        }
        if keep == KeepAudio::Forever {
            draft.recording.asked = None;
            return set_keep_audio(s, keep, Vec::new());
        }
        let Some(engine) = &s.engine else {
            draft.recording.asked = Some(crate::app::KeepAsked { keep, due: None, counting: None });
            return counted_for(s, tx, keep, crate::fixtures::due(keep));
        };
        let root = engine.library_root().to_path_buf();
        let (sender, counting) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let counted = runola_core::store::Library::open(&root)
                .and_then(|library| library.meetings())
                .map(|meetings| retention::due(&meetings, keep, &jiff::ZonedDateTime::now()))
                .map_err(|e| format!("{e:#}"));
            let _ = sender.send(counted);
        });
        draft.recording.asked = Some(crate::app::KeepAsked { keep, due: None, counting: Some(counting) });
        tx.wake_after(Duration::from_millis(50));
    });
}

/// Keeps recordings for `keep` from now on, and deletes the audio of the meetings in `due` at
/// once: those counted and shown, and no others.
fn set_keep_audio(s: &mut App, keep: KeepAudio, due: Vec<String>) {
    if s.settings.is_none() {
        return;
    }
    // Audio is only removed under a setting that is already on disk.
    if !crate::ui::assistants::change_settings(s, |config| config.capture.keep_audio = keep) {
        return;
    }
    let Some(draft) = &mut s.settings else { return };
    draft.recording.keep_audio = keep;
    draft.recording.asked = None;
    if let (Some(engine), false) = (&s.engine, due.is_empty()) {
        engine.sweep_audio(Some(due));
    }
}

fn toggle_offers(s: &mut App) {
    let Some(draft) = &mut s.settings else { return };
    draft.recording.offer_to_record = !draft.recording.offer_to_record;
    let on = draft.recording.offer_to_record;
    crate::ui::assistants::change_settings(s, |config| config.capture.offer_to_record = on);
    if !on && s.offer.take().is_some() {
        crate::desktop::withdraw(crate::desktop::Command::Start);
    }
}

// MARK: Notes

const NO_KEYRING: &str =
    "This computer has no keyring, so the key is saved in the settings file, which only you can read.";

/// What the Notes page starts from: the settings, and a look for what is running here, which
/// lands a moment later through [`poll`].
pub fn notes_opening(config: &Config) -> NotesDraft {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(runola_core::notes::discover());
    });
    let auto = config.notes_unconfigured();
    let via = match config.notes.provider {
        Some(NotesProvider::Opencode) => NotesVia::OpenCode,
        Some(NotesProvider::Plan) => match runola_core::notes::plans::Plan::from_id(&config.notes.plan) {
            Some(plan) => NotesVia::Plan(plan),
            None => NotesVia::Endpoint(Preset::of(&config.notes.base_url)),
        },
        // Settled once the look finishes: OpenCode if it runs.
        None if auto => NotesVia::OpenCode,
        _ => NotesVia::Endpoint(Preset::of(&config.notes.base_url)),
    };
    NotesDraft {
        via,
        auto,
        picked: false,
        opencode_model: config.notes.opencode_model.clone(),
        plan_model: config.notes.plan_model.clone(),
        found: None,
        looking: Some(rx),
        template: config.notes.template.clone(),
        templates: templates::all(templates::dir().as_deref()).into_iter().map(|t| (t.id, t.name)).collect(),
        no_keyring: runola_core::keys::available(runola_core::keys::system()).is_err(),
    }
}

/// Lands what was being looked for in the background, once it is in. Says whether anything
/// changed.
pub fn poll(s: &mut App, tx: &mut Tx) -> bool {
    poll_footprint(s, tx) | poll_count(s, tx) | poll_notes(s, tx)
}

/// Lands the look for what is running here, once it is done.
fn poll_notes(s: &mut App, tx: &mut Tx) -> bool {
    let Some(draft) = &mut s.settings else { return false };
    // How the rough transcript's download goes; the engine wakes the window when it moves.
    let mut changed = false;
    if let Some(fetch) = s.engine.as_ref().map(crate::engine::Engine::rough_fetch)
        && fetch != ModelFetch::Idle
        && fetch != draft.live_fetch
    {
        draft.live_fetch = fetch;
        changed = true;
    }
    // And the chosen model's, once asked for, which also changes what is left to download.
    if let Some(fetch) = s.engine.as_ref().map(|e| e.model_fetch(draft.local_model))
        && fetch != ModelFetch::Idle
        && fetch != draft.model_fetch
    {
        if fetch == ModelFetch::Done {
            draft.model_download = crate::engine::Engine::model_download(draft.local_model);
        }
        draft.model_fetch = fetch;
        changed = true;
    }
    let Some(looking) = &draft.notes.looking else { return changed };
    let found = match looking.try_recv() {
        Ok(found) => found,
        Err(TryRecvError::Empty) => {
            tx.wake_after(Duration::from_millis(150));
            return changed;
        }
        Err(TryRecvError::Disconnected) => {
            draft.notes.looking = None;
            return true;
        }
    };
    let notes = &mut draft.notes;
    if notes.auto && !notes.picked && found.opencode.is_err() {
        notes.via = NotesVia::Endpoint(Preset::of(&draft.notes_url.text));
    }
    notes.found = Some(found);
    notes.looking = None;
    true
}

/// What the Notes page calls who writes.
pub fn via_name(via: NotesVia) -> String {
    match via {
        NotesVia::OpenCode => "OpenCode on this computer".into(),
        NotesVia::Endpoint(preset) => preset.name().into(),
        NotesVia::Plan(plan) => format!("Your {} plan", plan.name()),
    }
}

/// Whether who writes is running, once that is known.
fn running(p: &Pal, notes: &NotesDraft, via: NotesVia) -> Option<(String, Color)> {
    let found = notes.found.as_ref()?;
    let up = match via {
        NotesVia::OpenCode => found.opencode.is_ok(),
        NotesVia::Endpoint(preset) if preset.is_local() => found.server(preset).is_some(),
        NotesVia::Endpoint(_) => return None,
        NotesVia::Plan(plan) => {
            return Some(match found.plan(plan).map(|f| f.signed_in) {
                None => ("Not installed".into(), p.amber),
                Some(Some(false)) => ("Not signed in".into(), p.amber),
                Some(None) => ("Installed".into(), p.green),
                Some(Some(true)) => ("Ready".into(), p.green),
            });
        }
    };
    Some(if up { ("Running".into(), p.green) } else { ("Not running".into(), p.secondary) })
}

/// A button that opens a menu of choices, showing the current one.
pub(crate) fn picker(
    p: &Pal,
    key: &str,
    label: &str,
    value: String,
    status: Option<(String, Color)>,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let mut r = row()
        .key(key.to_string())
        .role("button")
        .label(format!("{label}: {value}"))
        .w_full()
        .h(32.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(7.0)
        .focusable(true)
        .keyboard_focus_only()
        .fill(p.paper)
        .border(1.0, p.line)
        .hover(p.hover)
        .press(p.hover)
        .child(text(value).font(ui(13.0, 400.0)).color(p.text).single_line().truncate().grow(1.0).shrink().min_w(0.0));
    if let Some((status, color)) = status {
        r = r.child(text(status).font(ui(12.0, 400.0)).color(color).single_line());
    }
    r.child(icon(&I::CHEVRON_UP_DOWN, 11.0).color(p.tertiary)).on_press(press)
}

/// The folder meetings are kept in, as a button that opens the system's folder picker.
pub(crate) fn folder_picker(p: &Pal, key: &str, dir: &Path, press: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    let shown = tilde(dir);
    row()
        .key(key.to_string())
        .role("button")
        .label(format!("Meetings are kept in {shown}. Choose another folder"))
        .w_full()
        .h(32.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(7.0)
        .focusable(true)
        .keyboard_focus_only()
        .fill(p.paper)
        .border(1.0, p.line)
        .hover(p.hover)
        .press(p.hover)
        .child(icon(&I::FOLDER, 13.0).color(p.secondary))
        .child(text(shown).font(mono(12.0, 400.0)).color(p.text).single_line().truncate().grow(1.0).shrink().min_w(0.0))
        .child(text("Change…").font(ui(12.0, MEDIUM)).color(p.secondary).single_line())
        .on_press(press)
}

/// Where a draft keeps its chosen folder, and where it says why one can't be chosen.
pub(crate) type FolderSlot = for<'a> fn(&'a mut App) -> Option<(&'a mut PathBuf, &'a mut Option<String>)>;

/// Asks for a folder to keep meetings in, starting beside the current one, and puts the
/// answer in `slot`. A folder already holding other things gets a `Runola` folder of its own
/// inside, so meetings never mix with your files; the path shown says so.
pub(crate) fn choose_library(s: &mut App, tx: &mut Tx, slot: FolderSlot) {
    let Some((current, _)) = slot(s) else { return };
    let start = current.parent().filter(|dir| dir.is_dir()).map(Path::to_path_buf).or_else(dirs_home);
    let options = rune::FileDialogOptions {
        title: "Choose where to keep meetings".into(),
        directory: start,
        ..Default::default()
    };
    tx.open_folder(options, move |s: &mut App, picked, _| {
        let Some((dir, problem)) = slot(s) else { return };
        match picked {
            Ok(Some(picked)) => {
                *dir = library_in(&picked);
                *problem = None;
            }
            Ok(None) => {}
            Err(_) => {
                *problem = Some(
                    "This system has no folder picker. Set `library` in ~/.config/runola/config.toml instead.".into(),
                )
            }
        }
    });
}

/// The folder to keep meetings in when `picked` is chosen: `picked` itself if it is empty, is
/// called Runola, or already holds meetings; else a `Runola` folder inside it.
pub(crate) fn library_in(picked: &Path) -> PathBuf {
    let empty = std::fs::read_dir(picked).map_or(true, |mut entries| entries.next().is_none());
    let named = picked.file_name().is_some_and(|name| name.eq_ignore_ascii_case("runola"));
    if empty || named || runola_core::store::Library::holds_meetings(picked) {
        picked.to_path_buf()
    } else {
        picked.join("Runola")
    }
}

fn draft_folder(s: &mut App) -> Option<(&mut PathBuf, &mut Option<String>)> {
    s.settings.as_mut().map(|d| (&mut d.library, &mut d.problem))
}

/// Offers the models that transcribe on this computer.
fn pick_local_model(s: &mut App, tx: &mut Tx) {
    let Some(draft) = &s.settings else { return };
    let chosen = draft.local_model;
    let menu = rune::PopupMenu::new().items(LocalModel::ALL.iter().map(|m| {
        rune::PopupItem::new(format!("{m:?}"), format!("{} · {}", m.name(), m.download_size())).checked(*m == chosen)
    }));
    tx.popup_menu(menu, "local-model", |s: &mut App, picked, _| {
        if let Some(model) = picked.and_then(|picked| LocalModel::ALL.into_iter().find(|m| format!("{m:?}") == picked))
        {
            choose_local_model(s, model);
        }
    });
}

/// Chooses `model` in the sheet, saying what it still has to download.
fn choose_local_model(s: &mut App, model: LocalModel) {
    let download = if s.engine.is_some() { crate::engine::Engine::model_download(model) } else { 0 };
    let fetch = s.engine.as_ref().map(|e| e.model_fetch(model)).unwrap_or_default();
    if let Some(draft) = &mut s.settings {
        (draft.local, draft.local_model, draft.model_download, draft.model_fetch) = (true, model, download, fetch);
    }
}

/// The note that Cohere Transcribe 2 took 03-2026's place, shown when opening the sheet just
/// removed the old model. Offers to switch to it, for anyone using something else.
fn upgraded(p: &Pal, draft: &SettingsDraft) -> El {
    let mut words = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(4.0)
        .child(text("Cohere Transcribe 2 replaces 03-2026").font(ui(13.0, SEMIBOLD)).color(p.text).wrap())
        .child(
            text(format!(
                "A third fewer mistakes, every word timed so it goes to the right speaker, and the language found by itself. The old model is gone from this computer, which freed {}.",
                retention::size(draft.freed)
            ))
            .font(ui(12.0, 400.0))
            .color(p.secondary)
            .wrap(),
        );
    if draft.local_model == LocalModel::Parakeet {
        words = words.child(
            row().pt(6.0).gap(8.0).child(
                action_button(p, "upgraded-try", None, "Use Cohere Transcribe 2", false, true)
                    .on_press(|s: &mut App| choose_local_model(s, LocalModel::Cohere)),
            ),
        );
    }
    row()
        .key("upgraded")
        .role("status")
        .w_full()
        .padding(14.0)
        .gap(12.0)
        .radius(10.0)
        .fill(p.accent.alpha(0.06))
        .border(1.0, p.accent.alpha(0.3))
        .child(
            el().size(28.0, 28.0)
                .radius(7.0)
                .fill(p.accent.alpha(0.12))
                .center()
                .child(icon(&I::WAVE, 14.0).color(p.accent)),
        )
        .child(words)
}

/// Under the model, while there is something to say: that it isn't here yet, with a way to
/// download it before the next meeting needs it, or how that is going.
fn model_download(p: &Pal, draft: &SettingsDraft) -> Option<El> {
    let size = retention::size(draft.model_download);
    let (say, color, button): (String, Color, Option<(&str, &str)>) = match &draft.model_fetch {
        ModelFetch::Fetching(Some(percent)) => (format!("Downloading: {percent}%"), p.secondary, None),
        ModelFetch::Fetching(None) => ("Downloading…".into(), p.secondary, None),
        ModelFetch::Failed(why) => {
            (format!("Couldn’t download it: {why}"), p.red, Some(("model-fetch-again", "Try again")))
        }
        ModelFetch::Done => ("Downloaded, and ready for your next meeting.".into(), p.secondary, None),
        ModelFetch::Idle if draft.model_download == 0 => return None,
        ModelFetch::Idle => (
            format!("Not downloaded yet ({size}). It downloads with your next meeting, or now."),
            p.secondary,
            Some(("model-fetch", "Download now")),
        ),
    };
    let mut line = row()
        .key("model-download")
        .w_full()
        .gap(12.0)
        .center_y()
        .child(icon(&I::DOWNLOAD, 13.0).color(p.tertiary))
        .child(text(say).font(ui(11.5, 400.0)).color(color).wrap().grow(1.0).shrink().min_w(0.0));
    if let Some((key, title)) = button {
        line = line.child(action_button(p, key, None, title, false, true).on_press(|s: &mut App| {
            let Some(model) = s.settings.as_ref().map(|d| d.local_model) else { return };
            // Only one model downloads at a time: the one already going has to finish first.
            let fetch = match &s.engine {
                Some(engine) if engine.fetch_model(model) => ModelFetch::Fetching(None),
                Some(_) => ModelFetch::Failed("another model is still downloading. Try again once it’s done".into()),
                None => return,
            };
            if let Some(draft) = &mut s.settings {
                draft.model_fetch = fetch;
            }
        }));
    }
    Some(line)
}

fn pick_local_language(s: &mut App, tx: &mut Tx) {
    let Some(draft) = &s.settings else { return };
    tx.popup_menu(crate::ui::onboarding::language_menu(&draft.language), "local-language", |s: &mut App, picked, _| {
        if let (Some(code), Some(draft)) = (picked, &mut s.settings) {
            draft.language = code.to_string();
        }
    });
}

/// A control with its label above and a remark under it.
fn labelled(p: &Pal, label: &str, control: El, remark: Option<(String, Color)>) -> El {
    labelled_beside(p, label, None, control, remark)
}

/// [`labelled`], with something said at the far end of the label's line.
fn labelled_beside(p: &Pal, label: &str, beside: Option<El>, control: El, remark: Option<(String, Color)>) -> El {
    let mut line = row()
        .w_full()
        .gap(12.0)
        .center_y()
        .child(text(label.to_string()).font(ui(12.0, MEDIUM)).color(p.text).grow(1.0).shrink().min_w(0.0));
    if let Some(beside) = beside {
        line = line.child(beside);
    }
    let mut c = col().w_full().gap(5.0).child(line).child(control);
    if let Some((remark, color)) = remark {
        c = c.child(text(remark).font(ui(11.5, 400.0)).color(color).wrap());
    }
    c
}

fn remark(words: String, color: Color) -> El {
    text(words).font(ui(12.0, 400.0)).color(color).wrap()
}

fn notes_page(p: &Pal, k: &Kit, draft: &SettingsDraft, from_env: Option<&'static str>) -> El {
    let n = &draft.notes;
    let mut fields = vec![labelled(
        p,
        "Written by",
        picker(p, "notes-via", "Written by", via_name(n.via), running(p, n, n.via), crate::ui::actions::pick_notes_via),
        None,
    )];
    let key_hint = n.no_keyring.then_some(NO_KEYRING);
    let model_field = |key: &'static str| {
        field(p, k, Field { label: "Model", key, secret: false, note: None, hint: None }, &draft.notes_model, |s| {
            &mut s.notes_model
        })
    };
    let about = match n.via {
        NotesVia::OpenCode => {
            match n.found.as_ref().map(|f| &f.opencode) {
                Some(Ok((_, catalog))) => {
                    let value = match n.opencode_model.as_str() {
                        "" => match &catalog.default {
                            Some(default) => format!("OpenCode’s default ({})", default.name),
                            None => "OpenCode’s default".into(),
                        },
                        key => catalog
                            .find(key)
                            .map_or_else(|| key.to_string(), |m| format!("{} · {}", m.name, m.provider)),
                    };
                    let missing = !n.opencode_model.is_empty() && catalog.find(&n.opencode_model).is_none();
                    fields.push(labelled(
                        p,
                        "Model",
                        picker(p, "notes-model", "Model", value, None, crate::ui::actions::pick_notes_model),
                        missing.then(|| ("OpenCode doesn’t offer this model now. Choose another.".into(), p.amber)),
                    ));
                }
                Some(Err(why)) => fields.push(remark(
                    format!(
                        "{}. Runola never starts it: open OpenCode, and its models show here.",
                        capitalised(why).replace('\'', "’")
                    ),
                    p.amber,
                )),
                None => fields.push(remark("Looking for OpenCode…".into(), p.secondary)),
            }
            "Written by the OpenCode running on this computer, with a model it is signed in to. Only your notes and the transcript are sent, never audio. Open OpenCode before a meeting ends."
                .to_string()
        }
        NotesVia::Plan(plan) => {
            match n.found.as_ref().map(|f| f.plan(plan)) {
                Some(Some(app)) => {
                    let value = app.label(&n.plan_model);
                    let about = app.model(&n.plan_model).map(|m| m.about.clone()).filter(|a| !a.is_empty());
                    fields.push(labelled(
                        p,
                        "Model",
                        picker(p, "notes-model", "Model", value, None, crate::ui::actions::pick_notes_model),
                        about.map(|a| (a, p.secondary)),
                    ));
                    if app.signed_in == Some(false) {
                        fields.push(remark(
                            format!("{} isn’t signed in. Run `{}` in a terminal.", plan.app(), plan.sign_in()),
                            p.amber,
                        ));
                    }
                }
                Some(None) => fields.push(remark(
                    format!(
                        "{} isn’t installed here. Install it in a terminal with `{}`, then sign in with `{}`.",
                        plan.app(),
                        plan.install(),
                        plan.sign_in()
                    ),
                    p.amber,
                )),
                None => fields.push(remark(format!("Looking for {}…", plan.app()), p.secondary)),
            }
            format!(
                "Written with your {} plan through {}, the app you signed in to. It counts toward your plan’s usage. Only your notes and the transcript are sent, never audio.",
                plan.name(),
                plan.app()
            )
        }
        NotesVia::Endpoint(preset) if preset.is_local() => {
            let server = n.found.as_ref().and_then(|f| f.server(preset));
            match server {
                Some(server) if !server.models.is_empty() => {
                    let chosen = server.model(draft.notes_model.text.trim());
                    let value = chosen.map_or_else(|| "Choose a model".to_string(), |m| m.id.clone());
                    let warning = chosen.and_then(|m| m.context).and_then(local::too_small).map(|minutes| {
                        (
                            format!(
                                "This model reads about {minutes} minutes of talk at once. Longer meetings are written in parts, which loses detail: give it a longer context in {}.",
                                preset.name()
                            ),
                            p.amber,
                        )
                    });
                    fields.push(labelled(
                        p,
                        "Model",
                        picker(p, "notes-model", "Model", value, None, crate::ui::actions::pick_notes_model),
                        warning,
                    ));
                }
                Some(_) => fields.push(remark(
                    format!("{} is running but has no models. Download one in {}.", preset.name(), preset.name()),
                    p.amber,
                )),
                None if n.found.is_some() => {
                    let start = match preset {
                        Preset::LmStudio => "Start its server (Developer → Start Server, or `lms server start`)",
                        _ => "Start it (`ollama serve`)",
                    };
                    fields.push(remark(
                        format!(
                            "{} isn’t running at {}. {start}, and its models show here.",
                            preset.name(),
                            preset.base_url().trim_start_matches("http://").trim_end_matches("/v1")
                        ),
                        p.amber,
                    ));
                    fields.push(model_field("notes-model-typed"));
                }
                None => fields.push(remark(format!("Looking for {}…", preset.name()), p.secondary)),
            }
            format!("Written on this computer by {}. Nothing leaves it.", preset.name())
        }
        NotesVia::Endpoint(preset) => {
            let here = local::is_loopback(&draft.notes_url.text);
            if preset == Preset::Custom {
                fields.push(field(
                    p,
                    k,
                    Field { label: "Endpoint", key: "notes-url", secret: false, note: None, hint: None },
                    &draft.notes_url,
                    |s| &mut s.notes_url,
                ));
            }
            fields.push(model_field("notes-model"));
            fields.push(field(
                p,
                k,
                Field {
                    label: if here { "API key (not needed on this computer)" } else { "API key" },
                    key: "notes-key",
                    secret: true,
                    note: from_env,
                    hint: key_hint,
                },
                &draft.notes_key,
                |s| &mut s.notes_key,
            ));
            match preset {
                Preset::Custom if here => "Written by the model server at this address on this computer. Nothing leaves it.".into(),
                Preset::Custom => "Only your notes and the transcript are sent to this endpoint, never audio. Any OpenAI-compatible endpoint works.".into(),
                _ => format!("Only your notes and the transcript are sent to {}, never audio.", preset.name()),
            }
        }
    };
    let template = n
        .templates
        .iter()
        .find(|(id, _)| *id == n.template)
        .map_or_else(|| n.template.clone(), |(_, name)| name.clone());
    let folder = templates::dir().map_or_else(|| "the templates folder".to_string(), |dir| tilde(&dir));
    fields.push(labelled(
        p,
        "Written for",
        picker(p, "notes-template", "Written for", template, None, crate::ui::actions::pick_template),
        Some((
            format!("The kind of meeting, unless one chooses its own from its More menu. Add your own kinds as Markdown files in {folder}."),
            p.secondary,
        )),
    ));
    section(p, "Notes", &about, fields)
}

pub(crate) fn tilde(path: &Path) -> String {
    match dirs_home().and_then(|home| path.strip_prefix(home).ok().map(|rest| rest.to_path_buf())) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sheet open on the Recording page of a made-up library, as its scene shows it:
    /// nothing is written.
    fn open() -> App {
        let mut s = App::default();
        crate::scene_settings(&mut s);
        s
    }

    #[test]
    fn turning_offers_off_takes_back_the_one_showing() {
        let mut s = open();
        assert!(s.settings.as_ref().unwrap().recording.offer_to_record, "on unless turned off");
        s.offer = Some("Firefox".into());
        toggle_offers(&mut s);
        assert!(!s.settings.as_ref().unwrap().recording.offer_to_record);
        assert!(s.offer.is_none());
        toggle_offers(&mut s);
        assert!(s.settings.as_ref().unwrap().recording.offer_to_record);
    }

    #[test]
    fn turning_a_page_off_puts_it_away() {
        let mut s = App::default();
        crate::scene_action_items(&mut s);
        s.open_from_page("kickoff", "m-kickoff-false".into());
        toggle_action_items(&mut s);
        assert!(!s.experimental.action_items);
        assert_eq!((s.view.clone(), s.came_from.is_none()), (View::Meetings, true), "nothing to go back to");

        crate::scene_person_rename(&mut s);
        toggle_people(&mut s);
        assert_eq!(s.view, View::Meetings);
        assert!(s.person_rename.is_none(), "no rename left for Enter to confirm unseen");
        toggle_people(&mut s);
        assert!(s.experimental.people, "and on again");
    }

    fn ask(s: &mut App, keep: KeepAudio) {
        s.settings.as_mut().unwrap().recording.asked = Some(crate::app::KeepAsked { keep, due: None, counting: None });
    }

    #[test]
    fn a_time_that_deletes_some_asks_with_the_count_it_made() {
        let mut s = open();
        ask(&mut s, KeepAudio::Days30);
        let due = crate::fixtures::due(KeepAudio::Days30);
        assert!(land_count(&mut s, KeepAudio::Days30, due.clone()));
        let r = &s.settings.as_ref().unwrap().recording;
        assert_eq!(r.keep_audio, KeepAudio::Forever, "nothing is kept differently until confirmed");
        assert_eq!(r.asked.as_ref().unwrap().due.as_ref().unwrap(), &due, "the question shows what was counted");
        // And it says that many, whether or not the folder has been measured yet.
        let (body, button) = deletes(KeepAudio::Days30, &due);
        assert!(body.starts_with("This deletes the audio of 12 meetings older than 30 days (1.0 GB)."), "{body}");
        assert_eq!(button, "Delete 12 recordings");
        let (one, button) = deletes(KeepAudio::Days7, &due[..1]);
        assert!(one.contains("of 1 meeting older than 7 days (85 MB)"), "{one}");
        assert_eq!(button, "Delete 1 recording");

        set_keep_audio(&mut s, KeepAudio::Days30, due.into_iter().map(|d| d.id).collect());
        let r = &s.settings.as_ref().unwrap().recording;
        assert_eq!((r.keep_audio, r.asked.is_none()), (KeepAudio::Days30, true));
    }

    #[test]
    fn a_time_that_deletes_nothing_now_is_kept_without_asking() {
        let mut s = open();
        ask(&mut s, KeepAudio::Days90);
        assert!(!land_count(&mut s, KeepAudio::Days90, Vec::new()));
        let r = &s.settings.as_ref().unwrap().recording;
        assert_eq!((r.keep_audio, r.asked.is_none()), (KeepAudio::Days90, true));
    }

    #[test]
    fn a_count_for_a_question_put_away_meanwhile_is_dropped() {
        let mut s = open();
        ask(&mut s, KeepAudio::Days7);
        assert!(dismiss_question(&mut s), "Escape or Cancel puts it away");
        assert!(!dismiss_question(&mut s), "and then the sheet itself is next");
        assert!(!land_count(&mut s, KeepAudio::Days7, crate::fixtures::due(KeepAudio::Days7)));
        let r = &s.settings.as_ref().unwrap().recording;
        assert_eq!((r.keep_audio, r.asked.is_none()), (KeepAudio::Forever, true));
    }

    #[test]
    fn a_folder_that_couldnt_be_measured_says_so() {
        assert_eq!(room_taken(None), "Measuring…");
        assert_eq!(room_taken(Some(&Err("permission denied".into()))), "Couldn’t measure");
        let measured = Ok(retention::Footprint { total: 2_430_000_000, audio: 2_310_000_000 });
        assert_eq!(room_taken(Some(&measured)), "2.4 GB, 2.3 GB of it audio");
    }

    #[test]
    fn writing_notes_without_the_recording_starts_at_writing() {
        let mut s = App { meetings: crate::fixtures::library(), ..App::default() };
        let m = s.meeting_mut("retro").unwrap();
        (m.audio_removed, m.heard_by) = (Some(30), Some("Soniox".into()));
        s.write_up("retro");
        let m = s.meeting("retro").unwrap();
        assert_eq!(m.stage, crate::app::Stage::Writing, "nothing is transcribed again");
        assert!(m.step.is_none(), "until the write-up says how far it has got");
        let words = crate::ui::meeting::writing_up_state(&s, m);
        assert!(words.title.starts_with("Writing"), "{}", words.title);
    }

    #[test]
    fn a_meeting_without_its_recording_has_nothing_to_play() {
        let mut s = App { meetings: crate::fixtures::library(), ..App::default() };
        s.select("roadmap");
        s.playback = Some(crate::app::Playback { id: "roadmap".into(), position: 4.0, playing: true });
        s.apply(crate::engine::Update::Audio { removed: vec!["roadmap".into()], days: 30, restored: vec![] });
        assert!(s.playback.is_none(), "the player goes with the audio");
        let m = s.open().unwrap();
        assert_eq!(m.audio_removed, Some(30));
        assert!(!m.playable());
        s.play(Some(10.0));
        assert!(s.playback.is_none(), "no player for audio that's gone");
        s.skip(15.0);
        s.seek(30.0);
        assert!(s.playback.is_none(), "nor anything to skip through");
    }

    use super::{library_in, live_about, starts_next_call, toggle_live};

    #[test]
    fn turning_the_rough_transcript_off_mid_call_stops_it_when_settings_close() {
        let mut app = crate::app::App::default();
        crate::scene_live(&mut app);
        let tx = &mut rune::Tx::default();
        crate::ui::actions::open_settings(&mut app, tx);
        let draft = app.settings.as_mut().unwrap();
        draft.live = true;
        crate::ui::actions::close_settings(&mut app, tx);
        assert!(app.live.as_ref().unwrap().rough.is_some(), "left on, it carries on");
        crate::ui::actions::open_settings(&mut app, tx);
        app.settings.as_mut().unwrap().live = false;
        crate::ui::actions::close_settings(&mut app, tx);
        let live = app.live.as_ref().unwrap();
        assert!(live.rough.is_none(), "off, it goes at once, and the recording carries on");
        crate::ui::actions::open_settings(&mut app, tx);
        assert!(!starts_next_call(&app));
        app.settings.as_mut().unwrap().live = true;
        assert!(starts_next_call(&app), "turned on again mid-call, it says it waits for the next");
    }

    #[test]
    fn the_rough_transcript_switch_says_what_it_downloads_and_starts_it() {
        let mut app = crate::app::App::default();
        crate::scene_settings_live(&mut app);
        let about = |app: &crate::app::App| live_about(app.settings.as_ref().unwrap(), false);
        assert!(!app.settings.as_ref().unwrap().live);
        assert!(about(&app).ends_with("Turning this on downloads the models first (about 880 MB)."), "{}", about(&app));
        toggle_live(&mut app);
        let draft = app.settings.as_ref().unwrap();
        assert!(draft.live && draft.live_fetch == ModelFetch::Fetching(None));
        assert!(about(&app).contains("Downloading the models…"));
        app.settings.as_mut().unwrap().live_fetch = ModelFetch::Fetching(Some(42));
        assert!(about(&app).contains("Downloading the models: 42%."));
        toggle_live(&mut app);
        assert!(!app.settings.as_ref().unwrap().live, "and off again");
        let draft = app.settings.as_mut().unwrap();
        (draft.live_fetch, draft.local_model) = (ModelFetch::Done, runola_core::config::LocalModel::Cohere);
        let about = live_about(draft, true);
        assert_eq!(
            about,
            "Only shown, never saved. Notes still come from the full transcript after the call. Uses Parakeet, whichever model writes the full transcript. Starts with your next call."
        );
    }

    #[test]
    fn a_folder_of_other_things_gets_a_runola_folder_inside() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(library_in(tmp.path()), tmp.path(), "an empty folder is used as it is");
        std::fs::write(tmp.path().join("taxes.pdf"), "").unwrap();
        assert_eq!(library_in(tmp.path()), tmp.path().join("Runola"));
        let named = tmp.path().join("runola");
        std::fs::create_dir(&named).unwrap();
        std::fs::write(named.join("x"), "").unwrap();
        assert_eq!(library_in(&named), named, "a folder called Runola is meant for it");
    }

    #[test]
    fn a_folder_that_already_holds_meetings_is_used_as_it_is() {
        let tmp = tempfile::tempdir().unwrap();
        let library = runola_core::store::Library::open(tmp.path()).unwrap();
        library.create("Standup", "2026-11-10T14:00:00[UTC]".parse().unwrap()).unwrap();
        std::fs::write(tmp.path().join("notes.txt"), "").unwrap();
        assert_eq!(library_in(tmp.path()), tmp.path());
    }
}
