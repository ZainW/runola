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

use crate::app::{App, NotesDraft, NotesVia, Page, SettingsDraft};
use crate::ui::components::{Chrome, ChromeButton, action_button, rule};
use crate::ui::icons as I;
use crate::ui::theme::{MEDIUM, Pal, SEMIBOLD, mono, serif, shade, ui};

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
        "You are recorded from this microphone. Everyone else is recorded from what the Mac plays, which needs your permission the first time."
    } else {
        "You are recorded from this microphone. Everyone else is recorded from what the computer plays, whichever output that is."
    };
    // What the folder takes, beside its name: only for the folder measured, the one in use.
    let used = (draft.library == draft.library_was).then(|| {
        let words = match &draft.recording.footprint {
            None => "Measuring…".to_string(),
            Some(f) if f.total == 0 => "Empty".to_string(),
            Some(f) => format!("{}, {} of it audio", retention::size(f.total), retention::size(f.audio)),
        };
        text(words).font(ui(11.5, 400.0)).color(p.tertiary).single_line()
    });
    let folder = labelled_beside(
        p,
        "Meetings are kept in",
        used,
        folder_picker(p, "library", &draft.library, |s, tx| choose_library(s, tx, draft_folder)),
        Some(if draft.library == draft.library_was {
            ("Each meeting is a folder of plain files in here.".into(), p.tertiary)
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
            .on_press_tx(crate::ui::onboarding::again),
    );
    let transcription = if draft.local {
        let model = draft.local_model;
        let mut fields = vec![
            choice,
            labelled(
                p,
                "Model",
                self::picker(p, "local-model", "Model", model.name().to_string(), None, pick_local_model),
                Some((
                    format!("{} Downloads about {} the first time.", model.about(), model.download_size()),
                    p.tertiary,
                )),
            ),
        ];
        if model.needs_language() {
            fields.push(labelled(
                p,
                "Meetings are spoken in",
                self::picker(
                    p,
                    "local-language",
                    "Meetings are spoken in",
                    runola_core::config::language_name(&draft.language).to_string(),
                    None,
                    pick_local_language,
                ),
                Some((
                    "Cohere Transcribe has to be told the language, and transcribes only that one.".into(),
                    p.tertiary,
                )),
            ));
        }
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

    let page: Vec<El> = match draft.page {
        Page::Recording => vec![recording],
        Page::Transcription => vec![transcription],
        Page::Notes => vec![notes],
        Page::Assistants => crate::ui::assistants::assistants_page(p, k, draft),
        Page::CommandLine => crate::ui::assistants::command_line_page(p, k, draft),
        Page::Updates => updates_page(s, p, k),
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
            .child(
                text(each.title().to_string())
                    // One weight, so choosing a page never shifts its name; colour says which.
                    .font(ui(12.5, 400.0))
                    .color(if current { p.text } else { p.secondary })
                    .grow(1.0),
            );
        if each == Page::Assistants && draft.assistants && connected > 0 {
            item = item.child(text(connected.to_string()).font(mono(11.0, 400.0)).color(p.tertiary));
        }
        item = if current { item.fill(p.selected) } else { item.hover(p.hover).press(p.hover) };
        nav = nav.child(item.on_press_tx(move |s: &mut App, tx: &mut Tx| {
            // Pages swap at once; a crossfade would show two pages of text together.
            tx.instant();
            if let Some(d) = &mut s.settings {
                d.page = each;
            }
        }));
    }

    let body = col()
        .key("settings")
        .role("dialog")
        .label("Settings")
        .w(760.0)
        .h(620.0)
        // Shrinks to fit the window; each page scrolls inside.
        .shrink()
        .min_h(0.0)
        .radius(12.0)
        .fill(p.elevated)
        .border(1.0, p.line)
        .shadow(12.0, 40.0, shade(if p.dark { 0.5 } else { 0.18 }))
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
                        .on_press_tx(crate::ui::actions::close_settings),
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
                    .child(footer.px(24.0).pt(0.0).pb(20.0)),
            ),
        )
        .modal_tx(true, |s: &mut App, tx: &mut Tx| crate::ui::actions::close_settings(s, tx));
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
        action_button(p, "restart-update-settings", None, "Restart to Update", true, s.live.is_none())
            .on_press_tx(crate::ui::actions::restart_to_update)
    } else {
        action_button(p, "check-updates", None, "Check Now", false, update::ENABLED && !u.busy())
            .on_press_tx(crate::ui::actions::check_for_updates)
    };
    let version = row().key("version").w_full().px(12.0).py(10.0).gap(12.0).center_y().child(about).child(button);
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
        c = c.child(text(hint.to_string()).font(ui(11.5, 400.0)).color(p.tertiary).wrap());
    }
    c
}

// MARK: Recording

/// Measures what the meetings folder takes, on another thread, while the sheet is open. It
/// lands through [`poll`]. Made-up libraries take made-up room.
pub fn measure(s: &mut App) {
    let Some(draft) = &mut s.settings else { return };
    let Some(engine) = &s.engine else {
        draft.recording.footprint = Some(crate::fixtures::footprint());
        return;
    };
    let root = engine.library_root().to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let measured = runola_core::store::Library::open(&root)
            .and_then(|library| retention::footprint(&library, &jiff::Zoned::now()));
        match measured {
            Ok(footprint) => {
                let _ = tx.send(footprint);
            }
            Err(e) => log::warn!("couldn't measure {}: {e:#}", root.display()),
        }
    });
    draft.recording.measuring = Some(rx);
}

fn poll_footprint(s: &mut App, tx: &mut Tx) -> bool {
    let Some(draft) = &mut s.settings else { return false };
    let Some(measuring) = &draft.recording.measuring else { return false };
    match measuring.try_recv() {
        Ok(footprint) => draft.recording.footprint = Some(footprint),
        Err(TryRecvError::Empty) => {
            tx.wake_after(Duration::from_millis(150));
            return false;
        }
        Err(TryRecvError::Disconnected) => {}
    }
    draft.recording.measuring = None;
    true
}

/// How long recordings are kept, offering to record calls, and the shortcuts that record.
fn recording_page(p: &Pal, k: &Kit, draft: &SettingsDraft) -> Vec<El> {
    let r = &draft.recording;
    let keep = r.keep_audio;
    let about = match keep.days() {
        None => "Recordings stay until you delete the meeting.".to_string(),
        Some(_) => format!(
            "After {}, a meeting’s audio is deleted, and its transcript and notes stay. Meetings not yet written up, and those kept from assistants, keep theirs.",
            keep.name()
        ),
    };
    let mut kept = col().w_full().gap(8.0).child(labelled(
        p,
        "Keep recordings",
        picker(p, "keep-audio", "Keep recordings", keep.name().to_string(), None, pick_keep_audio),
        Some((about, p.tertiary)),
    ));
    if let Some(asked) = r.asked {
        kept = kept.child(confirm_keep(p, asked, r.footprint.as_ref().map(|f| f.due(asked))));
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

    let shortcut = |title: &str, keys: &str| {
        row()
            .w_full()
            .px(12.0)
            .py(9.0)
            .gap(12.0)
            .center_y()
            .child(text(title.to_string()).font(ui(12.5, MEDIUM)).color(p.text).grow(1.0).shrink().min_w(0.0))
            .child(text(crate::ui::components::keys(keys)).font(mono(11.5, 400.0)).color(p.secondary).single_line())
    };
    let mut shortcuts = col().key("shortcuts").w_full().gap(8.0).child(labelled(
        p,
        "Shortcuts",
        crate::ui::assistants::rows(
            p,
            "shortcut-rows",
            vec![shortcut("Start recording", "⌘N"), shortcut("Stop and write notes", "⇧⌘R")],
        ),
        Some((
            if cfg!(target_os = "macos") {
                "While Runola is in front. From anywhere, the menu bar item starts and stops recording.".into()
            } else {
                "While Runola is in front. To record from anywhere, bind a key in your desktop to this command, which starts recording or stops and writes up:".into()
            },
            p.tertiary,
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
    vec![kept.key("keep-recordings"), labelled(p, "Calls", offers, None), shortcuts]
}

/// Asks before a shorter time deletes recordings: how many, and how much room that frees.
fn confirm_keep(p: &Pal, asked: KeepAudio, due: Option<(usize, u64)>) -> El {
    let (count, bytes) = due.unwrap_or_default();
    let recordings = if count == 1 { "1 recording".to_string() } else { format!("{count} recordings") };
    let older = asked.name();
    col()
        .key("confirm-keep")
        .role("alertdialog")
        .label(format!("Remove {recordings}?"))
        .w_full()
        .gap(10.0)
        .px(12.0)
        .py(12.0)
        .radius(10.0)
        .fill(p.well)
        .border(1.0, p.line)
        .child(
            text(format!(
                "This removes {recordings} older than {older} ({}) now, and after that each one once it is {older} old. Their transcripts and notes stay.",
                retention::size(bytes)
            ))
            .font(ui(12.0, 400.0))
            .color(p.text)
            .wrap(),
        )
        .child(
            row()
                .gap(8.0)
                .child(
                    action_button(p, "confirm-keep-remove", None, &format!("Remove {recordings}"), true, true)
                        .on_press(move |s: &mut App| set_keep_audio(s, asked)),
                )
                .child(action_button(p, "confirm-keep-cancel", None, "Cancel", false, true).on_press(
                    |s: &mut App| {
                        if let Some(draft) = &mut s.settings {
                            draft.recording.asked = None;
                        }
                    },
                )),
        )
}

/// Offers how long to keep recordings. One that would delete some now asks first.
fn pick_keep_audio(s: &mut App, tx: &mut Tx) {
    let Some(draft) = &s.settings else { return };
    let chosen = draft.recording.keep_audio;
    let menu = rune::PopupMenu::new()
        .items(KeepAudio::ALL.iter().map(|k| rune::PopupItem::new(k.id(), k.name()).checked(*k == chosen)));
    tx.popup_menu(menu, "keep-audio", |s: &mut App, picked, _| {
        let Some(keep) = picked.and_then(KeepAudio::parse) else { return };
        let due = removed_now(s, keep);
        let Some(draft) = &mut s.settings else { return };
        if keep == draft.recording.keep_audio {
            draft.recording.asked = None;
        } else if due > 0 {
            draft.recording.asked = Some(keep);
        } else {
            set_keep_audio(s, keep);
        }
    });
}

/// How many recordings `keep` would delete now: from the measurement if it is in, else counted.
fn removed_now(s: &App, keep: KeepAudio) -> usize {
    if keep == KeepAudio::Forever {
        return 0;
    }
    if let Some(footprint) = s.settings.as_ref().and_then(|d| d.recording.footprint.as_ref()) {
        return footprint.due(keep).0;
    }
    let Some(engine) = &s.engine else { return 0 };
    runola_core::store::Library::open(engine.library_root())
        .and_then(|library| library.meetings())
        .map_or(0, |meetings| retention::due(&meetings, keep, &jiff::Zoned::now()).len())
}

/// Keeps recordings for `keep` from now on, and deletes those already older at once.
fn set_keep_audio(s: &mut App, keep: KeepAudio) {
    let Some(draft) = &mut s.settings else { return };
    draft.recording.keep_audio = keep;
    draft.recording.asked = None;
    crate::ui::assistants::change_settings(s, |config| config.capture.keep_audio = keep);
    if let Some(engine) = &s.engine {
        engine.sweep_audio();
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
        // Settled once the look finishes: OpenCode if it runs.
        None if auto => NotesVia::OpenCode,
        _ => NotesVia::Endpoint(Preset::of(&config.notes.base_url)),
    };
    NotesDraft {
        via,
        auto,
        picked: false,
        opencode_model: config.notes.opencode_model.clone(),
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
    poll_footprint(s, tx) | poll_notes(s, tx)
}

/// Lands the look for what is running here, once it is done.
fn poll_notes(s: &mut App, tx: &mut Tx) -> bool {
    let Some(draft) = &mut s.settings else { return false };
    let Some(looking) = &draft.notes.looking else { return false };
    let found = match looking.try_recv() {
        Ok(found) => found,
        Err(TryRecvError::Empty) => {
            tx.wake_after(Duration::from_millis(150));
            return false;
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
pub fn via_name(via: NotesVia) -> &'static str {
    match via {
        NotesVia::OpenCode => "OpenCode on this computer",
        NotesVia::Endpoint(preset) => preset.name(),
    }
}

/// Whether who writes is running, once that is known.
fn running(p: &Pal, notes: &NotesDraft, via: NotesVia) -> Option<(String, Color)> {
    let found = notes.found.as_ref()?;
    let up = match via {
        NotesVia::OpenCode => found.opencode.is_ok(),
        NotesVia::Endpoint(preset) if preset.is_local() => found.server(preset).is_some(),
        NotesVia::Endpoint(_) => return None,
    };
    Some(if up { ("Running".into(), p.green) } else { ("Not running".into(), p.tertiary) })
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
        .fill(p.paper)
        .border(1.0, p.line)
        .hover(p.hover)
        .press(p.hover)
        .child(text(value).font(ui(13.0, 400.0)).color(p.text).single_line().truncate().grow(1.0).shrink().min_w(0.0));
    if let Some((status, color)) = status {
        r = r.child(text(status).font(ui(12.0, 400.0)).color(color).single_line());
    }
    r.child(icon(&I::CHEVRON_UP_DOWN, 11.0).color(p.tertiary)).on_press_tx(press)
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
        .fill(p.paper)
        .border(1.0, p.line)
        .hover(p.hover)
        .press(p.hover)
        .child(icon(&I::FOLDER, 13.0).color(p.secondary))
        .child(text(shown).font(mono(12.0, 400.0)).color(p.text).single_line().truncate().grow(1.0).shrink().min_w(0.0))
        .child(text("Change…").font(ui(12.0, MEDIUM)).color(p.secondary).single_line())
        .on_press_tx(press)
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
        let (Some(picked), Some(draft)) = (picked, &mut s.settings) else { return };
        if let Some(model) = LocalModel::ALL.into_iter().find(|m| format!("{m:?}") == picked) {
            draft.local_model = model;
        }
    });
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
        picker(
            p,
            "notes-via",
            "Written by",
            via_name(n.via).into(),
            running(p, n, n.via),
            crate::ui::actions::pick_notes_via,
        ),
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
                None => fields.push(remark("Looking for OpenCode…".into(), p.tertiary)),
            }
            "Written by the OpenCode running on this computer, with a model it is signed in to. Only your notes and the transcript are sent, never audio. Open OpenCode before a meeting ends."
                .to_string()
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
                None => fields.push(remark(format!("Looking for {}…", preset.name()), p.tertiary)),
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
            p.tertiary,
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
    fn a_shorter_time_says_how_many_recordings_go_before_they_do() {
        let mut s = open();
        let footprint = s.settings.as_ref().unwrap().recording.footprint.clone().expect("made-up room");
        assert_eq!(removed_now(&s, KeepAudio::Days30), footprint.due(KeepAudio::Days30).0);
        assert_eq!(removed_now(&s, KeepAudio::Forever), 0);
        s.settings.as_mut().unwrap().recording.asked = Some(KeepAudio::Days30);
        set_keep_audio(&mut s, KeepAudio::Days30);
        let r = &s.settings.as_ref().unwrap().recording;
        assert_eq!((r.keep_audio, r.asked), (KeepAudio::Days30, None));
    }

    #[test]
    fn a_meeting_without_its_recording_has_nothing_to_play() {
        let mut s = App { meetings: crate::fixtures::library(), ..App::default() };
        s.select("roadmap");
        s.apply(crate::engine::Update::AudioRemoved(vec!["roadmap".into()], 30));
        let m = s.open().unwrap();
        assert_eq!(m.audio_removed, Some(30));
        assert!(!m.playable());
        s.play(Some(10.0));
        assert!(s.playback.is_none(), "no player for audio that's gone");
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
