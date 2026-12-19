//! What the running Runola does when asked from outside the window: by the command line, a
//! hotkey or an assistant. Everything here runs on the app's thread, by way of
//! `desktop::answer`, so it changes the same state the window shows.

use runola_core::control::{Job, Origin, Problem, Recording, Reply, Status};

use crate::app::{App, Meeting, Stage};
use crate::desktop;

impl App {
    pub fn service_status(&self) -> Status {
        let measured = self.engine.as_ref().and_then(|engine| engine.recording());
        let recording = self.live.as_ref().map(|live| Recording {
            meeting: live.id.clone(),
            title: self.meeting(&live.id).map(|m| m.title.clone()).unwrap_or_default(),
            // Measured now, not as of the last frame: a hidden window draws none.
            seconds: measured.as_ref().map_or(self.elapsed() as f64, |r| r.seconds) as u64,
            mic: measured.as_ref().map_or(live.mic, |r| r.mic),
            system: measured.as_ref().map_or(live.system, |r| r.system),
            problems: measured.as_ref().map_or_else(|| live.problems.clone(), |r| r.problems.clone()),
            started_by: live.started_by.clone(),
        });
        Status {
            version: env!("CARGO_PKG_VERSION").to_string(),
            recording,
            working: self
                .meetings
                .iter()
                .filter(|m| m.working())
                .map(|m| Job {
                    meeting: m.id.clone(),
                    step: self.step(m),
                    progress: m.step.filter(|_| !m.rewriting).map(|step| step.progress()),
                })
                .collect(),
            problems: self
                .meetings
                .iter()
                .filter(|m| !m.working())
                .filter_map(|m| Some(Problem { meeting: m.id.clone(), message: m.problem.clone()? }))
                .collect(),
            stopped: self
                .meetings
                .iter()
                .filter(|m| m.write_up_stopped && !m.working())
                .map(|m| m.id.clone())
                .collect(),
            window: desktop::window_showing(),
        }
    }

    pub fn service_start(&mut self, title: Option<String>, origin: Option<Origin>) -> Reply {
        if let Some(live) = &self.live {
            let title = self.meeting(&live.id).map(|m| m.title.clone()).unwrap_or_default();
            return Reply::error(format!("Runola is already recording \"{title}\""));
        }
        self.toast = None;
        self.start();
        let Some(live) = self.live.as_mut() else {
            let why = self.toast.as_ref().map(|(why, _)| why.clone());
            return Reply::error(why.unwrap_or_else(|| "Runola couldn't start recording".into()));
        };
        live.started_by = origin.as_ref().filter(|o| o.assistant).map(|o| o.by.clone());
        let mut id = live.id.clone();
        if let Some(title) = title.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()) {
            match self.retitle(&id, &title) {
                Ok(renamed) => id = renamed,
                Err(e) => self.say(format!("Couldn’t name the meeting: {e:#}")),
            }
        }
        if let Some(by) = origin.filter(|o| o.assistant).map(|o| o.by)
            && let Some(meeting) = self.meeting(&id)
        {
            // You should never be recorded without knowing, least of all by an assistant.
            desktop::notify_stop(
                &format!("{by} started recording"),
                "Runola is recording your microphone and the computer’s audio.",
                &meeting.uid,
            );
        }
        Reply::meeting(id)
    }

    pub fn service_stop(&mut self, origin: Option<Origin>) -> Reply {
        let Some(id) = self.live.as_ref().map(|live| live.id.clone()) else {
            return Reply::error("nothing is being recorded");
        };
        self.stop();
        if let Some(by) = origin.filter(|o| o.assistant).map(|o| o.by) {
            desktop::notify(&format!("{by} stopped recording"), "Runola is writing it up.", None);
        }
        Reply::meeting(id)
    }

    pub fn service_show(&mut self, query: &str) -> Reply {
        match self.known(query) {
            Ok(id) => {
                self.select(&id);
                Reply::meeting(id)
            }
            Err(why) => Reply::error(why),
        }
    }

    #[allow(dead_code)]
    pub fn service_write_up(&mut self, query: &str, again: bool) -> Reply {
        self.service_write_up_as(query, again, None)
    }

    pub fn service_write_up_as(&mut self, query: &str, again: bool, origin: Option<Origin>) -> Reply {
        let id = match self.known(query) {
            Ok(id) => id,
            Err(why) => return Reply::error(why),
        };
        if let Some(refused) = self.busy(&id) {
            return refused;
        }
        let assistant = origin.as_ref().is_some_and(|o| o.assistant);
        let done = self.meeting(&id).is_some_and(|m| m.stage == Stage::Done);
        match (again, done, assistant) {
            (true, _, true) => self.write_up_again_from_assistant(&id),
            (true, _, false) => self.write_up_again(&id),
            // Nothing is left to do.
            (false, true, _) => return Reply::meeting(id),
            (false, false, true) => self.write_up_from_assistant(&id),
            (false, false, false) => self.write_up(&id),
        }
        let started = self.meeting(&id).is_some_and(Meeting::working);
        if !started {
            let why = self.toast.as_ref().map(|(why, _)| why.clone());
            return Reply::error(why.unwrap_or_else(|| "Runola couldn't start writing it up".into()));
        }
        Reply { started, ..Reply::meeting(id) }
    }

    #[allow(dead_code)]
    pub fn service_rewrite(&mut self, query: &str) -> Reply {
        self.service_rewrite_as(query, None)
    }

    pub fn service_rewrite_as(&mut self, query: &str, origin: Option<Origin>) -> Reply {
        let id = match self.known(query) {
            Ok(id) => id,
            Err(why) => return Reply::error(why),
        };
        if let Some(refused) = self.busy(&id) {
            return refused;
        }
        if self.meeting(&id).is_some_and(|m| m.stage != Stage::Done) {
            return Reply::error("it has no notes yet: write it up instead");
        }
        if origin.as_ref().is_some_and(|o| o.assistant) {
            self.rewrite_notes_from_assistant(&id);
        } else {
            self.rewrite_notes(&id);
        }
        let started = self.meeting(&id).is_some_and(Meeting::working);
        Reply { started, ..Reply::meeting(id) }
    }

    pub fn service_retitle(&mut self, query: &str, title: &str) -> Reply {
        let id = match self.known(query) {
            Ok(id) => id,
            Err(why) => return Reply::error(why),
        };
        if self.meeting(&id).is_some_and(Meeting::working) {
            return Reply::error("it is being written up; rename it once that's done");
        }
        match self.retitle(&id, title) {
            Ok(renamed) => Reply::meeting(renamed),
            Err(e) => Reply::error(format!("{e:#}")),
        }
    }

    /// Moves a meeting to the trash for the command line, in this running Runola and under its
    /// claim. Refuses while the meeting is being edited, recorded, played or written up, or has
    /// unsaved notes.
    pub fn service_trash(&mut self, query: &str) -> Reply {
        let id = match self.known(query) {
            Ok(id) => id,
            Err(why) => return Reply::error(why),
        };
        if self.is_recording(&id) {
            return Reply::error("it is being recorded; stop recording first");
        }
        if self.meeting(&id).is_some_and(Meeting::working) {
            return Reply::error("it is being written up; wait until that finishes");
        }
        if self.playback.as_ref().is_some_and(|p| p.id == id) {
            return Reply::error("it is open in the player; close it first");
        }
        if self.editing.as_ref().is_some_and(|e| e.id == id) {
            return Reply::error("it is open for editing; finish or cancel the notes edit first");
        }
        if has_unsaved_notes(self, &id) {
            return Reply::error("it has unsaved notes; save or discard them first");
        }
        if self.engine.as_ref().is_some_and(|engine| engine.busy_elsewhere(&id)) {
            return Reply::error("it is being written up elsewhere (the command line, or an assistant)");
        }
        match self.trash_from_terminal(&id) {
            Ok(()) => Reply::meeting(id),
            Err(why) => Reply::error(why),
        }
    }

    /// A meeting changed on disk: shows it as it now is, unless the window is busy with it. A
    /// meeting whose folder is gone was moved to the trash by the command line, so it is dropped.
    pub fn service_changed(&mut self, query: &str) -> Reply {
        let query = query.trim();
        let on_disk = self.engine.as_ref().is_some_and(|engine| engine.resolve(query).is_ok());
        if !on_disk && self.meetings.iter().any(|m| m.id == query) {
            let id = query.to_string();
            if self.editing.as_ref().is_some_and(|e| e.id == id) {
                return Reply::error("it is open for editing; the notes edit was kept");
            }
            if self.is_recording(&id) || self.meeting(&id).is_some_and(Meeting::working) {
                return Reply::error("it is still being recorded or written up");
            }
            self.removed_from_library(&id);
            return Reply::ok();
        }
        let id = match self.known(query) {
            Ok(id) => id,
            Err(why) => return Reply::error(why),
        };
        if self.is_recording(&id) || self.meeting(&id).is_some_and(Meeting::working) {
            return Reply::meeting(id);
        }
        let Some(engine) = &self.engine else { return Reply::meeting(id) };
        match engine.reload(&id) {
            Ok(fresh) => {
                if let Some(m) = self.meeting_mut(&id) {
                    let (day, when, unread) = (m.day, m.when.clone(), m.unread);
                    *m = Meeting { day, when, unread, ..fresh };
                }
                // A name being typed in this meeting would now be typed over another's.
                if self.selected.as_deref() == Some(id.as_str()) {
                    self.renaming = None;
                }
                self.invalidate_search();
                Reply::meeting(id)
            }
            Err(e) => Reply::error(format!("{e:#}")),
        }
    }

    /// The folder of the meeting `query` means, making sure the window knows it.
    fn known(&mut self, query: &str) -> Result<String, String> {
        let Some(engine) = &self.engine else { return Err("Runola has no library open".into()) };
        let id = engine.resolve(query).map_err(|e| format!("{e:#}"))?;
        if self.meeting(&id).is_none() {
            // Made outside the window since it last looked: read the library again.
            self.refresh();
        }
        match self.meeting(&id) {
            Some(_) => Ok(id),
            None => Err(format!("Runola can't open \"{id}\"")),
        }
    }

    /// Why the meeting can't be written up now, if it can't.
    fn busy(&self, id: &str) -> Option<Reply> {
        if self.is_recording(id) {
            return Some(Reply::error("it is still being recorded"));
        }
        if self.meeting(id).is_some_and(Meeting::working) {
            return Some(Reply::error("it is already being written up"));
        }
        if self.engine.as_ref().is_some_and(|engine| engine.busy_elsewhere(id)) {
            return Some(Reply::error("it is being written up elsewhere (the command line, or an assistant)"));
        }
        None
    }

    /// Reads the library again, keeping the meetings the window already has as they are.
    pub fn refresh(&mut self) {
        let Some(engine) = &self.engine else { return };
        let Ok(fresh) = engine.meetings() else { return };
        let mut kept = std::mem::take(&mut self.meetings);
        self.meetings = fresh
            .into_iter()
            .map(|m| match kept.iter().position(|old| old.id == m.id) {
                Some(at) => kept.swap_remove(at),
                None => m,
            })
            .collect();
        // A meeting being recorded or written up stays, wherever it went.
        let live = self.live.as_ref().map(|l| l.id.clone());
        self.meetings.extend(kept.into_iter().filter(|m| m.working() || live.as_deref() == Some(m.id.as_str())));
        if self.selected.as_ref().is_some_and(|id| self.meeting(id).is_none()) {
            self.selected = None;
        }
        self.invalidate_search();
    }
}

impl App {
    /// What a meeting being written up is doing, in words: "transcribing… 40%, about 3 min left".
    pub(crate) fn step(&self, m: &Meeting) -> String {
        match (m.rewriting, m.step, m.stage) {
            (true, _, _) => "writing the notes again…".into(),
            (_, Some(step), _) => step.words(m.time_left.left(self.now)),
            (_, None, Stage::Transcribing) => "transcribing…".into(),
            _ => "writing the notes…".into(),
        }
    }
}

/// Whether the meeting has notes saved in memory that haven't reached disk yet. This is the
/// one place to swap for `App::has_unsaved_notes(&self, id: &str)` when that lands.
fn has_unsaved_notes(app: &App, id: &str) -> bool {
    app.meeting(id).is_some_and(|m| m.unsaved_notes.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_meeting_trashed_by_the_command_line_is_refused_when_busy_and_then_dropped() {
        let tmp = tempfile::tempdir().unwrap();
        let library = runola_core::store::Library::open(tmp.path()).unwrap();
        let meeting = library.create("Pricing call", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
        meeting.set_notes("- mine").unwrap();
        let engine = crate::engine::Engine::on_library(library, Arc::new(|| {}));
        let mut app = App { meetings: engine.meetings().unwrap(), engine: Some(engine), ..App::default() };
        let id = app.meetings[0].id.clone();
        app.select(&id);

        // While the notes are open for editing, the command line may not trash the meeting.
        app.editing = Some(crate::app::NotesEdit {
            id: id.clone(),
            edit: rune::TextEdit::new("- unsaved"),
            saved: "- mine".into(),
            before: "- mine".into(),
            was_edited: false,
        });
        let refused = app.service_trash(&id);
        assert!(!refused.ok && refused.error.as_deref().unwrap_or_default().contains("editing"), "{refused:?}");
        app.editing = None;
        app.meeting_mut(&id).unwrap().unsaved_notes = Some("couldn't save".into());
        let refused = app.service_trash(&id);
        assert!(!refused.ok && refused.error.as_deref().unwrap_or_default().contains("unsaved notes"), "{refused:?}");
        app.meeting_mut(&id).unwrap().unsaved_notes = None;
        app.playback = Some(crate::app::Playback { id: id.clone(), position: 0.0, playing: true });
        let refused = app.service_trash(&id);
        assert!(!refused.ok && refused.error.as_deref().unwrap_or_default().contains("player"), "{refused:?}");
        app.playback = None;

        let done = app.service_trash(&id);
        assert!(done.ok, "{done:?}");
        assert_eq!(done.meeting.as_deref(), Some(id.as_str()));
        assert!(app.meeting(&id).is_none(), "gone from the list");
        assert!(app.selected.is_none(), "and Home is open");
        assert_eq!(app.toast.as_ref().map(|(said, _)| said.as_str()), Some("Moved to the trash from a terminal"));
        assert!(app.undo.is_none(), "no Undo toast for a trash from the terminal");
        assert!(!tmp.path().join(&id).exists(), "the folder left the library");
    }
}
