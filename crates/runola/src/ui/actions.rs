//! What the window can do, and the keys for it. On Linux, Ctrl stands in for ⌘.

use rune::{Key, KeyEvent, PopupItem, PopupMenu, TextEdit, Tx};
use runola_core::config::{Config, SttEngine};

use crate::app::{App, NotesTab, SettingsDraft, Stage};

pub fn toggle_sidebar(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.sidebar_visible = !s.sidebar_visible;
}

pub fn toggle_transcript(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.transcript_visible = !s.transcript_visible;
}

/// Shows the sidebar and puts the caret in its filter.
pub fn focus_filter(s: &mut App, tx: &mut Tx) {
    s.sidebar_visible = true;
    tx.focus("filter/input", true);
    tx.select_all_text("filter/input");
}

pub fn new_meeting(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.start();
    if s.live.is_some() {
        tx.focus("pad", true);
    }
}

pub fn stop(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.stop();
}

/// Writes up the open meeting, or tries again after a failure.
pub fn write_up(s: &mut App, tx: &mut Tx) {
    tx.instant();
    if let Some(id) = s.selected.clone() {
        s.write_up(&id);
    }
}

pub fn set_tab(s: &mut App, tx: &mut Tx, tab: NotesTab) {
    tx.instant();
    s.tab = tab;
}

pub fn toggle_play(s: &mut App, _: &mut Tx) {
    s.toggle_play();
}

/// Copies the open meeting's notes as Markdown, under its title and date.
pub fn copy_notes(s: &mut App, tx: &mut Tx) {
    let Some(m) = s.open().filter(|m| !m.markdown.trim().is_empty()) else { return };
    tx.copy(m.export(false).markdown());
    s.say("Notes copied");
}

/// Copies the notes and then the transcript, as one Markdown document.
pub fn copy_notes_and_transcript(s: &mut App, tx: &mut Tx) {
    let Some(m) = s.open() else { return };
    tx.copy(m.export(true).markdown());
    s.say("Notes and transcript copied");
}

/// Saves the open meeting's notes and transcript as a Markdown file, where you choose. Without
/// a save dialog it goes in the meeting's folder, and says so.
pub fn save_markdown(s: &mut App, tx: &mut Tx) {
    let Some(m) = s.open() else { return };
    let export = m.export(true);
    let (name, folder) = (export.file_name("md"), m.dir.clone());
    let markdown = export.markdown();
    let options = rune::FileDialogOptions {
        title: "Save as Markdown".into(),
        directory: downloads(),
        file_name: Some(name.clone()),
        ..Default::default()
    }
    .filter("Markdown", &["md"]);
    tx.save_file(options, move |s: &mut App, picked, _| {
        let path = match picked {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(_) => match &folder {
                Some(folder) => folder.join(&name),
                None => return s.say("This meeting is made up, so there is nowhere to save it."),
            },
        };
        match std::fs::write(&path, &markdown) {
            Ok(()) => s.say(format!("Saved to {}", path.display())),
            Err(e) => s.say(format!("Couldn’t save {}: {e}", path.display())),
        }
    });
}

/// The Downloads folder, where a save dialog starts.
fn downloads() -> Option<std::path::PathBuf> {
    let home = std::path::PathBuf::from(std::env::var_os("HOME")?);
    Some(home.join("Downloads")).filter(|dir| dir.is_dir())
}

/// Opens the open meeting's finished notes for editing.
pub fn edit_notes(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.tab = NotesTab::Enhanced;
    s.edit_notes();
    if s.editing.is_some() {
        tx.focus("notes-editor", true);
    }
}

pub fn finish_editing_notes(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.finish_editing_notes();
    tx.blur();
}

pub fn discard_note_edits(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.discard_note_edits();
}

/// Does `replace`, which writes the meeting's notes afresh, after asking first if you edited
/// them by hand. The menu opens from `anchor`.
pub fn unless_edited(s: &mut App, tx: &mut Tx, id: &str, anchor: &str, replace: fn(&mut App, &str)) {
    if !s.meeting(id).is_some_and(|m| m.edited) {
        return replace(s, id);
    }
    let menu = PopupMenu::new()
        .item(
            PopupItem::new("edited", "You edited these notes. Writing them again replaces your edits.").enabled(false),
        )
        .separator()
        .item(PopupItem::new("replace", "Replace My Edits"))
        .item(PopupItem::new("keep", "Keep My Edits"));
    let id = id.to_string();
    tx.popup_menu(menu, anchor, move |s: &mut App, picked, _| {
        if picked == Some("replace") {
            replace(s, &id);
        }
    });
}

/// Opens the meeting's folder in the file manager.
pub fn show_in_folder(s: &mut App, _: &mut Tx) {
    let Some(dir) = s.open().and_then(|m| m.dir.clone()) else {
        return s.say("This meeting is made up, so it has no folder.");
    };
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    if let Err(e) = std::process::Command::new(opener).arg(&dir).spawn() {
        s.say(format!("Couldn’t open {}: {e}", dir.display()));
    }
}

/// The rarer things to do with the open meeting.
pub fn more(s: &mut App, tx: &mut Tx) {
    let Some(m) = s.open() else { return };
    let id = m.id.clone();
    let idle = !m.working() && !s.is_recording(&id);
    let kept = m.kept;
    let (has_notes, has_transcript) = (!m.markdown.trim().is_empty(), !m.transcript.is_empty());
    let menu = PopupMenu::new()
        .item(PopupItem::new("copy-notes", "Copy Notes").enabled(has_notes))
        .item(PopupItem::new("copy-both", "Copy Notes and Transcript").enabled(has_notes || has_transcript))
        .item(PopupItem::new("copy-transcript", "Copy Transcript").enabled(has_transcript))
        .item(PopupItem::new("save", "Save as Markdown…").enabled(has_notes || has_transcript))
        .item(PopupItem::new("folder", "Show in Folder").enabled(m.dir.is_some()))
        .separator()
        .item(PopupItem::new("again", "Write Up Again").enabled(idle && m.stage == Stage::Done))
        .separator()
        .item(PopupItem::new("keep", "Keep from Assistants").checked(kept))
        .separator()
        .item(PopupItem::new("trash", "Move to Trash").enabled(idle));
    tx.popup_menu(menu, "more", move |s: &mut App, picked, tx| match picked {
        Some("copy-notes") => copy_notes(s, tx),
        Some("copy-both") => copy_notes_and_transcript(s, tx),
        Some("save") => save_markdown(s, tx),
        Some("folder") => show_in_folder(s, tx),
        Some("copy-transcript") => {
            if let Some(text) = s.transcript_text() {
                tx.copy(text);
                s.say("Transcript copied");
            }
        }
        Some("again") => unless_edited(s, tx, &id, "more", App::write_up_again),
        Some("keep") => s.keep_from_assistants(&id, !kept),
        Some("trash") => s.trash(&id),
        _ => {}
    });
}

/// Records the call Runola just noticed.
pub fn record_offer(s: &mut App, tx: &mut Tx) {
    new_meeting(s, tx);
}

pub fn dismiss_offer(s: &mut App, _: &mut Tx) {
    s.offer = None;
}

pub fn open_settings(s: &mut App, _: &mut Tx) {
    // The file as written, so a key that only lives in the environment is never saved.
    let (config, problem) = match &s.engine {
        Some(_) => match Config::load_file() {
            Ok(config) => (config, None),
            Err(e) => (
                Config::default(),
                Some(format!("The settings file couldn’t be read, so saving will replace it: {e:#}")),
            ),
        },
        None => (Config::default(), None),
    };
    let microphones = match &s.engine {
        Some(_) => {
            runola_core::capture::microphones().unwrap_or_default().into_iter().map(|m| (m.id, m.name)).collect()
        }
        None => crate::fixtures::microphones(),
    };
    let opening = match &s.engine {
        Some(_) => crate::ui::assistants::opening(&config),
        None => crate::fixtures::assistants(),
    };
    s.settings = Some(SettingsDraft {
        page: crate::app::Page::Recording,
        assistants: opening.assistants,
        access: opening.access,
        clients: opening.clients,
        other: false,
        activity: opening.activity,
        autostart: opening.autostart,
        cli: opening.cli,
        soniox_key: TextEdit::new(config.stt.soniox.api_key),
        notes_url: TextEdit::new(config.notes.base_url),
        notes_model: TextEdit::new(config.notes.model),
        notes_key: TextEdit::new(config.notes.api_key),
        local: config.stt.engine == SttEngine::Local,
        microphone: config.capture.microphone,
        microphones,
        problem,
    });
}

/// The menu id that stands for "whatever the system's default microphone is". Menu ids can't
/// be empty, and no real device id looks like this.
const SYSTEM_DEFAULT: &str = "runola:system-default";

/// Offers the microphones to choose from.
pub fn pick_microphone(s: &mut App, tx: &mut Tx) {
    let Some(draft) = &s.settings else { return };
    let chosen = draft.microphone.clone();
    let mut menu =
        PopupMenu::new().item(PopupItem::new(SYSTEM_DEFAULT, "System default").checked(chosen.is_none())).separator();
    for (id, name) in &draft.microphones {
        menu = menu.item(PopupItem::new(id.clone(), name.clone()).checked(chosen.as_deref() == Some(id.as_str())));
    }
    tx.popup_menu(menu, "microphone", |s: &mut App, picked, _| {
        if let (Some(id), Some(draft)) = (picked, &mut s.settings) {
            draft.microphone = (id != SYSTEM_DEFAULT).then(|| id.to_string());
        }
    });
}

/// Saves the settings and closes the sheet. If saving fails the sheet stays, saying why.
pub fn close_settings(s: &mut App, _: &mut Tx) {
    let Some(draft) = &mut s.settings else { return };
    if s.engine.is_some() {
        let mut config = Config::load_file().unwrap_or_default();
        config.capture.microphone = draft.microphone.clone();
        config.stt.engine = if draft.local { SttEngine::Local } else { SttEngine::Soniox };
        config.stt.soniox.api_key = draft.soniox_key.text.trim().to_string();
        config.notes.base_url = draft.notes_url.text.trim().to_string();
        config.notes.model = draft.notes_model.text.trim().to_string();
        config.notes.api_key = draft.notes_key.text.trim().to_string();
        if let Err(e) = config.save() {
            draft.problem = Some(format!("Couldn’t save: {e:#}"));
            return;
        }
    }
    s.transcribes_here = s.engine.is_some() && crate::engine::Engine::transcribes_here();
    s.settings = None;
}

/// Moves the selection up or down the sidebar's list.
pub fn select_offset(s: &mut App, by: isize) {
    let ids: Vec<String> = s.visible().iter().map(|m| m.id.clone()).collect();
    if ids.is_empty() {
        return;
    }
    let at = s.selected.as_ref().and_then(|id| ids.iter().position(|i| i == id));
    let next = match at {
        Some(i) => (i as isize + by).clamp(0, ids.len() as isize - 1) as usize,
        None => 0,
    };
    s.select(&ids[next]);
}

pub fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.key == Key::Escape && s.settings.is_some() {
        close_settings(s, tx);
        return true;
    }
    // Space plays and pauses. It only gets here when no field has the keyboard.
    if matches!(&ev.key, Key::Text(t) if t == " ")
        && !ev.mods.ctrl
        && !ev.mods.cmd
        && s.open().is_some_and(|m| m.seconds > 0)
    {
        toggle_play(s, tx);
        return true;
    }
    // ⌘ with a character arrives as `Command`; Ctrl with one as `Text` carrying the modifier.
    let key = match &ev.key {
        Key::Command(c) => c.to_string(),
        Key::Text(t) if ev.mods.ctrl => t.to_lowercase(),
        _ => return false,
    };
    match key.as_str() {
        "k" => focus_filter(s, tx),
        "l" => toggle_transcript(s, tx),
        "n" => new_meeting(s, tx),
        "r" if ev.mods.shift => stop(s, tx),
        "c" if ev.mods.shift => copy_notes(s, tx),
        "," => open_settings(s, tx),
        "\\" => toggle_sidebar(s, tx),
        "1" => set_tab(s, tx, NotesTab::Enhanced),
        "2" => set_tab(s, tx, NotesTab::Mine),
        "e" if s.editing.is_none() => edit_notes(s, tx),
        _ => return false,
    }
    true
}
