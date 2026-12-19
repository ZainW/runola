//! The meeting on its card: what it was, who was there, and the notes. While it records the
//! notes are a notepad; afterwards they are the finished notes beside your own.

use rune::text::{Link, LinkPaint, Span};
use rune::{El, PillStyle, ScrollSpec, TextEdit, Tx, col, el, icon, rich, row, text, text_input};
use rune_kit::{Kit, Spinner, TextInput};

use runola_core::notes::Writing;
use runola_core::pipeline::{Step, percent};
use runola_core::stt::Progress;
use runola_core::time_left;

use crate::app::{App, Meeting, NotesTab, Page, Panel, Renaming, SILENT, Stage, Voice, WRITTEN_ELSEWHERE};
use crate::doc::{Block, Doc, Kind};
use crate::ui::components::{
    Chrome, ChromeButton, action_button, chip, clock, destructive_button, keys, length, level_bar, message, rule,
    voice_disc,
};
use crate::ui::icons as I;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{BOLD, MEDIUM, Pal, READING_WIDTH, SEMIBOLD, mono, serif, shortcut, ui};
use crate::ui::{actions, transcript};
use crate::unsaved::Unsaved;

const NOTES_MEASURE: f32 = 560.0;

pub fn detail(s: &App, p: &Pal, k: &Kit, m: &Meeting) -> El {
    // What you typed, from the buffer if the disk wouldn't take it.
    let mine = s
        .unsaved_of(m)
        .filter(|u| u.file == runola_core::store::NotesFile::Pad && u.recovered_on.is_none())
        .map_or(m.notes.as_str(), |u| u.text.as_str());
    let body =
        match m.stage {
            Stage::Recording => pad(s, p, k),
            Stage::Transcribing | Stage::Writing => col().w_full().gap(22.0).child(writing_up(s, p, k, m)).child(
                own_notes(p, None, mine, "No notes taken. The notes will be written from the transcript alone."),
            ),
            Stage::Unfinished => {
                let none = if m.transcribed {
                    "No notes taken. The notes will be written from the transcript alone."
                } else {
                    "No notes taken. Once it’s transcribed, the notes are written from the transcript alone."
                };
                col().w_full().gap(22.0).child(unfinished(s, p, m)).child(own_notes(p, None, mine, none))
            }
            Stage::Done => match s.tab {
                NotesTab::Notes if s.editing.as_ref().is_some_and(|e| e.id == m.id) => notes_editor(s, p, k),
                NotesTab::Notes if !m.doc.is_empty() => enhanced(s, p, m),
                NotesTab::Notes => el().w_full().pt(24.0).center().child(message(
                    p,
                    Some(&I::PEN),
                    &["The notes came back empty. Your own notes and the transcript are still here."],
                )),
                NotesTab::Mine => own_notes(
                    p,
                    Some(m),
                    mine,
                    "You didn’t take notes in this meeting. The notes were written from the transcript alone.",
                ),
            },
        };
    let page = col()
        .key("page-rows")
        .w_full()
        .px(36.0)
        .pt(30.0)
        .pb(48.0)
        .child(back(s, p))
        .children(s.unsaved_of(m).map(|u| unsaved_banner(p, &m.uid, u)))
        .child(header(s, p, k, m))
        .child(tab_bar(s, p, m))
        .child(el().w_full().pt(22.0).child(body));
    col()
        .key(format!("page-{}", m.id))
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(page)
        .scroll(ScrollSpec { stick_bottom: false })
}

/// Back to the page the meeting was opened from, if it was.
fn back(s: &App, p: &Pal) -> El {
    let Some((view, _)) = &s.came_from else { return el() };
    let title = match view {
        crate::app::View::ActionItems => "Action items".to_string(),
        crate::app::View::Person(key) => s.person(key).map_or("People".to_string(), |p| p.name.clone()),
        _ => "People".to_string(),
    };
    el().ml(-10.0).mt(-12.0).pb(10.0).child(
        ChromeButton::new("back-to-page", title).icon(&I::CHEVRON_LEFT, 12.0).style(Chrome::Text).build(p).on_press(
            |s: &mut App, tx: &mut Tx| {
                tx.instant();
                s.back_to_page(tx);
            },
        ),
    )
}

fn header(s: &App, p: &Pal, k: &Kit, m: &Meeting) -> El {
    let mut top =
        row().gap(8.0).center_y().child(text(m.date.clone()).font(mono(11.5, 400.0)).color(p.secondary).single_line());
    match m.stage {
        Stage::Recording => top = top.child(chip(p, Some(&I::DISC), "Recording", p.red, None, false)),
        Stage::Unfinished if m.interrupted => {
            top = top.child(chip(p, Some(&I::WARNING), "Recording interrupted", p.amber, None, false))
        }
        Stage::Unfinished => top = top.child(chip(p, None, "Not written up", p.secondary, None, false)),
        _ => {}
    }
    let mut head = col().w_full().gap(14.0).child(top).child(title(s, p, k, m));
    if !m.voices().is_empty() {
        head = head.child(people(s, p, k, m));
    }
    if m.names_changed && m.stage == Stage::Done {
        head = head.child(outdated_names(p, k, m));
    }
    head.child(facts(s, p, m)).child(action_bar(s, p, m).pt(4.0))
}

/// The title is always a field: a meeting starts untitled and gets its name during the call.
fn title(s: &App, p: &Pal, k: &Kit, m: &Meeting) -> El {
    let style = serif(27.0, BOLD).lines(1.3);
    // Renaming moves the folder, which a write-up in progress is reading from.
    if m.working() {
        return text(m.title.clone()).font(style).color(p.text).wrap().w_full().max_w(READING_WIDTH);
    }
    text_input(&s.title, style)
        .key("title")
        .label("Meeting title")
        .w_full()
        .max_w(READING_WIDTH)
        .color(p.text)
        .placeholder("Untitled meeting", p.tertiary)
        .caret(p.text, k.selection())
        .on_edit(|s: &mut App| &mut s.title)
        .on_submit(|s: &mut App, tx: &mut Tx| {
            s.commit_title();
            tx.blur();
        })
        .on_input_key(|s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx| {
            let cancel = ev.key == rune::Key::Escape;
            if cancel {
                // Put the saved title back before the blur commits what was typed.
                if let Some(saved) = s.open().map(|m| m.title.clone()) {
                    s.title = TextEdit::new(saved);
                }
                tx.blur();
            }
            cancel
        })
}

/// Everyone who spoke. A voice nobody has named yet is an invitation to name it, and when the
/// transcript gives a name away, the name is offered beside it.
fn people(s: &App, p: &Pal, k: &Kit, m: &Meeting) -> El {
    let mut r = row().key("people").w_full().gap(6.0).flex_wrap();
    for voice in m.voices() {
        let index = match voice {
            Voice::You => None,
            Voice::Other(i) => Some(i),
        };
        let named = m.is_named(voice);
        let slot = index.map_or(0, |i| i + 1);
        let mut c = row()
            .key(format!("voice-{slot}"))
            .h(24.0)
            .pl(3.0)
            .pr(9.0)
            .gap(6.0)
            .center_y()
            .radius(12.0)
            .fill(p.hover)
            .child(voice_disc(p, &m.voice_initials(voice), p.voice(index), 18.0));
        let editing = s.renaming.as_ref().filter(|r| Some(r.voice) == index && r.line.is_none());
        if let Some(renaming) = editing {
            c = c.child(rename_field(k, &renaming.edit, 150.0));
            r = r.child(c);
            continue;
        }
        c = c.child(
            text(m.voice_name(voice))
                .font(ui(12.0, MEDIUM))
                .color(if named { p.text } else { p.secondary })
                .single_line()
                .truncate()
                .max_w(220.0),
        );
        if !named {
            // A pen says this voice is waiting for a name.
            c = c.child(icon(&I::PEN, 11.0).color(p.tertiary));
        }
        // Not while it is being written up: that saves the meeting as it read it, names and all.
        let Some(i) = index.filter(|_| !m.working()) else {
            r = r.child(c);
            continue;
        };
        c = c
            .role("button")
            .focusable(true)
            .keyboard_focus_only()
            .label(format!("Rename {}", m.voice_name(voice)))
            .hover(p.selected)
            .help(if named { "Click to rename" } else { "Click to say who this is" })
            .on_press(move |s: &mut App| start_renaming(s, i, None));
        match m.guess(voice) {
            Some(guess) => r = r.child(row().gap(4.0).center_y().child(c).child(suggestion(p, m, i, guess))),
            None => r = r.child(c),
        }
    }
    r
}

/// The name the transcript suggests for a voice, as a button that gives it that name.
fn suggestion(p: &Pal, m: &Meeting, voice: usize, guess: &runola_core::speakers::Guess) -> El {
    let who = m.voice_name(Voice::Other(voice));
    let line: String = guess.line.chars().take(120).collect();
    let line = if line.len() < guess.line.len() { format!("{}…", line.trim_end()) } else { line };
    let because = if guess.introduced(&Voice::Other(voice).id()) {
        format!("{who} said “{line}” at {}.", clock((guess.at_ms / 1000) as u32))
    } else {
        format!("{} said “{line}” at {}.", m.said_by(guess), clock((guess.at_ms / 1000) as u32))
    };
    row()
        .key(format!("guess-{}", voice + 1))
        .role("button")
        .focusable(true)
        .keyboard_focus_only()
        .label(format!("Call {who} {}", guess.name))
        .h(24.0)
        .pl(7.0)
        .pr(9.0)
        .gap(4.0)
        .center_y()
        .radius(12.0)
        .border(1.0, p.accent.alpha(0.35))
        .hover(p.accent.alpha(0.1))
        .press(p.accent.alpha(0.16))
        .help(format!("{because} Click to call {who} {}.", guess.name))
        .child(icon(&I::CHECK, 11.0).color(p.accent))
        .child(
            text(format!("{}?", guess.name))
                .font(ui(12.0, MEDIUM))
                .color(p.accent)
                .single_line()
                .truncate()
                .max_w(180.0),
        )
        .on_press(move |s: &mut App| s.accept_guess(voice))
}

/// Starts naming a voice of the open meeting, from the row of people or from a transcript line.
pub fn start_renaming(s: &mut App, voice: usize, line: Option<usize>) {
    if let Some(renaming) = s.open().map(|m| Renaming::start(m, voice, line)) {
        s.renaming = Some(renaming);
    }
}

/// The field a voice's name is typed into. Enter saves it, Escape leaves it as it was.
pub fn rename_field(k: &Kit, edit: &TextEdit, width: f32) -> El {
    TextInput::new(edit)
        .plain()
        .width(Some(width))
        .height(22.0)
        .text_style(ui(12.0, MEDIUM))
        .placeholder("Who is this?")
        .on_edit(|s: &mut App| &mut s.renaming.as_mut().expect("a voice is being renamed").edit)
        .on_submit(|s: &mut App, _: &mut Tx| s.commit_rename())
        .on_key(|s: &mut App, ev: &rune::KeyEvent, _: &mut Tx| {
            let cancel = ev.key == rune::Key::Escape;
            if cancel {
                s.renaming = None;
            }
            cancel
        })
        .build(k)
}

/// The finished notes were written before the names were given, so they don't use them.
/// While they are written again this says so, and if that fails, why.
fn outdated_names(p: &Pal, k: &Kit, m: &Meeting) -> El {
    let r = row().key("outdated-names").w_full().gap(8.0).center_y().flex_wrap();
    if m.rewriting {
        return r.child(Spinner::new().size(12.0).build(k)).child(
            text("Writing the notes again with these names…").font(ui(12.0, 400.0)).color(p.secondary).single_line(),
        );
    }
    let said = match &m.problem {
        Some(problem) => text(problem.clone()).font(ui(12.0, 400.0)).color(p.amber).wrap().shrink().min_w(0.0),
        None => {
            text("The notes were written before these names.").font(ui(12.0, 400.0)).color(p.secondary).single_line()
        }
    };
    r.child(said).child(
        row()
            .key("rewrite-notes")
            .role("button")
            .focusable(true)
            .keyboard_focus_only()
            .label("Write the notes again with these names")
            .h(24.0)
            .px(9.0)
            .gap(5.0)
            .center_y()
            .radius(6.0)
            .fill(p.hover)
            .hover(p.selected)
            .help("Only the notes are written again. The transcript stays as it is.")
            .child(icon(if m.problem.is_some() { &I::RETRY } else { &I::PEN }, 11.0).color(p.text))
            .child(
                text(if m.problem.is_some() { "Try again" } else { "Rewrite notes" })
                    .font(ui(12.0, MEDIUM))
                    .color(p.text)
                    .single_line(),
            )
            .on_press(|s: &mut App, tx: &mut Tx| {
                if let Some(id) = s.selected.clone() {
                    actions::unless_edited(s, tx, &id, "rewrite-notes", App::rewrite_notes);
                }
            }),
    )
}

/// How long, and what heard and wrote it: whether audio or text left this machine is on the page.
fn facts(s: &App, p: &Pal, m: &Meeting) -> El {
    let mut r = row().w_full().gap(6.0).flex_wrap();
    if s.is_recording(&m.id) {
        // Say what is really being captured, not what was hoped for. Only a track that is not
        // being recorded counts: other problems mention the microphone too, such as falling
        // back to the default one.
        let lost = |track: &str| {
            let problem = format!("{track} is not being recorded");
            s.live.as_ref().is_some_and(|l| l.problems.iter().any(|said| said.starts_with(&problem)))
        };
        let captured = match (lost("The microphone"), lost("System audio")) {
            (false, false) => "Microphone and system audio",
            (true, false) => "System audio only",
            (false, true) => "Microphone only",
            (true, true) => "Nothing is being recorded",
        };
        r = r.child(chip(p, Some(&I::MIC), captured, p.secondary, None, false));
        if let Some(source) = s.live.as_ref().and_then(|l| l.source.clone()) {
            r = r.child(chip(p, None, &format!("{source} is on a call"), p.secondary, None, false));
        }
        if let Some(by) = s.live.as_ref().and_then(|l| l.started_by.clone()) {
            // An assistant started this: say so wherever the recording shows.
            r = r.child(chip(p, None, &format!("Started by {by}"), p.amber, None, false));
        }
        for problem in s.live.iter().flat_map(|l| &l.problems) {
            // Said while there is still time to plug a microphone in.
            let short = problem.split(':').next().unwrap_or(problem);
            r = r.child(chip(p, Some(&I::WARNING), short, p.amber, None, false).help(problem.clone()));
        }
        return r;
    }
    r = r.child(chip(p, Some(&I::CLOCK), &length(m.minutes), p.secondary, None, true));
    if let Some(heard) = &m.heard_by {
        let here = heard == crate::engine::HERE;
        let how = if here {
            "Nothing was uploaded."
        } else {
            "The audio was uploaded for transcription, then deleted there."
        };
        let label = if here { format!("Transcribed on {heard}") } else { format!("Transcribed by {heard}") };
        r = r.child(chip(p, Some(&I::TRANSCRIPT), &label, p.secondary, None, false).help(how));
    }
    if let Some(wrote) = &m.written_by {
        r = r.child(
            chip(
                p,
                Some(&I::PEN),
                &format!("Notes by {wrote}{}", if m.edited { ", edited" } else { "" }),
                p.secondary,
                None,
                false,
            )
            .help("Only your notes and the transcript were sent."),
        );
    }
    // Under Forever every recording stays, so saying it of one would be noise.
    if m.keep_audio && m.audio_removed.is_none() && s.keep_audio.days().is_some() {
        r = r.child(
            chip(p, Some(&I::PIN), "Recording kept", p.secondary, None, false)
                .help("This recording stays however long Settings says recordings are kept."),
        );
    }
    if let Some(file) = &m.imported {
        r = r.child(chip(p, Some(&I::IMPORT), &format!("From {file}"), p.secondary, None, false).help(
            "Imported from this file, which was left as it was. It has no microphone track, so nobody in it is “Me”.",
        ));
    }
    for problem in &m.recording_problems {
        // What went wrong while it recorded stays said, since it explains a gap in the transcript.
        let short = problem.split(':').next().unwrap_or(problem);
        r = r.child(chip(p, Some(&I::WARNING), short, p.amber, None, false).help(problem.clone()));
    }
    r
}

fn action_bar(s: &App, p: &Pal, m: &Meeting) -> El {
    let mut r = row().key("actions").gap(8.0).center_y().flex_wrap();
    let folder = || {
        action_button(p, "folder", Some(&I::FOLDER), "Show in folder", false, true).on_press(actions::show_in_folder)
    };
    match m.stage {
        Stage::Recording => {
            let stop = action_button(p, "stop", Some(&I::STOP), "Stop and write notes", true, true)
                .help(keys("Stop and write notes  ⇧⌘R"))
                .on_press(actions::stop);
            // Once the call is over, the Stop button itself carries the prompt.
            let ended = crate::ui::ended_place(s) == Some(crate::ui::Ended::Page);
            r = r.child(if ended {
                row()
                    .key("ended")
                    .role("status")
                    .label("The call has ended")
                    .padding(4.0)
                    .pr(2.0)
                    .gap(10.0)
                    .center_y()
                    .radius(12.0)
                    .fill(p.hover)
                    .child(stop)
                    .child(text("The call has ended").font(ui(12.5, MEDIUM)).color(p.text).single_line())
                    .child(crate::ui::keep_recording(p))
            } else {
                stop
            });
            if s.docked()[Panel::Transcript as usize] {
                if !ended {
                    r = r.child(text(keys("⇧⌘R")).font(shortcut(11.0)).color(p.secondary).single_line().pl(4.0));
                }
            } else {
                // With the panel hidden, the clock and levels move here so they are never out of sight.
                // The strips take a line of their own, at the width that fits the card at its narrowest.
                r = r
                    .child(
                        text(clock(s.elapsed()))
                            .font(ui(13.0, SEMIBOLD).features("'tnum' 1"))
                            .color(p.text)
                            .single_line()
                            .pl(6.0),
                    )
                    .child(el().w_full().pt(8.0).child(transcript::heard_strips(s, p, transcript::STRIP_ON_PAGE)));
            }
        }
        Stage::Transcribing | Stage::Writing => {
            r = r.child(action_button(p, "copy", Some(&I::COPY), "Copy notes", true, false)).child(folder());
        }
        // Without the recording, only notes can be written, and only from a transcript.
        Stage::Unfinished if m.audio_removed.is_some() && m.heard_by.is_none() => r = r.child(folder()),
        Stage::Unfinished => {
            let (glyph, title) = match (m.problem.as_deref(), m.interrupted, m.audio_removed) {
                (_, _, Some(_)) => (&I::PEN, "Write notes"),
                (Some(WRITTEN_ELSEWHERE), _, _) => (&I::RETRY, "Check again"),
                (Some(_), _, _) => (&I::RETRY, "Try again"),
                (None, true, _) => (&I::PEN, "Write up what was recorded"),
                (None, false, _) => (&I::PEN, "Write up"),
            };
            // Silent, there is nothing to write up. Where the fix is in Settings, the box
            // under the tabs leads with that, and trying again unchanged steps back.
            if m.problem.as_deref() != Some(SILENT) {
                let lead = !needs_settings(m);
                r = r.child(action_button(p, "write-up", Some(glyph), title, lead, true).on_press(actions::write_up));
            }
            r = r.child(folder());
        }
        Stage::Done => {
            r = r
                .child(
                    action_button(p, "copy", Some(&I::COPY), "Copy notes", true, !m.doc.is_empty())
                        .help(keys("Copy notes  ⇧⌘C"))
                        .on_press(actions::copy_notes),
                )
                .child(folder());
        }
    }
    if m.stage != Stage::Recording {
        r = r.child(ChromeButton::new("more", "More").icon(&I::ELLIPSIS, 15.0).build(p).on_press(actions::more));
    }
    r
}

fn tab_bar(s: &App, p: &Pal, m: &Meeting) -> El {
    let mut r = row().key("notes-tabs").w_full().gap(2.0).pb(8.0).center_y();
    let done = m.stage == Stage::Done;
    let tabs: &[(NotesTab, &str, &str)] = if done {
        &[(NotesTab::Notes, "Notes", "⌘1"), (NotesTab::Mine, "My notes", "⌘2")]
    } else {
        &[(NotesTab::Mine, "My notes", "⌘2")]
    };
    for (index, (tab, title, key)) in tabs.iter().enumerate() {
        let tab = *tab;
        r = r.child(
            ChromeButton::new(format!("tab-{index}"), *title)
                .style(Chrome::Text)
                .on(!done || s.tab == tab)
                .build(p)
                .help(keys(&format!("{title}  {key}")))
                .on_press(move |s: &mut App, tx: &mut Tx| actions::set_tab(s, tx, tab)),
        );
    }
    let editing = s.editing.as_ref().is_some_and(|e| e.id == m.id);
    if m.stage == Stage::Recording && s.is_recording(&m.id) {
        r = r.child(el().grow(1.0)).child(
            ChromeButton::new("mark-moment", "Mark moment")
                .style(Chrome::Text)
                .hint(keys("⇧⌘M"))
                .build(p)
                .on_press(actions::mark_moment),
        );
    }
    if done && s.tab == NotesTab::Notes && !editing && !m.markdown.trim().is_empty() {
        r = r.child(el().grow(1.0)).child(
            ChromeButton::new("edit-notes", "Edit")
                .icon(&I::PEN, 12.0)
                .style(Chrome::Text)
                .hint(keys("⌘E"))
                .enabled(!m.working())
                .build(p)
                .on_press(actions::edit_notes),
        );
    }
    col().w_full().pt(26.0).child(r).child(rule(p))
}

/// The notepad. Whatever you type is the backbone of the notes that get written.
fn pad(s: &App, p: &Pal, k: &Kit) -> El {
    text_input(&s.pad, serif(16.0, 400.0).lines(1.6))
        .key("pad")
        .label("Your notes")
        .w_full()
        .max_w(NOTES_MEASURE)
        .min_h(240.0)
        .color(p.text)
        .placeholder("Write as much or as little as you like. Runola fills in the rest when the call ends.", p.tertiary)
        .caret(p.text, k.selection())
        // Only your own notes, and only when Settings → Experimental says so: the finished notes'
        // editor, the title and the fields in Settings are Markdown, names and keys. Rune leaves
        // out URLs, addresses, words in capitals and anything with a digit, so a `[13:32]` marker
        // is safe; with no dictionary installed nothing is marked.
        .spellcheck(s.experimental.spellcheck)
        .on_edit(|s: &mut App| &mut s.pad)
        // In a notepad, Return starts a new line; Rune's fields submit on it by default.
        .on_submit(|s: &mut App, _: &mut Tx| s.pad.insert("\n"))
}

/// The finished notes as Markdown, to change by hand. Changes are saved as you type.
fn notes_editor(s: &App, p: &Pal, k: &Kit) -> El {
    let Some(editing) = &s.editing else { return el() };
    let changed = editing.edit.text != editing.before;
    let said = if s.open().is_some_and(|m| m.doc.cited()) {
        "Markdown. Words in **bold** read as your own, and times like [12:20] lead to the transcript. Changes save as you type."
    } else {
        "Markdown. Words in **bold** read as your own; changes save as you type."
    };
    let bar = row()
        .key("editing-bar")
        .w_full()
        .max_w(NOTES_MEASURE)
        .gap(8.0)
        .pb(12.0)
        .center_y()
        .child(text(said).font(ui(12.0, 400.0)).color(p.secondary).wrap().grow(1.0).shrink().min_w(0.0))
        .child(
            ChromeButton::new("discard-edits", "Undo changes")
                .style(Chrome::Text)
                .enabled(changed)
                .build(p)
                .help("Put the notes back as they were before editing")
                .on_press(actions::discard_note_edits),
        )
        .child(
            action_button(p, "done-editing", Some(&I::CHECK), "Done", true, true)
                .help("Done  Esc")
                .on_press(actions::finish_editing_notes),
        );
    let field = text_input(&editing.edit, mono(13.0, 400.0).lines(1.65))
        .key("notes-editor")
        .label("Finished notes, in Markdown")
        .w_full()
        .min_h(320.0)
        .color(p.text)
        .placeholder("The notes are empty.", p.tertiary)
        .caret(p.text, k.selection())
        .on_edit(|s: &mut App| &mut s.editing.as_mut().expect("notes are being edited").edit)
        .on_submit(|s: &mut App, _: &mut Tx| {
            if let Some(editing) = &mut s.editing {
                editing.edit.insert("\n");
            }
        })
        .on_input_key(|s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx| {
            let done = ev.key == rune::Key::Escape;
            if done {
                actions::finish_editing_notes(s, tx);
            }
            done
        });
    let well = el()
        .key("notes-well")
        .w_full()
        .max_w(NOTES_MEASURE)
        .padding(14.0)
        .radius(10.0)
        .fill(p.well)
        .border(1.0, p.line)
        .child(field);
    col().key("notes-editing").w_full().child(bar).child(well)
}

/// A line of the finished notes. Your own words stay in full ink; what the transcript added
/// sits a step back. Notes with nothing marked as yours are all in full ink.
///
/// The moments it was drawn from follow it as quiet chips, each going to its moment when
/// clicked; the keyboard reaches them through the point (see [`enhanced`]). `shown` gives them
/// their fill, and the one at the transcript's `marked` line is in the accent.
fn line(p: &Pal, m: &Meeting, block: &Block, shown: bool, marked: Option<usize>) -> El {
    let ink = if m.doc.marked { p.secondary } else { p.text };
    let mut content = String::new();
    let mut spans = Vec::new();
    for run in &block.runs {
        let start = content.len();
        content.push_str(&run.text);
        if run.yours {
            spans.push(Span::new(start, content.len()).color(p.text));
        }
    }
    // The chips after the text, which copying leaves out: the copied point reads as prose.
    let said = content.len();
    let at = |ms: u64| marked.is_some() && m.turn_at(ms) == marked;
    let more = block.at.len().saturating_sub(MOST_TIMES);
    let mut chips = Vec::new();
    for (i, &ms) in block.at.iter().take(MOST_TIMES).enumerate() {
        // Kept to the last word, so a chip never sits alone on a line.
        content.push(if i == 0 { '\u{a0}' } else { ' ' });
        let start = content.len();
        let label = clock((ms / 1000) as u32);
        content.push_str(&label);
        let last = i + 1 == MOST_TIMES && more > 0;
        if last {
            content.push_str(&format!(" +{more}"));
        }
        let range = start..content.len();
        // The last chip stands for the times it counts too.
        let here = at(ms) || last && block.at[MOST_TIMES..].iter().any(|&ms| at(ms));
        let pill = match (here, shown) {
            (true, _) => PillStyle::new().bg(p.accent.alpha(0.1)).fg(p.accent_ink),
            (false, true) => PillStyle::new().bg(p.hover).fg(p.secondary),
            (false, false) => PillStyle::new().bg(p.hover.alpha(0.0)).fg(p.secondary),
        };
        spans.push(Span::new(range.start, range.end).mono().size(11.5));
        // Paints without a glyph colour: inside a pill, Rune puts a link's colour a character
        // early.
        let link = Link::new(range.clone(), ms.to_string())
            .role("button")
            .label(format!("Go to {label} in the transcript"))
            .hover(LinkPaint::new().bg(p.selected))
            .help(format!("Go to {label} in the transcript"));
        chips.push((range, pill, link));
    }
    let end = content.len();
    let mut t = rich(content, spans).font(serif(16.0, 400.0).lines(1.6)).color(ink).wrap().selectable(true);
    if chips.is_empty() {
        return t;
    }
    t = t.uncopied(said..end);
    let mut pills = Vec::new();
    for (range, pill, link) in chips {
        t = t.link(link);
        pills.push((range, pill));
    }
    // Out of the Tab order: the point is the one stop for all its times.
    t.pills(pills).tab_index(-1).on_link(|s: &mut App, id: &str, tx: &mut Tx| {
        if let Ok(ms) = id.parse() {
            transcript::show_moment(s, tx, ms);
        }
    })
}

/// The most times shown after a point; the last one shown counts the rest.
const MOST_TIMES: usize = 3;

/// The finished notes. A point that cites moments is one Tab stop, which Enter or Space takes
/// to its first moment; the pointer can pick any of its chips. The action items are drawn with
/// a box to tick each off, in place of the lines their sections take, once, where the first of
/// them is.
fn enhanced(s: &App, p: &Pal, m: &Meeting) -> El {
    let doc = &m.doc;
    let mut c = col().key("enhanced").w_full().max_w(NOTES_MEASURE);
    let mut notes = Notes { first: true, index: 0 };
    let found = if s.experimental.action_items { crate::overview::items_of(m) } else { Default::default() };
    if found.items.is_empty() {
        c = notes.sections(c, s, p, m, doc);
    } else {
        let lines: Vec<&str> = m.markdown.lines().collect();
        let part = |lines: &[&str]| crate::doc::parse(&lines.join("\n"), m.length_ms());
        let mut from = 0;
        for (n, section) in found.sections.iter().enumerate() {
            c = notes.sections(c, s, p, m, &part(&lines[from..section.start]));
            if n == 0 {
                let title = part(&lines[section.start..=section.start])
                    .sections
                    .into_iter()
                    .next()
                    .map(|s| {
                        if s.heading.is_empty() {
                            s.blocks
                                .first()
                                .map(|b| b.runs.iter().map(|r| r.text.as_str()).collect::<String>())
                                .unwrap_or_default()
                        } else {
                            s.heading
                        }
                    })
                    .unwrap_or_default();
                c = c.child(heading(p, title.trim().trim_end_matches(':'), notes.first)).child(action_items(
                    s,
                    p,
                    m,
                    &found.items,
                ));
                notes.first = false;
            }
            from = section.end;
        }
        c = notes.sections(c, s, p, m, &part(&lines[from.min(lines.len())..]));
    }
    if doc.marked {
        c = c.child(
            rich(
                "Darker text came from your notes. The rest was added from the transcript.",
                vec![Span::new(0, 11).color(p.text)],
            )
            .font(ui(12.0, 400.0))
            .color(p.secondary)
            .wrap()
            .pt(18.0),
        );
    }
    c
}

fn heading(p: &Pal, title: &str, first: bool) -> El {
    text(title.to_string())
        .font(serif(19.0, BOLD).lines(1.3))
        .color(p.text)
        .wrap()
        .selectable(true)
        .role("heading")
        .pt(if first { 0.0 } else { 24.0 })
        .pb(8.0)
}

/// Where drawing the notes has got to, across the parts the action items split them into.
struct Notes {
    /// Nothing drawn yet, so the next heading needs no room above it.
    first: bool,
    /// The next point's place in the notes, which its key and hover go by.
    index: usize,
}

impl Notes {
    /// The sections of `part` of the notes, inked as the whole notes mark your words.
    fn sections(&mut self, mut c: El, s: &App, p: &Pal, m: &Meeting, part: &Doc) -> El {
        let marked = s.marked_line();
        let hovered = s.note_hover.as_ref().filter(|(id, _)| *id == m.id).map(|(_, i)| *i);
        for section in &part.sections {
            if !section.heading.is_empty() {
                c = c.child(heading(p, &section.heading, self.first));
            }
            self.first &= section.heading.is_empty() && section.blocks.is_empty();
            for block in &section.blocks {
                self.first = false;
                let i = self.index;
                self.index += 1;
                c = c.child(point(p, m, block, i, hovered == Some(i), marked));
            }
        }
        c
    }
}

/// One point or paragraph of the notes, `i` in order, leading to the moments it cites.
fn point(p: &Pal, m: &Meeting, block: &Block, i: usize, hovered: bool, marked: Option<usize>) -> El {
    let cites = marked.is_some() && block.at.iter().any(|&ms| m.turn_at(ms) == marked);
    let text = line(p, m, block, hovered, marked);
    let mut b = match block.kind {
        Kind::Bullet => row()
            .w_full()
            .gap(10.0)
            .items_start()
            .pb(7.0)
            .child(el().size(5.0, 5.0).radius(2.5).mt(10.5).ml(2.0).fill(if cites { p.accent } else { p.tertiary }))
            .child(text.grow(1.0).shrink().min_w(0.0)),
        Kind::Paragraph => el().w_full().pb(10.0).child(text.w_full()),
    };
    if let Some(&ms) = block.at.first() {
        let id = m.id.clone();
        b = b
            .key(format!("note-{i}"))
            .role("button")
            .label(format!("Go to {} in the transcript", clock((ms / 1000) as u32)))
            .radius(6.0)
            .focusable(true)
            .on_key(move |s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx| {
                let go = matches!(&ev.key, rune::Key::Enter) || matches!(&ev.key, rune::Key::Text(t) if t == " ");
                if go {
                    transcript::show_moment(s, tx, ms);
                }
                go
            })
            .on_hover_change(move |s: &mut App, inside: bool, _: &mut Tx| {
                if inside {
                    s.note_hover = Some((id.clone(), i));
                } else if s.note_hover.as_ref().is_some_and(|(_, at)| *at == i) {
                    s.note_hover = None;
                }
            });
    }
    b
}

/// The action items in the notes, each with a box shared with the Action items page.
fn action_items(s: &App, p: &Pal, m: &Meeting, items: &[runola_core::action_items::Item]) -> El {
    let done = crate::overview::done_in(s, m, items);
    let mut c = col().key("action-items").w_full();
    for (index, item) in items.iter().enumerate() {
        let look =
            crate::ui::action_items::Look { done: done[index], yours: s.overview.is_yours(item), marked: m.doc.marked };
        let moments = item_moments(m, &item.at, s.marked_line());
        let times = (!moments.is_empty()).then(|| item_times(p, index, &moments));
        c = c.child(crate::ui::action_items::action_row(p, &m.id, index, item, look, times));
    }
    c
}

/// One of the times shown under an action item: where it goes, what it says, and whether the
/// transcript is at that moment (or, for the last one shown, any it counts).
#[derive(Debug, PartialEq)]
pub(crate) struct Moment {
    pub ms: u64,
    pub label: String,
    pub here: bool,
}

/// The times an action item cites, as a point's are shown: none past the meeting's end, at
/// most [`MOST_TIMES`], the last counting the rest ("12:20 +2").
pub(crate) fn item_moments(m: &Meeting, at: &[u64], marked: Option<usize>) -> Vec<Moment> {
    let length = m.length_ms();
    let at: Vec<u64> = at.iter().copied().filter(|&ms| length.is_none_or(|end| ms <= end)).collect();
    let is_here = |ms: u64| marked.is_some() && m.turn_at(ms) == marked;
    let more = at.len().saturating_sub(MOST_TIMES);
    at.iter()
        .take(MOST_TIMES)
        .enumerate()
        .map(|(i, &ms)| {
            let last = i + 1 == MOST_TIMES && more > 0;
            let mut label = clock((ms / 1000) as u32);
            if last {
                label.push_str(&format!(" +{more}"));
            }
            let here = is_here(ms) || last && at[MOST_TIMES..].iter().any(|&ms| is_here(ms));
            Moment { ms, label, here }
        })
        .collect()
}

/// The moments an action item was drawn from, under it, each going there as a point's do.
fn item_times(p: &Pal, index: usize, moments: &[Moment]) -> El {
    let mut r = row().gap(2.0).ml(-4.0);
    for (n, moment) in moments.iter().enumerate() {
        let ms = moment.ms;
        let (fill, ink) =
            if moment.here { (p.accent.alpha(0.1), p.accent_ink) } else { (p.hover.alpha(0.0), p.secondary) };
        let go = format!("Go to {} in the transcript", clock((ms / 1000) as u32));
        r = r.child(
            el().key(format!("item-{index}-at-{n}"))
                .role("button")
                .label(go.clone())
                .help(go)
                .px(5.0)
                .py(3.0)
                .radius(5.0)
                .fill(fill)
                .hover(if moment.here { fill } else { p.hover })
                .child(text(moment.label.clone()).font(mono(11.5, 400.0)).color(ink).single_line())
                .on_press(move |s: &mut App, tx: &mut Tx| transcript::show_moment(s, tx, ms)),
        );
    }
    r
}

/// Your own notes, or `none` when you took none. With `finished` (the meeting, once its
/// recording can be played), a line that starts with the time it was written, as Mark moment
/// leaves it (`[13:32] pricing??`), shows that time in front, going to it as a point's time does.
fn own_notes(p: &Pal, finished: Option<&Meeting>, notes: &str, none: &str) -> El {
    let lines: Vec<&str> = notes.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        return text(none.to_string()).font(ui(13.0, 400.0)).color(p.secondary).wrap().max_w(420.0);
    }
    let mut c = col().key("own-notes").w_full().max_w(NOTES_MEASURE).gap(2.0);
    for (i, line) in lines.into_iter().enumerate() {
        let said = |words: &str| {
            text(words.to_string()).font(serif(16.0, 400.0).lines(1.6)).color(p.text).wrap().selectable(true)
        };
        // A time past the end of the recording is only text.
        let marked = finished.and_then(|m| {
            let (ms, rest) = runola_core::doc::marker(line)?;
            m.length_ms().is_some_and(|end| ms <= end).then_some((ms, rest))
        });
        c = c.child(match marked {
            Some((ms, rest)) => marked_line(p, i, ms, said(rest)),
            None => said(line),
        });
    }
    c
}

/// A line of your own notes with the moment it was written in front: the same quiet mono time
/// the finished notes' points end with, and one Tab stop.
fn marked_line(p: &Pal, i: usize, ms: u64, words: El) -> El {
    let label = clock((ms / 1000) as u32);
    let go = format!("Go to {label}");
    row()
        .w_full()
        .gap(6.0)
        .items_start()
        .child(
            el().key(format!("mine-{i}-at"))
                .role("button")
                .label(go.clone())
                .help(go)
                .focusable(true)
                .keyboard_focus_only()
                .px(5.0)
                .py(3.0)
                .mt(5.0)
                .ml(-5.0)
                .radius(5.0)
                .hover(p.hover)
                .child(text(label).font(mono(11.5, 400.0)).color(p.secondary).single_line())
                .on_press(move |s: &mut App, tx: &mut Tx| transcript::show_moment(s, tx, ms)),
        )
        .child(words.grow(1.0).shrink().min_w(0.0))
}

/// A boxed status line with an explanation under it, and `under` that if there is one.
pub(crate) fn status_box(p: &Pal, key: &str, lead: El, title: String, detail: String, under: Option<El>) -> El {
    row()
        .key(key.to_string())
        .role("status")
        .w_full()
        .max_w(READING_WIDTH)
        .gap(12.0)
        .items_start()
        .padding(14.0)
        .radius(10.0)
        .fill(p.well)
        .border(1.0, p.line)
        .child(el().pt(1.0).child(lead))
        .child(
            col()
                .gap(3.0)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(text(title).font(ui(13.0, MEDIUM).features("'tnum' 1")).color(p.text).wrap())
                .child(text(detail).font(ui(12.0, 400.0)).color(p.secondary).wrap())
                .children(under.map(|under| el().w_full().pt(7.0).child(under))),
        )
}

/// What the banner says while a meeting is written up.
pub struct WritingUp {
    pub title: String,
    pub detail: &'static str,
    /// How much of this stage is done, where that is known.
    pub done: Option<f32>,
    /// The stage alone, without its numbers: what a screen reader is told when it changes.
    pub stage: String,
}

/// What writing the meeting up is doing, as far as it can say: how much is done and roughly
/// how long is left on this machine, which stage Soniox is at, which part of the notes. Each
/// detail fits on one line, so the banner keeps its height from one stage to the next.
pub fn writing_up_state(s: &App, m: &Meeting) -> WritingUp {
    let audio = length(m.minutes.max(1));
    let at_soniox = "The audio is deleted at Soniox when the transcript is back.";
    let sent = "Only your notes and the transcript are sent to the notes model.";
    let state = |title: String, detail, done, stage: &str| WritingUp { title, detail, done, stage: stage.into() };
    match (m.stage, m.downloading, m.step) {
        (Stage::Transcribing, Some(percent), _) => state(
            format!("Getting the transcription models… {percent}%"),
            "Downloaded once. Nothing is uploaded.",
            Some(f32::from(percent) / 100.0),
            "Getting the transcription models",
        ),
        (Stage::Transcribing, None, Some(Step::Transcribing(Progress::Done(done)))) => {
            let title = match m.time_left.left(s.now) {
                Some(left) => format!("Transcribing on this machine… {}%, {}", percent(done), time_left::words(left)),
                None => format!("Transcribing on this machine… {}%", percent(done)),
            };
            state(title, "Nothing is uploaded.", Some(done), "Transcribing on this machine")
        }
        (Stage::Transcribing, None, Some(Step::Transcribing(Progress::Uploading(sent)))) => state(
            format!("Uploading {audio} of audio to Soniox… {}%", percent(sent)),
            at_soniox,
            Some(sent),
            "Uploading the audio to Soniox",
        ),
        (Stage::Transcribing, None, Some(Step::Transcribing(Progress::AtService))) => {
            state(format!("Soniox is transcribing {audio} of audio…"), at_soniox, None, "Soniox is transcribing")
        }
        (Stage::Transcribing, None, Some(Step::Transcribing(Progress::Fetching))) => {
            state("Fetching the transcript from Soniox…".into(), at_soniox, None, "Fetching the transcript from Soniox")
        }
        (Stage::Transcribing, None, _) if s.transcribes_here || m.here_once => state(
            format!("Transcribing {audio} of audio on this machine…"),
            "Nothing is uploaded.",
            None,
            "Transcribing",
        ),
        (Stage::Transcribing, None, _) => {
            state(format!("Transcribing {audio} of audio…"), at_soniox, None, "Transcribing")
        }
        (_, _, Some(Step::Writing(Writing::Part { part, parts }))) => {
            let title = format!("Writing your notes, part {part} of {parts}…");
            let stage = title.trim_end_matches('…').to_owned();
            WritingUp {
                title,
                detail: "The transcript is long, so it’s sent in parts.",
                done: Some((part - 1) as f32 / parts.max(1) as f32),
                stage,
            }
        }
        (_, _, Some(Step::Writing(Writing::Joining))) => state(
            "Putting the notes from each part together…".into(),
            sent,
            None,
            "Putting the notes from each part together",
        ),
        _ => state("Writing your notes…".into(), sent, None, "Writing your notes"),
    }
}

/// The banner while a meeting is written up. Its words change with every percent, so it isn't a
/// live region: the window tells a screen reader of each new stage instead (`main.rs`), and
/// the bar carries the value. The bar's place is kept when a stage has no measure.
fn writing_up(s: &App, p: &Pal, k: &Kit, m: &Meeting) -> El {
    let WritingUp { title, detail, done, stage } = writing_up_state(s, m);
    let under = match done {
        Some(done) => level_bar(p, "writing-up-done", done, 160.0)
            .role("progressbar")
            .label(stage)
            .range_value(f64::from(done.clamp(0.0, 1.0)), 0.0, 1.0)
            .a11y_value(format!("{}%", percent(done))),
        None => el().h(4.0),
    };
    col()
        .gap(8.0)
        .items_start()
        .child(
            status_box(p, "writing-up", Spinner::new().size(16.0).build(k), title, detail.into(), Some(under))
                .live_region(rune::LiveRegion::Off),
        )
        .child(
            action_button(
                p,
                "stop-write-up",
                None,
                if m.stopping_write_up { "Stopping…" } else { "Stop" },
                false,
                !m.stopping_write_up,
            )
            .on_press(actions::stop_write_up),
        )
}

/// Said where the notes are while the ones you typed can't be written to disk: they are kept
/// here, apart from the meeting, and retried, until they can be saved, or you copy or discard
/// them. When the meeting's folder is gone it can't be retried, so they can be saved as a new
/// meeting instead.
pub(crate) fn unsaved_banner(p: &Pal, uid: &str, u: &Unsaved) -> El {
    let lead = icon(&I::WARNING, 15.0).color(p.amber);
    let (title, detail) = if u.gone {
        (
            "Your notes couldn’t be saved: the meeting’s folder is gone.".to_string(),
            "They are kept here. Save them as a new meeting, copy them, or discard them.",
        )
    } else if u.recovered_on.is_some() {
        (
            "Notes recovered from an earlier session".to_string(),
            "Adding them keeps the notes already on disk and puts the recovered text below them.",
        )
    } else {
        (
            format!("Your notes couldn’t be saved: {}", sentence(&why_unsaved(&u.why))),
            "They are kept here until they can be.",
        )
    };
    let under = if u.asking_discard {
        discard_question(p, uid)
    } else {
        let id = uid.to_string();
        let first = if u.gone {
            action_button(p, "save-unsaved-as-new", None, "Save as a new meeting", false, true).on_press({
                let id = id.clone();
                move |s: &mut App, tx: &mut Tx| actions::save_unsaved_as_new(s, tx, &id)
            })
        } else if u.recovered_on.is_some() {
            action_button(p, "append-recovered-notes", None, "Add to this meeting’s notes", false, true).on_press({
                let id = id.clone();
                move |s: &mut App, tx: &mut Tx| {
                    tx.instant();
                    s.append_recovered(&id);
                }
            })
        } else {
            action_button(p, "retry-notes-save", None, "Try again", false, true).on_press({
                let id = id.clone();
                move |s: &mut App, tx: &mut Tx| actions::retry_unsaved(s, tx, &id)
            })
        };
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .flex_wrap()
            .child(first)
            .child(action_button(p, "copy-unsaved-notes", None, "Copy notes", false, true).on_press({
                let id = id.clone();
                move |s: &mut App, tx: &mut Tx| actions::copy_unsaved(s, tx, &id)
            }))
            .child(
                row().grow(1.0).justify_end().child(
                    ChromeButton::new("discard-unsaved-notes", "Discard…")
                        .style(Chrome::Text)
                        .build(p)
                        .on_press(move |s: &mut App, tx: &mut Tx| actions::ask_discard_unsaved(s, tx, &id, true)),
                ),
            )
    };
    el().key(format!("unsaved-{uid}")).w_full().pt(22.0).pb(16.0).child(status_box(
        p,
        "unsaved-notes",
        lead,
        title,
        detail.into(),
        Some(under),
    ))
}

/// The one question before notes that were never saved are thrown away.
fn discard_question(p: &Pal, uid: &str) -> El {
    let (yes, no) = (uid.to_string(), uid.to_string());
    col()
        .key("discard-unsaved-question")
        .role("alertdialog")
        .label("Discard these notes?")
        .w_full()
        .gap(8.0)
        .child(text("Discard these notes? They were never saved.").font(ui(12.5, MEDIUM)).color(p.text).wrap())
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(
                    destructive_button(p, "confirm-discard-unsaved", "Discard")
                        .on_press(move |s: &mut App, tx: &mut Tx| actions::discard_unsaved(s, tx, &yes)),
                )
                .child(
                    ChromeButton::new("cancel-discard-unsaved", "Cancel")
                        .style(Chrome::Text)
                        .build(p)
                        .on_press(move |s: &mut App, tx: &mut Tx| actions::ask_discard_unsaved(s, tx, &no, false)),
                ),
        )
}

/// The page for notes that couldn't be saved and whose meeting isn't in the library any more:
/// what Home's waiting row opens. The notes are here to read, with the same ways out.
pub fn unsaved_page(s: &App, p: &Pal, _k: &Kit, uid: &str) -> El {
    let Some(u) = s.unsaved.get(uid) else {
        return el().w_full().pt(84.0).center().child(message(
            p,
            Some(&I::NOTES),
            &["Those notes are no longer waiting."],
        ));
    };
    let title = if u.title.is_empty() { "a meeting".to_string() } else { u.title.clone() };
    // Its meeting isn't in the library, so there is no folder to try again.
    let shown = Unsaved { gone: true, ..u.clone() };
    let page = col()
        .key("unsaved-page")
        .w_full()
        .px(36.0)
        .pt(60.0)
        .pb(48.0)
        .child(
            text(format!("Notes from {title}")).font(serif(26.0, SEMIBOLD)).color(p.text).wrap().max_w(NOTES_MEASURE),
        )
        .child(unsaved_banner(p, uid, &shown))
        .child(el().w_full().pt(6.0).child(own_notes(p, None, &u.text, "")));
    page.h_full().min_h(0.0).scroll(ScrollSpec { stick_bottom: false })
}

/// A failed write in words: what stopped it, without the file's path or the system's error
/// number. The path is the meeting's own folder, which the page already names.
fn why_unsaved(why: &str) -> String {
    let code = |n: u32| why.contains(&format!("(os error {n})"));
    if code(28) {
        "the disk is full".into()
    } else if code(13) {
        "Runola isn’t allowed to write to the meetings folder".into()
    } else if code(30) {
        "the meetings folder can only be read".into()
    } else if code(2) {
        "the meeting’s folder is gone".into()
    } else {
        let last = why.rsplit(": ").next().unwrap_or(why);
        last.split(" (os error").next().unwrap_or(last).trim().to_string()
    }
}

/// Why there are no notes yet, that nothing recorded has been lost, and what to do about it.
fn unfinished(s: &App, p: &Pal, m: &Meeting) -> El {
    if m.write_up_stopped {
        return status_box(
            p,
            "unfinished",
            icon(&I::PAUSE, 15.0).color(p.secondary),
            "The write-up was stopped.".into(),
            "The recording is safe. You can write it up whenever you’re ready.".into(),
            None,
        );
    }
    let problem = m.problem.as_deref().map(sentence);
    let (title, detail) = match (m.problem.as_deref(), m.interrupted, m.transcribed) {
        (Some(SILENT), _, _) => {
            ("Nothing was recorded.", "The microphone and the system audio were both silent.".into())
        }
        (Some(WRITTEN_ELSEWHERE), _, _) => (
            "This meeting is being written up elsewhere.",
            format!("{WRITTEN_ELSEWHERE} Once it’s done, check again to see the notes here."),
        ),
        (Some(_), true, _) => (
            "The recording stopped before the meeting ended.",
            format!("{} What was captured is safe.", problem.unwrap_or_default()),
        ),
        (Some(_), false, false) => {
            ("This meeting wasn’t transcribed.", format!("{} The recording is safe.", problem.unwrap_or_default()))
        }
        (Some(_), false, true) => (
            "The notes weren’t written.",
            format!("{} The recording and its transcript are safe.", problem.unwrap_or_default()),
        ),
        (None, true, _) => (
            "The recording stopped before the meeting ended.",
            "What was captured is still here and can be written up.".into(),
        ),
        (None, false, _) => ("This meeting hasn’t been written up yet.", "The recording is on disk, waiting.".into()),
    };
    let mut fixes = row().key("fixes").w_full().gap(8.0).center_y().flex_wrap();
    let mut any = false;
    if needs_settings(m) {
        // Straight to what needs changing: the step that failed. The one thing to press.
        let page = if m.transcribed { Page::Notes } else { Page::Transcription };
        fixes = fixes.child(
            action_button(p, "open-settings", Some(&I::GEAR), &format!("{} settings", page.title()), true, true)
                .help(format!("Open Settings at {}", page.title()))
                .on_press(move |s: &mut App, tx: &mut Tx| actions::open_settings_at(s, tx, page)),
        );
        any = true;
    }
    if can_transcribe_here(s, m) {
        let mut why = "Transcribes just this meeting here. Nothing is uploaded, and Settings don’t change.".to_string();
        if !s.models_here {
            why.push_str(" The first time downloads the models (about 880 MB).");
        }
        fixes = fixes.child(
            action_button(p, "transcribe-here", Some(&I::MIC), "Transcribe on this computer instead", false, true)
                .help(why)
                .on_press(actions::write_up_here),
        );
        any = true;
    }
    let lead = icon(&I::WARNING, 15.0).color(p.amber);
    status_box(p, "unfinished", lead, title.to_string(), detail, any.then_some(fixes))
}

/// The problem as a sentence, ending in a full stop, so another can follow it.
fn sentence(problem: &str) -> String {
    let problem = problem.trim();
    if problem.ends_with(['.', '!', '?']) { problem.to_string() } else { format!("{problem}.") }
}

/// A write-up failed for want of something only Settings can change, such as a key.
fn needs_settings(m: &Meeting) -> bool {
    m.problem.as_deref().is_some_and(|problem| problem.contains("Settings") || problem.contains("API key"))
}

/// Transcription with Soniox failed, so this computer could do it instead, where it can.
pub fn can_transcribe_here(s: &App, m: &Meeting) -> bool {
    cfg!(feature = "local")
        && !s.transcribes_here
        && !m.transcribed
        && m.problem.as_deref().is_some_and(|problem| problem != SILENT && problem != WRITTEN_ELSEWHERE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_save_is_said_without_a_path_or_an_error_number() {
        let full = "writing /home/me/Runola/Q1 roadmap/notes.md: No space left on device (os error 28)";
        assert_eq!(super::why_unsaved(full), "the disk is full");
        let denied = "writing /home/me/Runola/x/notes.md: Permission denied (os error 13)";
        assert_eq!(super::why_unsaved(denied), "Runola isn’t allowed to write to the meetings folder");
        let odd = "writing /home/me/Runola/x/notes.md: Input/output error (os error 5)";
        assert_eq!(super::why_unsaved(odd), "Input/output error");
        assert_eq!(super::why_unsaved("something else"), "something else");
    }

    #[test]
    fn an_action_items_times_are_shown_as_a_points_are() {
        let m = crate::fixtures::roadmap();
        let labels = |moments: &[Moment]| moments.iter().map(|m| m.label.clone()).collect::<Vec<_>>();
        // Past the end of the 47-minute meeting is dropped, and past three are counted.
        let at = [42_000, 740_000, 845_000, 1_200_000, 1_500_000, 9_000_000];
        let moments = item_moments(&m, &at, None);
        assert_eq!(labels(&moments), ["00:42", "12:20", "14:05 +2"]);
        assert!(moments.iter().all(|m| !m.here));
        // The transcript at a moment it cites lights that time; at one it counts, the last.
        let at_line = |ms| m.turn_at(ms);
        let lit = |marked| item_moments(&m, &at, marked).iter().map(|m| m.here).collect::<Vec<_>>();
        assert_eq!(lit(at_line(740_000)), [false, true, false]);
        assert_eq!(lit(at_line(1_500_000)), [false, false, true]);
        assert!(item_moments(&m, &[9_000_000], None).is_empty(), "nothing to show past the end");
    }
}
