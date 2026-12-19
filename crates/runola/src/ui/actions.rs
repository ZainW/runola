//! What the window can do, and the keys for it. On Linux, Ctrl stands in for ⌘.

use rune::{Key, KeyEvent, PopupItem, PopupMenu, TextEdit, Tx};
use runola_core::config::{Config, NotesProvider, SttEngine};
use runola_core::notes::local::Preset;
use runola_core::notes::plans::Plan;

use crate::app::{App, NotesTab, NotesVia, Page, Panel, SettingsDraft, Stage};
use crate::engine::Engine;
use crate::palette::ChoiceOption;
use crate::ui::shortcuts::{Now, is_chord};

pub fn toggle_sidebar(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.toggle_panel(Panel::Sidebar);
}

pub fn toggle_transcript(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.toggle_panel(Panel::Transcript);
}

/// Puts `panel` away if it is floating over the card, as a narrow window lets only one do.
fn put_away_floating(s: &mut App, panel: Panel) {
    if s.floating() == Some(panel) {
        s.peek = None;
    }
}

/// Shows the sidebar and puts the caret in its filter.
pub fn focus_filter(s: &mut App, tx: &mut Tx) {
    tx.instant();
    // A transcript floating over the card would keep the field's words for itself.
    put_away_floating(s, Panel::Transcript);
    if !s.showing(Panel::Sidebar) {
        s.show_panel(Panel::Sidebar);
    }
    tx.focus("filter", true);
    let end = s.filter.text.len();
    s.filter.set_selection(0, end);
}

/// ⌘F: with a meeting that has a transcript open, finds in it: the transcript shows, and the
/// caret goes to its find box with what is there selected. With none open, or one without a
/// transcript to look in, it is the sidebar's filter.
pub fn find_in_meeting(s: &mut App, tx: &mut Tx) {
    if !s.open().is_some_and(|m| !m.transcript.is_empty()) {
        return focus_filter(s, tx);
    }
    tx.instant();
    put_away_floating(s, Panel::Sidebar);
    if !s.showing(Panel::Transcript) {
        s.show_panel(Panel::Transcript);
    }
    tx.focus("transcript-find", true);
    let end = s.find.text.len();
    s.find.set_selection(0, end);
}

pub fn new_meeting(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.peek = None;
    s.start();
    if s.live.is_some() {
        tx.focus("pad", true);
    }
}

/// Writes the time so far, `[13:32] `, at the start of a new line of the notepad, or of the
/// line the caret is on when that is empty, and leaves the caret after it to keep typing.
pub fn mark_moment(s: &mut App, tx: &mut Tx) {
    if !can_mark(s) {
        return;
    }
    tx.instant();
    let marker = runola_core::doc::marked_at(u64::from(s.elapsed()) * 1000);
    mark_into(&mut s.pad, &marker);
    tx.focus("pad", true);
}

/// Whether the notepad can take a marker now: the recording meeting is the one in sight, nothing
/// is over it (a sheet, the palette, a name being typed), and the keyboard is in the notepad or
/// in no text field. Otherwise ⇧⌘M would write into a page that can't be seen, or take the
/// typing from the field that has it.
fn can_mark(s: &App) -> bool {
    let Some(live) = &s.live else { return false };
    s.selected.as_deref() == Some(live.id.as_str())
        && s.settings.is_none()
        && s.onboarding.is_none()
        && !s.whats_new
        && !s.shortcuts
        && s.palette.is_none()
        && s.person_rename.is_none()
        && s.renaming.is_none()
        && s.editing.is_none()
        && !(s.title.focused || s.filter.focused || s.find.focused)
}

/// Puts `marker` where [`mark_moment`] says, with the caret after it.
fn mark_into(pad: &mut TextEdit, marker: &str) {
    let at = pad.focus.min(pad.text.len());
    let start = pad.text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = pad.text[at..].find('\n').map_or(pad.text.len(), |i| at + i);
    if pad.text[start..end].trim().is_empty() {
        pad.set_selection(start, end);
        pad.insert(marker);
    } else {
        pad.set_caret(end);
        pad.insert(&format!("\n{marker}"));
    }
}

/// Asks for a recording made elsewhere and makes a meeting of it.
pub fn import_recording(s: &mut App, tx: &mut Tx) {
    tx.instant();
    if s.recording_or_starting() {
        return s.say("Stop recording first, then import.");
    }
    // The desktop portal matches its patterns by case, and cameras save `.MOV`.
    let upper: Vec<String> = runola_core::import::EXTENSIONS.iter().map(|e| e.to_uppercase()).collect();
    let extensions: Vec<&str> =
        runola_core::import::EXTENSIONS.iter().copied().chain(upper.iter().map(String::as_str)).collect();
    let options =
        rune::FileDialogOptions { title: "Import a recording".into(), directory: downloads(), ..Default::default() }
            .filter("Recordings and videos", &extensions);
    tx.open_file(options, |s: &mut App, picked, _| match picked {
        Ok(Some(file)) => {
            s.import(file);
        }
        Ok(None) => {}
        Err(e) => s.say(format!("Couldn’t show the file chooser: {e}")),
    });
}

/// Files dropped on the window: the first recording among them is imported.
pub fn import_dropped(s: &mut App, files: &[std::path::PathBuf], tx: &mut Tx) {
    tx.instant();
    s.dropping = false;
    let Some(first) = files.first() else { return };
    if s.import(first.clone()) && files.len() > 1 {
        s.say("One recording at a time: the first is being imported.");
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

pub fn stop_write_up(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.stop_write_up();
}

/// Writes up the open meeting, transcribing it on this computer this once.
pub fn write_up_here(s: &mut App, tx: &mut Tx) {
    tx.instant();
    if let Some(id) = s.selected.clone() {
        s.write_up_here(&id);
    }
}

pub fn set_tab(s: &mut App, tx: &mut Tx, tab: NotesTab) {
    tx.instant();
    s.tab = tab;
}

pub fn toggle_play(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.toggle_play();
}

/// How far the skip buttons and the arrow keys jump, in seconds.
pub const SKIP: f64 = 15.0;

pub fn skip_back(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.skip(-SKIP);
}

pub fn skip_forward(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.skip(SKIP);
}

pub fn cycle_speed(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.cycle_speed();
}

/// The transcript follows playback again, from where it is.
pub fn follow_again(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.follow_again();
}

/// Copies the open meeting's notes as Markdown, under its title and date.
pub fn copy_notes(s: &mut App, tx: &mut Tx) {
    let Some(m) = s.open().filter(|m| !m.markdown.trim().is_empty()) else { return };
    tx.copy(m.export(false).markdown());
    s.say("Notes copied");
}

/// Copies the open meeting's finished notes as plain text to paste into an email or a chat:
/// no times citing the transcript, no bold, no notes of your own, action items not done.
pub fn copy_notes_plain(s: &mut App, tx: &mut Tx) {
    let Some(m) = s.open() else { return };
    let items = crate::overview::items_of(m).items;
    let done = crate::overview::done_in(s, m, &items);
    let names: Vec<&str> = m.speakers.values().map(String::as_str).collect();
    let Some(recap) = m.export(false).recap(m.length_ms(), &names, Some(&done)) else { return };
    tx.copy(recap);
    s.say("Copied as plain text");
}

/// Copies the notes and then the transcript, as one Markdown document.
pub fn copy_notes_and_transcript(s: &mut App, tx: &mut Tx) {
    let Some(m) = s.open() else { return };
    tx.copy(m.export(true).markdown());
    s.say("Notes and transcript copied");
}

/// Copies the open meeting's transcript as plain lines.
pub fn copy_transcript(s: &mut App, tx: &mut Tx) {
    if let Some(text) = s.transcript_text() {
        tx.copy(text);
        s.say("Transcript copied");
    }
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
    s.tab = NotesTab::Notes;
    s.edit_notes();
    if s.editing.is_some() {
        tx.focus("notes-editor", true);
    }
}

pub fn finish_editing_notes(s: &mut App, tx: &mut Tx) {
    tx.instant();
    if s.finish_editing_notes().is_ok() {
        tx.blur();
    }
}

pub fn discard_note_edits(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.discard_note_edits();
}

/// Does `replace`, which writes the meeting's notes afresh, after asking first if you edited
/// them by hand. The menu opens from `anchor`.
pub fn unless_edited(s: &mut App, tx: &mut Tx, id: &str, anchor: &str, replace: impl Fn(&mut App, &str) + 'static) {
    unless_edited_as(s, tx, id, anchor, false, replace);
}

/// [`unless_edited`], asking in the palette's rows when `rows`.
fn unless_edited_as(
    s: &mut App,
    tx: &mut Tx,
    id: &str,
    anchor: &str,
    rows: bool,
    replace: impl Fn(&mut App, &str) + 'static,
) {
    // What is typed in the editor saves a moment after it is typed. It counts as an edit now.
    // If it can't be saved the reason is said, and nothing is replaced.
    if s.editing.as_ref().is_some_and(|e| e.id == id) && s.save_edited_notes().is_err() {
        return;
    }
    if !s.has_note_edits(id) {
        return replace(s, id);
    }
    if rows {
        let (id, options) = (id.to_string(), vec![("replace", "Replace my edits"), ("keep", "Keep my edits")]);
        let options = options
            .into_iter()
            .map(|(id, label)| ChoiceOption { id: id.into(), label: label.into(), checked: false })
            .collect();
        return crate::palette::open_choice(
            s,
            tx,
            "You edited these notes. Writing them again replaces your edits.",
            options,
            move |s: &mut App, _: &mut Tx, picked: &str| {
                if picked == "replace" {
                    replace(s, &id);
                }
            },
        );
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

/// Whether meeting `id` is at rest: there, with no write-up reading its folder, and not the
/// one being recorded.
fn at_rest(s: &App, id: &str) -> bool {
    s.meeting(id).is_some_and(|m| !m.working()) && !s.is_recording(id)
}

/// Whether meeting `id` can be written up from the start: at rest, finished, with its audio.
fn can_write_up_again(s: &App, id: &str) -> bool {
    at_rest(s, id) && s.meeting(id).is_some_and(|m| m.stage == Stage::Done && m.audio_removed.is_none())
}

/// Writes meeting `id` up from scratch, after asking first if you edited its notes.
pub fn write_up_again_of(s: &mut App, tx: &mut Tx, id: &str) {
    unless_edited(s, tx, id, "more", App::write_up_again);
}

/// Writes the meeting that is open as the palette's command is pressed up again, asking in
/// the palette's own rows: the keyboard is there already, and a menu hanging off the palette
/// would be two floating things.
pub fn write_up_again(s: &mut App, tx: &mut Tx) {
    if let Some(id) = s.selected.clone() {
        unless_edited_as(s, tx, &id, "more", true, App::write_up_again);
    }
}

/// Keeps meeting `id` from assistants, or lets them see it again.
pub fn toggle_keep_of(s: &mut App, id: &str) {
    if let Some(kept) = s.meeting(id).map(|m| m.kept) {
        s.keep_from_assistants(id, !kept);
    }
}

/// Keeps meeting `id` from assistants (or lets them see it) as `keep`, if it isn't so already.
pub fn set_keep_of(s: &mut App, id: &str, keep: bool) {
    if s.meeting(id).is_some_and(|m| m.kept != keep) {
        s.keep_from_assistants(id, keep);
    }
}

/// [`toggle_keep_of`] the meeting that is open as it is pressed.
pub fn toggle_keep(s: &mut App, _: &mut Tx) {
    if let Some(id) = s.selected.clone() {
        toggle_keep_of(s, &id);
    }
}

/// Whether meeting `id` still has its recording.
fn has_audio(s: &App, id: &str) -> bool {
    s.meeting(id).is_some_and(|m| m.audio_removed.is_none())
}

/// Keeps meeting `id`'s recording however long Settings says recordings stay, or lets it follow
/// the setting again.
pub fn toggle_keep_recording_of(s: &mut App, id: &str) {
    if let Some(kept) = s.meeting(id).map(|m| m.keep_audio) {
        s.keep_recording(id, !kept);
    }
}

/// Keeps meeting `id`'s recording (or lets it follow Settings) as `keep`, if it isn't so already.
pub fn set_keep_recording_of(s: &mut App, id: &str, keep: bool) {
    if s.meeting(id).is_some_and(|m| m.keep_audio != keep) {
        s.keep_recording(id, keep);
    }
}

/// [`toggle_keep_recording_of`] the meeting that is open as it is pressed.
pub fn toggle_keep_recording(s: &mut App, _: &mut Tx) {
    if let Some(id) = s.selected.clone() {
        toggle_keep_recording_of(s, &id);
    }
}

/// Moves the open meeting to the Trash.
pub fn trash_open(s: &mut App, _: &mut Tx) {
    if let Some(id) = s.open().map(|m| m.id.clone()) {
        s.trash(&id);
    }
}

/// The rarer things to do with the open meeting.
pub fn more(s: &mut App, tx: &mut Tx) {
    meeting_menu(s, tx, "more".into());
}

/// The same things, for a meeting right-clicked in the sidebar: it opens, as a click would,
/// and the menu opens where the click was.
pub fn sidebar_menu(s: &mut App, tx: &mut Tx, id: &str, at: rune::PointerPress) {
    s.select(id);
    meeting_menu(s, tx, at.into());
}

/// Puts the caret in the open meeting's title, with the title selected.
pub fn rename_open(s: &mut App, tx: &mut Tx) {
    let end = s.title.text.len();
    s.title.set_selection(0, end);
    tx.focus("title", true);
}

fn meeting_menu(s: &mut App, tx: &mut Tx, anchor: rune::PopupAnchor) {
    let Some(m) = s.open() else { return };
    let id = m.id.clone();
    let idle = !m.working() && !s.is_recording(&id);
    let kept = m.kept;
    let keep_audio = m.keep_audio;
    let audio = m.audio_removed.is_none();
    let (has_notes, has_transcript) = (!m.markdown.trim().is_empty(), !m.transcript.is_empty());
    // The title can be changed while recording, but not while a write-up reads the folder.
    let renamable = !m.working();
    let menu = PopupMenu::new()
        .item(PopupItem::new("rename", "Rename…").enabled(renamable))
        .separator()
        .item(PopupItem::new("copy-notes", "Copy Notes").enabled(has_notes))
        .item(PopupItem::new("copy-both", "Copy Notes and Transcript").enabled(has_notes || has_transcript))
        .item(PopupItem::new("copy-plain", "Copy as Plain Text").enabled(has_notes))
        .item(PopupItem::new("copy-transcript", "Copy Transcript").enabled(has_transcript))
        .item(PopupItem::new("save", "Save as Markdown…").enabled(has_notes || has_transcript))
        .item(PopupItem::new("folder", "Show in Folder").enabled(m.dir.is_some()))
        .separator()
        // From the start means transcribing again, which needs the recording.
        .item(PopupItem::new("again", "Write Up Again").enabled(idle && m.stage == Stage::Done && audio))
        .item(PopupItem::new("template", "Notes For…").enabled(idle))
        .separator();
    // Only a meeting that still has its audio has one to keep.
    let menu = if audio {
        let menu = menu.item(PopupItem::new("keep-audio", "Keep This Recording").checked(keep_audio).enabled(idle));
        // The setting can change later, so the item shows; this says what it does for now.
        let menu = match s.keep_audio.days() {
            None => menu.item(PopupItem::new("forever", "Recordings are kept forever now").enabled(false)),
            Some(_) => menu,
        };
        menu.separator()
    } else {
        menu
    };
    let menu = menu
        .item(PopupItem::new("keep", "Keep from Assistants").checked(kept))
        .separator()
        .item(PopupItem::new("trash", "Move to Trash").enabled(idle));
    // The menu is for this meeting. If another is open by the time something is picked, the
    // things that act on whichever is open do nothing, and the rest act on this one if they
    // still apply to it.
    tx.popup_menu(menu, anchor, move |s: &mut App, picked, tx| match picked {
        Some(_)
            if s.selected.as_deref() != Some(id.as_str())
                && !matches!(picked, Some("again" | "template" | "keep" | "trash")) => {}
        Some("rename") => rename_open(s, tx),
        Some("copy-notes") => copy_notes(s, tx),
        Some("copy-both") => copy_notes_and_transcript(s, tx),
        Some("copy-plain") => copy_notes_plain(s, tx),
        Some("save") => save_markdown(s, tx),
        Some("folder") => show_in_folder(s, tx),
        Some("copy-transcript") => copy_transcript(s, tx),
        Some("again") if can_write_up_again(s, &id) => write_up_again_of(s, tx, &id),
        Some("template") if at_rest(s, &id) => pick_meeting_template_of(s, tx, &id),
        // What the menu showed decides: checked was shown, so unchecking is what was asked,
        // even if the command line changed it while the menu was open.
        Some("keep") if s.meeting(&id).is_some() => set_keep_of(s, &id, !kept),
        Some("keep-audio") if at_rest(s, &id) && has_audio(s, &id) => set_keep_recording_of(s, &id, !keep_audio),
        Some("trash") if at_rest(s, &id) => s.trash(&id),
        _ => {}
    });
}

/// Tries to save the notes kept in buffer `uid` now.
pub fn retry_unsaved(s: &mut App, tx: &mut Tx, uid: &str) {
    tx.instant();
    s.retry_unsaved_now(uid);
}

/// Copies what is in buffer `uid`, so it can be put anywhere.
pub fn copy_unsaved(s: &mut App, tx: &mut Tx, uid: &str) {
    if let Some(text) = s.current_unsaved_text(uid) {
        tx.copy(text);
        s.say("Notes copied");
    }
}

/// Puts the question before discarding buffer `uid` on the page, or takes it away.
pub fn ask_discard_unsaved(s: &mut App, tx: &mut Tx, uid: &str, asking: bool) {
    tx.instant();
    if let Some(u) = s.unsaved.get_mut(uid) {
        u.asking_discard = asking;
    }
}

/// Throws buffer `uid` away, after it was asked.
pub fn discard_unsaved(s: &mut App, tx: &mut Tx, uid: &str) {
    tx.instant();
    s.discard_unsaved(uid);
    if s.view == crate::app::View::Unsaved(uid.to_string()) {
        s.show_view(crate::app::View::Meetings);
    }
}

/// Makes a meeting of the notes in buffer `uid`, whose own meeting is gone.
pub fn save_unsaved_as_new(s: &mut App, tx: &mut Tx, uid: &str) {
    tx.instant();
    s.save_unsaved_as_new(uid);
}

/// Records the call Runola just noticed.
pub fn record_offer(s: &mut App, tx: &mut Tx) {
    new_meeting(s, tx);
}

pub fn dismiss_offer(s: &mut App, _: &mut Tx) {
    s.take_offer();
}

pub fn open_settings(s: &mut App, tx: &mut Tx) {
    open_settings_at(s, tx, Page::Recording);
}

/// Opens Settings on `page`.
pub fn open_settings_at(s: &mut App, _: &mut Tx, page: Page) {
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
    let library = match &s.engine {
        Some(engine) => engine.library_root().to_path_buf(),
        None => crate::app::library_or_default(&config),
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
    // A look at the options is when models nothing uses any more are cleared out.
    let freed = if s.engine.is_some() { Engine::remove_retired_models() } else { 0 };
    s.settings = Some(SettingsDraft {
        page,
        assistants: opening.assistants,
        access: opening.access,
        clients: opening.clients,
        other: false,
        activity: opening.activity,
        autostart: opening.autostart,
        cli: opening.cli,
        soniox_key: TextEdit::new(config.stt.soniox.api_key.clone()),
        notes_url: TextEdit::new(config.notes.base_url.clone()),
        notes_model: TextEdit::new(config.notes.model.clone()),
        notes_key: TextEdit::new(config.notes.api_key.clone()),
        notes: match &s.engine {
            Some(_) => crate::ui::settings::notes_opening(&config),
            None => crate::fixtures::notes(),
        },
        local: config.stt_engine() == SttEngine::Local,
        local_model: config.stt.local.model,
        language: config.stt.local.language.clone(),
        library: library.clone(),
        library_was: library,
        microphone: config.capture.microphone.clone(),
        microphones,
        recording: crate::app::RecordingDraft::of(&config.capture),
        live: config.stt.local.live,
        live_download: if s.engine.is_some() { crate::engine::Engine::rough_download() } else { 0 },
        live_fetch: s.engine.as_ref().map(crate::engine::Engine::rough_fetch).unwrap_or_default(),
        model_download: if s.engine.is_some() { Engine::model_download(config.stt.local.model) } else { 0 },
        model_fetch: s.engine.as_ref().map(|e| e.model_fetch(config.stt.local.model)).unwrap_or_default(),
        freed,
        problem,
    });
    if freed > 0 {
        s.say(format!(
            "Removed Cohere Transcribe 03-2026, which Transcribe 2 replaces, and freed {}.",
            runola_core::retention::size(freed)
        ));
    }
    crate::ui::settings::measure(s);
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

/// The menu id for OpenCode's own default model.
const OPENCODE_DEFAULT: &str = "runola:opencode-default";

/// Offers who can write the notes, saying which of those on this computer are running.
pub fn pick_notes_via(s: &mut App, tx: &mut Tx) {
    let Some(draft) = &s.settings else { return };
    let notes = &draft.notes;
    let state = |up: Option<bool>| match up {
        Some(true) => " (running)",
        Some(false) => " (not running)",
        None => "",
    };
    let found = notes.found.as_ref();
    let mut menu = PopupMenu::new();
    for plan in Plan::ALL {
        let app = found.map(|f| f.plan(plan));
        let state = match app {
            None => "",
            Some(None) => " (not installed)",
            Some(Some(app)) if app.signed_in == Some(false) => " (not signed in)",
            Some(Some(_)) => "",
        };
        menu = menu.item(
            PopupItem::new(format!("plan:{}", plan.id()), format!("Your {} plan{state}", plan.name()))
                .checked(notes.via == NotesVia::Plan(plan)),
        );
    }
    menu = menu.separator().item(
        PopupItem::new("opencode", format!("OpenCode on this computer{}", state(found.map(|f| f.opencode.is_ok()))))
            .checked(notes.via == NotesVia::OpenCode),
    );
    for preset in Preset::ALL {
        if preset == Preset::Zen {
            menu = menu.separator();
        }
        let up = preset.is_local().then(|| found.map(|f| f.server(preset).is_some())).flatten();
        menu = menu.item(
            PopupItem::new(format!("{preset:?}"), format!("{}{}", preset.name(), state(up)))
                .checked(notes.via == NotesVia::Endpoint(preset)),
        );
    }
    tx.popup_menu(menu, "notes-via", |s: &mut App, picked, _| {
        let (Some(picked), Some(draft)) = (picked, &mut s.settings) else { return };
        draft.notes.picked = true;
        if picked == "opencode" {
            draft.notes.via = NotesVia::OpenCode;
            return;
        }
        if let Some(plan) = picked.strip_prefix("plan:").and_then(Plan::from_id) {
            if draft.notes.via != NotesVia::Plan(plan) {
                // The model recommended for notes stands in until one is chosen.
                let app = draft.notes.found.as_ref().and_then(|f| f.plan(plan));
                draft.notes.plan_model = app.and_then(|a| a.recommended()).map(|m| m.id.clone()).unwrap_or_default();
            }
            draft.notes.via = NotesVia::Plan(plan);
            return;
        }
        let Some(preset) = Preset::ALL.into_iter().find(|p| format!("{p:?}") == picked) else { return };
        draft.notes.via = NotesVia::Endpoint(preset);
        if preset != Preset::Custom {
            draft.notes_url = TextEdit::new(preset.base_url());
        } else if Preset::of(&draft.notes_url.text) != Preset::Custom {
            draft.notes_url = TextEdit::new("");
        }
        // A model server here offers its own models; the first stands in until one is chosen.
        let server = draft.notes.found.as_ref().and_then(|f| f.server(preset));
        if let Some(server) = server
            && server.model(draft.notes_model.text.trim()).is_none()
            && let Some(first) = server.models.first()
        {
            draft.notes_model = TextEdit::new(first.id.clone());
        } else if matches!(preset, Preset::Zen | Preset::Go) && draft.notes_model.text.trim().is_empty() {
            draft.notes_model = TextEdit::new(runola_core::notes::DEFAULT_MODEL);
        }
    });
}

/// Offers the models of whoever writes the notes: OpenCode's (its default first), or a model
/// server's here.
pub fn pick_notes_model(s: &mut App, tx: &mut Tx) {
    let Some(draft) = &s.settings else { return };
    let notes = &draft.notes;
    let Some(found) = &notes.found else { return };
    let menu = match notes.via {
        NotesVia::OpenCode => {
            let Ok((_, catalog)) = &found.opencode else { return };
            let default = catalog.default.as_ref().map_or_else(String::new, |m| format!(" ({})", m.name));
            let mut menu = PopupMenu::new()
                .item(
                    PopupItem::new(OPENCODE_DEFAULT, format!("OpenCode’s default{default}"))
                        .checked(notes.opencode_model.is_empty()),
                )
                .separator();
            for model in &catalog.models {
                let key = model.key();
                let checked = key == notes.opencode_model;
                menu = menu.item(PopupItem::new(key, format!("{} · {}", model.name, model.provider)).checked(checked));
            }
            menu
        }
        NotesVia::Plan(plan) => {
            let Some(app) = found.plan(plan) else { return };
            PopupMenu::new().items(app.models.iter().enumerate().map(|(i, m)| {
                let name = if m.id.is_empty() { format!("{}’s default", plan.app()) } else { m.name.clone() };
                let title = if i == 0 { format!("{name} (recommended)") } else { name };
                let id = if m.id.is_empty() { OPENCODE_DEFAULT.to_string() } else { m.id.clone() };
                PopupItem::new(id, title).checked(m.id == notes.plan_model)
            }))
        }
        NotesVia::Endpoint(preset) => {
            let Some(server) = found.server(preset) else { return };
            let chosen = draft.notes_model.text.trim();
            PopupMenu::new().items(server.models.iter().map(|m| {
                let title = match m.context {
                    Some(context) => format!("{} · {}k context", m.id, context / 1000),
                    None => m.id.clone(),
                };
                PopupItem::new(m.id.clone(), title).checked(m.id == chosen)
            }))
        }
    };
    tx.popup_menu(menu, "notes-model", |s: &mut App, picked, _| {
        let (Some(picked), Some(draft)) = (picked, &mut s.settings) else { return };
        draft.notes.picked = true;
        match draft.notes.via {
            NotesVia::OpenCode if picked == OPENCODE_DEFAULT => draft.notes.opencode_model.clear(),
            NotesVia::OpenCode => draft.notes.opencode_model = picked.to_string(),
            NotesVia::Endpoint(_) => draft.notes_model = TextEdit::new(picked),
            NotesVia::Plan(_) if picked == OPENCODE_DEFAULT => draft.notes.plan_model.clear(),
            NotesVia::Plan(_) => draft.notes.plan_model = picked.to_string(),
        }
    });
}

/// Offers the kinds of meeting notes can be written for.
pub fn pick_template(s: &mut App, tx: &mut Tx) {
    let Some(draft) = &s.settings else { return };
    let chosen = draft.notes.template.clone();
    let menu = PopupMenu::new().items(
        draft.notes.templates.iter().map(|(id, name)| PopupItem::new(id.clone(), name.clone()).checked(*id == chosen)),
    );
    tx.popup_menu(menu, "notes-template", |s: &mut App, picked, _| {
        if let (Some(id), Some(draft)) = (picked, &mut s.settings) {
            draft.notes.template = id.to_string();
        }
    });
}

/// The menu id for following the kind Settings chooses.
const SETTINGS_TEMPLATE: &str = "runola:settings-template";

/// Offers the kinds of meeting this one's notes can be written for. Choosing writes them again.
///
/// This is the palette's command, so the kinds are rows of the palette, on every platform.
pub fn pick_meeting_template(s: &mut App, tx: &mut Tx) {
    if let Some(id) = s.selected.clone() {
        pick_template_as(s, tx, &id, true);
    }
}

/// [`pick_meeting_template`] for meeting `id`, as the meeting's menu opens it.
pub fn pick_meeting_template_of(s: &mut App, tx: &mut Tx, id: &str) {
    pick_template_as(s, tx, id, false);
}

fn pick_template_as(s: &mut App, tx: &mut Tx, id: &str, rows: bool) {
    let Some(m) = s.meeting(id) else { return };
    let (id, chosen) = (m.id.clone(), m.template.clone());
    let chosen_by = chosen.clone();
    let dir = runola_core::notes::templates::dir();
    let all = runola_core::notes::templates::all(dir.as_deref());
    let default = match &s.engine {
        Some(_) => Config::load_file().map(|c| c.notes.template).unwrap_or_default(),
        None => runola_core::notes::templates::GENERAL.to_string(),
    };
    let default_name = all.iter().find(|t| t.id == default).map_or("General", |t| t.name.as_str());
    let mut menu = PopupMenu::new()
        .item(PopupItem::new(SETTINGS_TEMPLATE, format!("As in Settings ({default_name})")).checked(chosen.is_none()))
        .separator();
    for t in &all {
        menu =
            menu.item(PopupItem::new(t.id.clone(), t.name.clone()).checked(chosen.as_deref() == Some(t.id.as_str())));
    }
    let choose = move |s: &mut App, tx: &mut Tx, picked: &str| {
        let template = (picked != SETTINGS_TEMPLATE).then(|| picked.to_string());
        if template != chosen {
            unless_edited_as(s, tx, &id, "more", rows, move |s: &mut App, id: &str| {
                s.set_template(id, template.clone())
            });
        }
    };
    if rows {
        let mut list = vec![ChoiceOption {
            id: SETTINGS_TEMPLATE.into(),
            label: format!("As in Settings ({default_name})"),
            checked: chosen_by.is_none(),
        }];
        for t in &all {
            list.push(ChoiceOption {
                id: t.id.clone(),
                label: t.name.clone(),
                checked: chosen_by.as_deref() == Some(t.id.as_str()),
            });
        }
        return crate::palette::open_choice(s, tx, "Notes for…", list, choose);
    }
    tx.popup_menu(menu, "more", move |s: &mut App, picked, tx| {
        if let Some(picked) = picked {
            choose(s, tx, picked);
        }
    });
}

/// Saves the settings and closes the sheet. If saving fails the sheet stays, saying why.
/// Looks for a new version now.
pub fn check_for_updates(s: &mut App, _: &mut Tx) {
    if let Some(line) = s.updater.check_now() {
        s.say(line);
    }
}

/// Puts a downloaded version in place, then starts it as this one quits. Not mid-recording: the
/// meeting would be cut off.
pub fn restart_to_update(s: &mut App, tx: &mut Tx) {
    let Some(staged) = s.updater.ready().cloned() else { return };
    if s.recording_or_starting() {
        return s.say("Stop recording first, then restart to update.");
    }
    if s.engine.is_none() {
        return s.say("This is a preview: nothing is updated.");
    }
    if !s.can_quit_with_notes() {
        return;
    }
    if let Err(e) = runola_core::update::install(&staged) {
        return s.say(format!("{e:#}"));
    }
    match runola_core::update::start_installed(&crate::restart_args()) {
        Ok(()) => tx.quit(),
        Err(e) => s.say(format!("Runola {} is in place, but {e:#}. Quit and open it again.", staged.version)),
    }
}

pub fn close_settings(s: &mut App, _: &mut Tx) {
    let Some(draft) = &s.settings else { return };
    // Compared with the folder at opening, not the engine's, so a retry after a failed save
    // still saves the folder already moved to.
    let library = draft.library.clone();
    let moved = library != draft.library_was;
    // Notes that couldn't be saved can't be saved into another folder either: say so first.
    let changing = s.engine.as_ref().is_some_and(|engine| engine.library_root() != library.as_path());
    if changing && !s.unsaved.is_empty() && !std::mem::take(&mut s.library_move_confirmed) {
        let titles: Vec<String> = s
            .unsaved
            .values()
            .map(|u| if u.title.is_empty() { "a meeting".to_string() } else { u.title.clone() })
            .collect();
        s.confirm = Some(crate::ui::confirm::Confirm::new(
            "Change the meetings folder?",
            format!(
                "The notes you typed in {} couldn’t be saved yet. They stay in Runola, on Home, but they can’t be saved into the new folder. Copy or discard them there.",
                crate::ui::confirm::list(&titles)
            ),
            "Change folder",
            |s: &mut App, tx: &mut Tx| {
                s.library_move_confirmed = true;
                close_settings(s, tx);
            },
        ));
        return;
    }
    if let Err(why) = s.move_library(&library) {
        if let Some(draft) = &mut s.settings {
            draft.problem = Some(why);
        }
        return;
    }
    let Some(draft) = &mut s.settings else { return };
    // Whether the rough transcript is on now; without an engine, as the sheet says.
    let mut rough = draft.live && draft.local;
    if s.engine.is_some() {
        let mut config = Config::load_file().unwrap_or_default();
        if moved {
            config.library = Some(library);
        }
        config.capture.microphone = draft.microphone.clone();
        config.stt.engine = if draft.local { SttEngine::Local } else { SttEngine::Soniox };
        config.stt.local.model = draft.local_model;
        config.stt.local.language = draft.language.clone();
        config.stt.local.live = draft.live;
        config.stt.soniox.api_key = draft.soniox_key.text.trim().to_string();
        config.notes.base_url = draft.notes_url.text.trim().to_string();
        config.notes.model = draft.notes_model.text.trim().to_string();
        config.notes.api_key = draft.notes_key.text.trim().to_string();
        let notes = &draft.notes;
        // Left unset, who writes keeps following what runs here.
        if !(notes.auto && !notes.picked) {
            config.notes.provider = Some(match notes.via {
                NotesVia::OpenCode => NotesProvider::Opencode,
                NotesVia::Endpoint(_) => NotesProvider::Endpoint,
                NotesVia::Plan(_) => NotesProvider::Plan,
            });
        }
        if let NotesVia::Plan(plan) = notes.via {
            config.notes.plan = plan.id().to_string();
            config.notes.plan_model = notes.plan_model.clone();
        }
        config.notes.opencode_model = notes.opencode_model.clone();
        config.notes.template = notes.template.clone();
        if let Err(e) = config.save() {
            draft.problem = Some(format!("Couldn’t save: {e:#}"));
            return;
        }
        rough = config.live_transcript();
        s.keep_audio = config.capture.keep_audio;
    }
    s.transcribes_here = s.engine.is_some() && crate::engine::Engine::transcribes_here();
    s.models_here = s.engine.is_some() && crate::engine::Engine::local_models_present();
    s.settings = None;
    // Turned off during a call, it stops now. Turned on, it starts with the next call.
    if !rough {
        if let Some(engine) = &mut s.engine {
            engine.stop_rough();
        }
        if let Some(live) = &mut s.live {
            (live.rough, live.rough_away) = (None, None);
        }
    }
}

/// Moves the selection up or down the sidebar's list. A meeting the filter found in what was
/// said opens at that line.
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
    open_from_list(s, &ids[next], false);
}

/// Opens a meeting picked in the sidebar: at the line the filter found, while it filters.
/// `float` as for [`crate::palette::jump`]: true for a press, false for the arrow keys.
pub fn open_from_list(s: &mut App, id: &str, float: bool) {
    let line = s.hit_lines.get(id).copied().filter(|_| s.filter_current() && !s.filter.text.trim().is_empty());
    match line {
        Some(line) if s.selected.as_deref() != Some(id) => crate::palette::jump(s, id, Some(line), float),
        _ => s.select(id),
    }
}

/// A meeting pressed in the sidebar's list. A sidebar floating over the card goes once it has
/// done its job; a transcript floated to show the line the filter found stays, and keeps the
/// keyboard. Returns whether the list should have it.
pub fn pick_from_list(s: &mut App, id: &str) -> bool {
    open_from_list(s, id, true);
    if s.floating() == Some(Panel::Sidebar) {
        s.peek = None;
    }
    s.floating() != Some(Panel::Transcript)
}

/// ⌘Z while the toast offers Undo: the toast is drawn above a sheet, and its key works there.
fn undo_chord(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.undo.is_none() || ev.mods.shift || chord_key(ev).as_deref() != Some("z") {
        return false;
    }
    if !tx.key_repeat() {
        tx.instant();
        s.undo();
    }
    true
}

/// What the keys do while something modal is open, which is only what that thing needs: `None`
/// when nothing is, and the window's shortcuts go on. A menu, a sheet or the palette's choice
/// answers its own keys (the kit's menu takes arrows, Enter, Space, typeahead and Tab itself)
/// and Escape; no application shortcut acts behind it. The palette's search is the one thing a
/// shortcut can still reach: that closes it first, and is handled below.
fn modal_keys(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> Option<bool> {
    let escape = ev.key == Key::Escape;
    // An open menu is the topmost thing: Escape closes it before the sheet or palette under it.
    if crate::ui::menu::is_open(s) {
        return Some(escape && crate::ui::menu::dismiss(s, tx));
    }
    // A question over the window is above any sheet under it.
    if s.confirm.is_some() {
        if escape {
            crate::ui::confirm::cancel(s, tx);
            return Some(true);
        }
        return Some(false);
    }
    if s.onboarding.is_some() {
        // The walkthrough is modal: shortcuts wait until it is done; its key field still types.
        if escape {
            tx.instant();
            crate::ui::onboarding::skip(s, tx);
            return Some(true);
        }
        return Some(false);
    }
    if s.whats_new || s.shortcuts {
        if undo_chord(s, ev, tx) {
            return Some(true);
        }
        if escape {
            if s.whats_new {
                crate::ui::whats_new::close(s, tx);
            } else {
                crate::ui::shortcuts::close(s, tx);
            }
            return Some(true);
        }
        return Some(false);
    }
    if s.settings.is_some() {
        if undo_chord(s, ev, tx) {
            return Some(true);
        }
        if escape {
            tx.instant();
            // A question asked inside the sheet goes first.
            if !crate::ui::settings::dismiss_question(s) {
                close_settings(s, tx);
            }
            return Some(true);
        }
        return Some(false);
    }
    // Renaming someone everywhere asks first, as a dialog does: Enter renames, Escape doesn't.
    if s.person_rename.as_ref().is_some_and(|r| r.confirming) {
        if matches!(ev.key, Key::Escape | Key::Enter) {
            tx.instant();
            match ev.key {
                Key::Enter => s.confirm_person_rename(),
                _ => s.person_rename = None,
            }
            return Some(true);
        }
        return Some(false);
    }
    // A choice in the palette: ⌘K puts it away, and nothing else is a shortcut.
    if s.palette.as_ref().is_some_and(|p| p.choice.is_some()) {
        if chord_key(ev).as_deref() == Some("k") {
            crate::palette::close(s, tx);
            return Some(true);
        }
        return Some(false);
    }
    None
}

/// The character of a ⌘ (Ctrl off the Mac) chord, lowercase: ⌘ with one arrives as `Command`,
/// Ctrl with one as `Text` carrying the modifier.
fn chord_key(ev: &KeyEvent) -> Option<String> {
    match &ev.key {
        Key::Command(c) => Some(c.to_string()),
        Key::Text(t) if ev.mods.ctrl => Some(t.to_lowercase()),
        _ => None,
    }
}

pub fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if let Some(handled) = modal_keys(s, ev, tx) {
        return handled;
    }
    // The player's keys are for the player in sight, not behind the settings sheet or the
    // palette.
    let player_keys = s.palette.is_none();
    // Space plays and pauses. It only gets here when no field has the keyboard.
    if player_keys
        && matches!(&ev.key, Key::Text(t) if t == " ")
        && !ev.mods.ctrl
        && !ev.mods.cmd
        && s.open().is_some_and(|m| m.playable())
    {
        if !tx.key_repeat() {
            toggle_play(s, tx);
        }
        return true;
    }
    // The arrows skip 15 seconds, or with Shift go from turn to turn.
    if player_keys
        && matches!(ev.key, Key::Left | Key::Right)
        && !(ev.mods.ctrl || ev.mods.cmd || ev.mods.alt)
        && s.open().is_some_and(|m| m.playable())
    {
        let forward = ev.key == Key::Right;
        tx.instant();
        match (ev.mods.shift, forward) {
            (true, _) => s.step_turn(forward),
            (false, true) => s.skip(SKIP),
            (false, false) => s.skip(-SKIP),
        }
        return true;
    }
    // `?` is for the sheet of keys, when no field is taking the typing and nothing is over the page.
    if matches!(&ev.key, Key::Text(t) if t == "?")
        && !(ev.mods.ctrl || ev.mods.cmd || ev.mods.alt)
        && s.palette.is_none()
    {
        if !tx.key_repeat() {
            crate::ui::shortcuts::open(s, tx);
        }
        return true;
    }
    let Some(key) = chord_key(ev) else { return false };
    let now = Now { editing: s.editing.is_some(), undo: s.undo.is_some(), recording: s.recording_or_starting() };
    if !is_chord(&key, ev.mods.shift, now) {
        return false;
    }
    if tx.key_repeat() {
        return true;
    }
    // ⇧⌘M does nothing where the notepad can't take it, and closes nothing on the way.
    if key == "m" && !can_mark(s) {
        return true;
    }
    // A shortcut the palette's field doesn't take still arrives here, open or not: ⌘K closes
    // the palette, and anything else closes it first, so nothing changes behind it.
    if s.palette.is_some() {
        crate::palette::close(s, tx);
        if key == "k" {
            return true;
        }
    }
    match key.as_str() {
        "k" => crate::palette::open(s, tx),
        "f" if ev.mods.shift => focus_filter(s, tx),
        "f" => find_in_meeting(s, tx),
        "l" => toggle_transcript(s, tx),
        "n" => new_meeting(s, tx),
        "o" => import_recording(s, tx),
        "r" if ev.mods.shift => stop(s, tx),
        "c" if ev.mods.shift => copy_notes(s, tx),
        "," => {
            tx.instant();
            open_settings(s, tx);
        }
        "\\" => toggle_sidebar(s, tx),
        "1" => set_tab(s, tx, NotesTab::Notes),
        "2" => set_tab(s, tx, NotesTab::Mine),
        "m" if ev.mods.shift => mark_moment(s, tx),
        "e" if s.editing.is_none() => edit_notes(s, tx),
        "z" if s.undo.is_some() && !ev.mods.shift => {
            tx.instant();
            s.undo();
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Panel;
    use crate::ui::shortcuts::{TABLE, is_chord};
    use rune::Mods;

    /// A recording of meeting `id`, `base` seconds in.
    fn live(id: &str, base: f64) -> crate::app::Live {
        crate::app::Live {
            id: id.into(),
            base,
            since: 0.0,
            mic: 0.0,
            system: 0.0,
            source: None,
            problems: Vec::new(),
            call_ended: false,
            started_by: None,
            rough: None,
            rough_away: None,
            heard: Default::default(),
            alerts: Default::default(),
        }
    }

    /// What `on_key` makes of ⌘ and `key`, on a window in the state given.
    fn pressed(key: char, shift: bool, now: Now) -> bool {
        let Now { editing, undo, recording } = now;
        let mut app = App::default();
        if recording {
            app.live = Some(live("x", 0.0));
        }
        if editing {
            let (edit, saved) = (TextEdit::new("notes"), "notes".to_string());
            app.editing =
                Some(crate::app::NotesEdit { id: "x".into(), edit, before: saved.clone(), saved, was_edited: false });
        }
        if undo {
            app.undo = Some(crate::overview::Undo::Tick {
                id: "x".into(),
                index: 0,
                owner: None,
                text: String::new(),
                done: true,
            });
        }
        let mods = Mods { cmd: true, ctrl: true, shift, ..Mods::default() };
        let ev = KeyEvent { key: Key::Command(key), mods };
        on_key(&mut app, &ev, &mut Tx::default())
    }

    #[test]
    fn a_command_key_the_window_handles_is_in_the_table_of_shortcuts() {
        let keys = ('a'..='z').chain('0'..='9').chain(",.;/\\[]-=`'".chars());
        for key in keys {
            for (shift, editing, undo, recording) in [
                (false, false, false, false),
                (true, false, false, false),
                (false, true, true, false),
                (true, false, true, true),
                (false, false, false, true),
            ] {
                let now = Now { editing, undo, recording };
                if pressed(key, shift, now) {
                    assert!(
                        is_chord(&key.to_string(), shift, now),
                        "on_key handles ⌘{key} (shift {shift}) but the table of shortcuts lacks it"
                    );
                }
            }
        }
    }

    /// The window as it lies after ⌘F: a wide window, with the sidebar and transcript put away.
    fn after_command_f(open: Option<&str>, shift: bool) -> App {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.laid_out_at(1400.0);
        if let Some(id) = open {
            app.select(id);
        }
        app.transcript_visible = false;
        app.sidebar_visible = false;
        let mods = Mods { cmd: true, ctrl: true, shift, ..Mods::default() };
        assert!(on_key(&mut app, &KeyEvent { key: Key::Command('f'), mods }, &mut Tx::default()));
        app
    }

    #[test]
    fn command_f_finds_in_the_transcript_of_the_meeting_being_read() {
        let app = after_command_f(Some("roadmap"), false);
        assert!(app.showing(Panel::Transcript), "the transcript opens for the find box");
        assert!(!app.showing(Panel::Sidebar), "the sidebar's filter isn't the one asked for");
    }

    #[test]
    fn command_f_filters_the_list_with_no_meeting_open_or_none_with_a_transcript() {
        for open in [None, Some("retro")] {
            let app = after_command_f(open, false);
            assert!(app.showing(Panel::Sidebar), "{open:?}");
            assert!(!app.showing(Panel::Transcript), "{open:?}");
        }
    }

    #[test]
    fn in_a_narrow_window_each_find_puts_the_other_panel_away_before_taking_the_keyboard() {
        let press = |app: &mut App, shift: bool| {
            let mods = Mods { cmd: true, ctrl: true, shift, ..Mods::default() };
            assert!(on_key(app, &KeyEvent { key: Key::Command('f'), mods }, &mut Tx::default()));
        };
        // The sidebar beside the card, the transcript floating over it when called up.
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.laid_out_at(850.0);
        app.select("roadmap");
        app.transcript_visible = false;
        press(&mut app, false);
        assert_eq!(app.floating(), Some(Panel::Transcript));
        press(&mut app, true);
        assert_eq!(app.floating(), None, "its autofocused box would take the filter's typing");
        assert!(app.showing(Panel::Sidebar) && !app.showing(Panel::Transcript));
        press(&mut app, false);
        assert_eq!(app.floating(), Some(Panel::Transcript));
        // The transcript beside the card, the sidebar floating over it when called up.
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.laid_out_at(850.0);
        app.select("roadmap");
        app.sidebar_visible = false;
        press(&mut app, true);
        assert_eq!(app.floating(), Some(Panel::Sidebar));
        press(&mut app, false);
        assert_eq!(app.floating(), None, "its autofocused field would take the find's typing");
        assert!(app.showing(Panel::Transcript) && !app.showing(Panel::Sidebar));
    }

    #[test]
    fn command_shift_f_always_filters_the_list() {
        let app = after_command_f(Some("roadmap"), true);
        assert!(app.showing(Panel::Sidebar));
        assert!(!app.showing(Panel::Transcript));
    }

    #[test]
    fn copying_as_plain_text_says_so_for_finished_notes_and_does_nothing_without() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("roadmap");
        copy_notes_plain(&mut app, &mut Tx::default());
        assert_eq!(app.toast.as_ref().map(|(message, _)| message.as_str()), Some("Copied as plain text"));
        app.toast = None;
        app.select("retro");
        copy_notes_plain(&mut app, &mut Tx::default());
        assert!(app.toast.is_none(), "a meeting not written up has no notes to copy");
    }

    #[test]
    fn what_is_typed_in_the_editor_counts_as_an_edit_before_it_is_saved() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("roadmap");
        let replaced = std::rc::Rc::new(std::cell::Cell::new(false));
        let again = |app: &mut App| {
            let seen = replaced.clone();
            unless_edited(app, &mut Tx::default(), "roadmap", "more", move |_: &mut App, _: &str| seen.set(true));
        };
        // Nothing edited: it goes ahead.
        again(&mut app);
        assert!(replaced.replace(false));
        // Typed, and not saved yet: it asks first instead.
        app.edit_notes();
        app.editing.as_mut().unwrap().edit.insert("my own words");
        assert!(!app.meeting("roadmap").unwrap().edited, "the save lags the typing");
        again(&mut app);
        assert!(!replaced.get(), "writing again would have lost what was just typed");
        assert!(app.meeting("roadmap").unwrap().edited);
    }

    #[test]
    fn a_menu_for_one_meeting_acts_on_that_one_even_when_another_is_open() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("dana");
        assert!(at_rest(&app, "roadmap") && at_rest(&app, "dana") && !at_rest(&app, "gone"));
        assert!(can_write_up_again(&app, "roadmap"));
        assert!(!can_write_up_again(&app, "retro"), "not written up");
        toggle_keep_of(&mut app, "roadmap");
        assert!(app.meeting("roadmap").unwrap().kept && !app.meeting("dana").unwrap().kept);
        app.meeting_mut("roadmap").unwrap().stage = Stage::Writing;
        assert!(!at_rest(&app, "roadmap") && !can_write_up_again(&app, "roadmap"));
    }

    #[test]
    fn a_menu_sets_the_value_it_showed_not_the_opposite_of_what_is_now() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        // The menu was opened showing both unchecked; meanwhile the command line set both.
        app.meeting_mut("roadmap").unwrap().kept = true;
        app.meeting_mut("roadmap").unwrap().keep_audio = true;
        app.toast = None;
        set_keep_of(&mut app, "roadmap", true);
        set_keep_recording_of(&mut app, "roadmap", true);
        assert!(app.meeting("roadmap").unwrap().kept && app.meeting("roadmap").unwrap().keep_audio, "still on");
        assert!(app.toast.is_none(), "already so: nothing to do, nothing to say");
        // Shown checked and picked: it goes off, from whatever it is.
        set_keep_of(&mut app, "roadmap", false);
        set_keep_recording_of(&mut app, "roadmap", false);
        assert!(!app.meeting("roadmap").unwrap().kept && !app.meeting("roadmap").unwrap().keep_audio);
        set_keep_of(&mut app, "roadmap", false);
        assert!(!app.meeting("roadmap").unwrap().kept);
    }

    #[test]
    fn keeping_a_recording_marks_the_meeting_and_says_so() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("roadmap");
        assert!(has_audio(&app, "roadmap"));
        toggle_keep_recording(&mut app, &mut Tx::default());
        assert!(app.meeting("roadmap").unwrap().keep_audio && !app.meeting("roadmap").unwrap().kept);
        assert_eq!(app.toast.as_ref().map(|(m, _)| m.as_str()), Some("This recording is kept"));
        toggle_keep_recording_of(&mut app, "roadmap");
        assert!(!app.meeting("roadmap").unwrap().keep_audio);
        app.meeting_mut("dana").unwrap().audio_removed = Some(30);
        assert!(!has_audio(&app, "dana"));
    }

    #[test]
    fn while_something_modal_is_open_only_its_keys_act_and_no_shortcut_does() {
        type Cover = fn(&mut App);
        let covers: [(&str, Cover); 3] = [
            ("What's new", |a| a.whats_new = true),
            ("the shortcuts", |a| a.shortcuts = true),
            ("a choice in the palette", |a| {
                crate::palette::open_choice(a, &mut Tx::default(), "Notes for…", Vec::new(), |_, _, _| {});
            }),
        ];
        for (what, cover) in covers {
            let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
            app.select("roadmap");
            app.live = Some(live("roadmap", 812.0));
            app.pad = pad("- pricing??|");
            cover(&mut app);
            let shortcuts_open = app.shortcuts;
            for (key, shift) in [('m', true), ('r', true), ('n', false), ('l', false), (',', false), ('f', true)] {
                let mods = Mods { cmd: true, ctrl: true, shift, ..Mods::default() };
                assert!(
                    !on_key(&mut app, &KeyEvent { key: Key::Command(key), mods }, &mut Tx::default()),
                    "{what}: ⌘{key}"
                );
            }
            for key in [Key::Text("?".into()), Key::Right, Key::Text(" ".into())] {
                assert!(!on_key(&mut app, &KeyEvent { key, mods: Mods::default() }, &mut Tx::default()), "{what}");
            }
            assert!(app.live.is_some() && app.pad.text == "- pricing??", "{what}: nothing acted behind it");
            assert!(app.settings.is_none() && app.shortcuts == shortcuts_open, "{what}: nothing opened");
        }
        // Escape and, for the palette, ⌘K are the modal's own.
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        crate::palette::open_choice(&mut app, &mut Tx::default(), "Notes for…", Vec::new(), |_, _, _| {});
        let mods = Mods { cmd: true, ctrl: true, ..Mods::default() };
        assert!(on_key(&mut app, &KeyEvent { key: Key::Command('k'), mods }, &mut Tx::default()));
        assert!(app.palette.is_none(), "⌘K puts the choice away");
        app.shortcuts = true;
        assert!(on_key(&mut app, &KeyEvent { key: Key::Escape, mods: Mods::default() }, &mut Tx::default()));
        assert!(!app.shortcuts);
    }

    #[test]
    fn command_z_undoes_from_the_toast_while_a_sheet_is_open() {
        let tick = || crate::overview::Undo::Tick {
            id: "roadmap".into(),
            index: 0,
            owner: None,
            text: "confirm the margin".into(),
            done: false,
        };
        let z = KeyEvent { key: Key::Command('z'), mods: Mods { cmd: true, ctrl: true, ..Mods::default() } };
        for cover in
            [|a: &mut App| a.whats_new = true, |a: &mut App| a.shortcuts = true, |a: &mut App| crate::scene_settings(a)]
        {
            let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
            cover(&mut app);
            app.say_undoably("Marked done", tick());
            assert!(on_key(&mut app, &z, &mut Tx::default()), "the toast's key works over a sheet");
            assert!(app.undo.is_none() && app.toast.is_none(), "and it undid");
        }
        // With nothing to undo, it is the field's, and the sheet's key stays unhandled.
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.shortcuts = true;
        assert!(!on_key(&mut app, &z, &mut Tx::default()));
    }

    #[test]
    fn an_undo_for_a_meeting_that_was_removed_goes_with_it() {
        let tick = |id: &str| crate::overview::Undo::Tick {
            id: id.into(),
            index: 0,
            owner: None,
            text: "send it".into(),
            done: true,
        };
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.say_undoably("Marked done", tick("dana"));
        app.removed_from_library("roadmap");
        assert!(app.undo.is_some(), "another meeting's removal leaves it");
        app.removed_from_library("dana");
        assert!(app.undo.is_none() && app.toast.is_none(), "this one's takes it and its toast");
        // A rename that reached two meetings still undoes the other.
        let changed = |id: &str| runola_core::people::Changed { id: id.into(), ..Default::default() };
        let rename =
            crate::overview::Undo::Rename { to: "Priya".into(), changed: vec![changed("crit"), changed("kickoff")] };
        app.say_undoably("Renamed", rename);
        app.removed_from_library("crit");
        assert!(matches!(&app.undo, Some(crate::overview::Undo::Rename { changed, .. }) if changed.len() == 1));
        app.removed_from_library("kickoff");
        assert!(app.undo.is_none());
    }

    #[test]
    fn every_command_key_in_the_table_is_handled() {
        for e in TABLE {
            let Some(c) = e.chord else { continue };
            let key = c.key.chars().next().unwrap();
            let shift = c.shift == crate::ui::shortcuts::Shift::Held;
            let now = Now {
                undo: c.when == crate::ui::shortcuts::When::Undoable,
                recording: c.when == crate::ui::shortcuts::When::Recording,
                editing: false,
            };
            assert!(pressed(key, shift, now), "{} is listed, but on_key lets ⌘{key} through", e.label);
        }
    }

    #[test]
    fn the_shortcuts_are_known_so_the_palette_closes_before_them() {
        let idle = Now::default();
        for key in ["k", "f", "l", "n", "o", ",", "\\", "1", "2", "e"] {
            assert!(is_chord(key, false, idle), "{key}");
        }
        assert!(is_chord("r", true, idle) && is_chord("c", true, idle));
        // ⌘C, ⌘V and ⌘A are the field's; ⌘E is the editor's while editing; ⌘Z is the field's
        // unless the toast offers to undo.
        for key in ["c", "v", "a", "r", "x", "z"] {
            assert!(!is_chord(key, false, idle), "{key}");
        }
        assert!(!is_chord("e", false, Now { editing: true, ..idle }));
        let undo = Now { undo: true, ..idle };
        assert!(is_chord("z", false, undo) && !is_chord("z", true, undo));
        // ⇧⌘M marks a moment, which only a recording has.
        let recording = Now { recording: true, ..idle };
        assert!(is_chord("m", true, recording) && !is_chord("m", true, idle) && !is_chord("m", false, recording));
    }

    /// A notepad with `text`, the caret at the `|`.
    fn pad(text: &str) -> TextEdit {
        let caret = text.find('|').unwrap();
        let mut pad = TextEdit::new(text.replace('|', ""));
        pad.set_caret(caret);
        pad
    }

    #[test]
    fn a_marker_starts_a_new_line_after_the_one_being_written_and_leaves_the_caret_after_it() {
        let mut p = pad("- pricing??\n- laun|ch date\n- last");
        mark_into(&mut p, "[13:32] ");
        assert_eq!(p.text, "- pricing??\n- launch date\n[13:32] \n- last");
        assert_eq!(p.focus, "- pricing??\n- launch date\n[13:32] ".len());
        p.insert("SSO?");
        assert_eq!(p.text, "- pricing??\n- launch date\n[13:32] SSO?\n- last");
        let mut end = pad("hello|");
        mark_into(&mut end, "[00:05] ");
        assert_eq!(end.text, "hello\n[00:05] ");
    }

    #[test]
    fn a_marker_takes_the_line_the_caret_is_on_when_it_is_empty() {
        let mut p = pad("- pricing??\n|\n- last");
        mark_into(&mut p, "[13:32] ");
        assert_eq!(p.text, "- pricing??\n[13:32] \n- last");
        assert_eq!(p.focus, "- pricing??\n[13:32] ".len());
        let mut empty = pad("|");
        mark_into(&mut empty, "[00:05] ");
        assert_eq!((empty.text.as_str(), empty.focus), ("[00:05] ", 8));
        let mut trailing = pad("one\n|");
        mark_into(&mut trailing, "[00:05] ");
        assert_eq!(trailing.text, "one\n[00:05] ");
    }

    #[test]
    fn marking_a_moment_does_nothing_where_the_notepad_cant_take_it() {
        type Cover = fn(&mut App);
        let blocked: [(&str, Cover); 6] = [
            ("the palette", |a| a.palette = Some(crate::palette::Palette::new(a))),
            ("What's new", |a| a.whats_new = true),
            ("the shortcuts", |a| a.shortcuts = true),
            ("the title", |a| a.title.focused = true),
            ("the sidebar filter", |a| a.filter.focused = true),
            ("the find box", |a| a.find.focused = true),
        ];
        for (what, cover) in blocked {
            let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
            app.select("roadmap");
            app.live = Some(live("roadmap", 812.0));
            app.pad = pad("- pricing??|");
            cover(&mut app);
            let mods = Mods { cmd: true, ctrl: true, shift: true, ..Mods::default() };
            on_key(&mut app, &KeyEvent { key: Key::Command('m'), mods }, &mut Tx::default());
            assert_eq!(app.pad.text, "- pricing??", "{what} has the keyboard");
            assert_eq!(app.palette.is_some(), what == "the palette", "{what}: nothing is closed on the way");
        }
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("roadmap");
        app.live = Some(live("roadmap", 812.0));
        app.pad = pad("- pricing??|");
        app.pad.focused = true;
        mark_moment(&mut app, &mut Tx::default());
        assert_eq!(app.pad.text, "- pricing??\n[13:32] ", "the notepad itself takes it");
    }

    #[test]
    fn marking_a_moment_writes_the_time_so_far_in_the_recording_notepad_only() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("roadmap");
        mark_moment(&mut app, &mut Tx::default());
        assert!(app.pad.text.is_empty(), "nothing is being recorded");
        app.live = Some(live("roadmap", 812.0));
        app.pad = pad("- pricing??|");
        mark_moment(&mut app, &mut Tx::default());
        assert_eq!(app.pad.text, "- pricing??\n[13:32] ");
        app.select("dana");
        mark_moment(&mut app, &mut Tx::default());
        assert_eq!(app.pad.text, "- pricing??\n[13:32] ", "the notepad isn't in sight");
    }
}
