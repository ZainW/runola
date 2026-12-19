//! What the running Runola does when asked from outside the window: by the command line, a
//! hotkey or an assistant. Everything here runs on the app's thread, by way of
//! `desktop::answer`, so it changes the same state the window shows.

use runola_core::control::{Job, Origin, Problem, Recording, Reply, Status};
use runola_core::pipeline::{JobOrigin, MEETING_CHANGED, MeetingJob};

use crate::app::{App, Meeting, Stage};
use crate::desktop;

/// Refused when the folder no longer holds the meeting the caller resolved.
const CHANGED_TRASH: &str = "the meeting changed while you were deciding; nothing was moved";
const CHANGED: &str = "the meeting changed while you were deciding; nothing was changed";

impl App {
    pub fn service_status(&self) -> Status {
        let measured = self.engine.as_ref().and_then(|engine| engine.recording());
        let recording = self.live.as_ref().map(|live| Recording {
            meeting: live.id.clone(),
            uid: self.meeting(&live.id).map(|m| m.uid.clone()),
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
            starting: self.starting.as_ref().filter(|start| !start.cancel.is_cancelled()).map(|start| start.uid()),
            start_failed: self.start_failed.clone(),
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

    pub fn request_recording(
        &mut self,
        title: Option<String>,
        origin: Option<Origin>,
        reply: impl FnOnce(Reply) -> bool,
    ) {
        if self.accept_recording(reply) {
            self.start_from_hotkey(title, origin);
        }
    }

    fn accept_recording(&mut self, reply: impl FnOnce(Reply) -> bool) -> bool {
        if self.starting.is_some() {
            reply(Reply::error("Runola is already starting a recording"));
        } else if let Some(live) = &self.live {
            let title = self.meeting(&live.id).map(|m| m.title.clone()).unwrap_or_default();
            reply(Reply::error(format!("Runola is already recording \"{title}\"")));
        } else if self.engine.is_none() {
            reply(Reply::error(self.unavailable.as_deref().unwrap_or("Runola is still starting")));
        } else {
            let start = crate::engine::RecordingStart::default();
            if reply(Reply { pending: true, ..Reply::meeting(start.uid()) }) {
                self.toast = None;
                self.start_failed = None;
                self.starting = Some(start);
                return true;
            }
        }
        false
    }

    #[cfg(test)]
    pub fn service_start(&mut self, title: Option<String>, origin: Option<Origin>) -> Reply {
        let mut answer = None;
        self.request_recording(title, origin, |reply| {
            answer = Some(reply);
            true
        });
        answer.unwrap()
    }

    pub fn service_stop(&mut self, origin: Option<Origin>) -> Reply {
        if let Some(start) = &self.starting {
            start.cancel.cancel();
            return Reply { cancelled_start: true, ..Reply::meeting(start.uid()) };
        }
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
        self.service_write_up_request(query, "", again, None)
    }

    /// Old callers that didn't carry a uid. New requests go through
    /// [`Self::service_write_up_request`]; old CLI/MCP requests without a uid are people's for
    /// one update, as control::Request::WriteUp documents.
    #[allow(dead_code)]
    pub fn service_write_up_as(&mut self, query: &str, again: bool, origin: Option<Origin>) -> Reply {
        self.service_write_up_request(query, "", again, origin)
    }

    pub fn service_write_up_request(&mut self, query: &str, uid: &str, again: bool, origin: Option<Origin>) -> Reply {
        let id = match self.known(query) {
            Ok(id) => id,
            Err(why) => return Reply::error(why),
        };
        let target = match self.requested_write_up(&id, uid, origin) {
            Ok(target) => target,
            Err(why) => return Reply::error(why),
        };
        if let Some(refused) = self.busy(&id) {
            return refused;
        }
        let done = self.meeting(&id).is_some_and(|m| m.stage == Stage::Done);
        match (again, done) {
            (true, _) => self.write_up_again_with(target),
            // Nothing is left to do.
            (false, true) => return Reply::meeting(id),
            (false, false) => self.write_up_with(target, false),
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
        self.service_rewrite_request(query, "", None)
    }

    #[allow(dead_code)]
    pub fn service_rewrite_as(&mut self, query: &str, origin: Option<Origin>) -> Reply {
        self.service_rewrite_request(query, "", origin)
    }

    pub fn service_rewrite_request(&mut self, query: &str, uid: &str, origin: Option<Origin>) -> Reply {
        let id = match self.known(query) {
            Ok(id) => id,
            Err(why) => return Reply::error(why),
        };
        let target = match self.requested_write_up(&id, uid, origin) {
            Ok(target) => target,
            Err(why) => return Reply::error(why),
        };
        if let Some(refused) = self.busy(&id) {
            return refused;
        }
        if self.meeting(&id).is_some_and(|m| m.stage != Stage::Done) {
            return Reply::error("it has no notes yet: write it up instead");
        }
        self.rewrite_notes_with(target);
        let started = self.meeting(&id).is_some_and(Meeting::working);
        Reply { started, ..Reply::meeting(id) }
    }

    fn requested_write_up(&self, id: &str, uid: &str, origin: Option<Origin>) -> Result<MeetingJob, String> {
        let row = self.meeting(id).ok_or(MEETING_CHANGED)?;
        let uid = if uid.is_empty() { &row.uid } else { uid };
        if uid != row.uid || self.meeting_uid_matches(id, uid).is_err() {
            return Err(MEETING_CHANGED.into());
        }
        let origin =
            if origin.is_some_and(|origin| origin.assistant) { JobOrigin::Assistant } else { JobOrigin::Person };
        Ok(MeetingJob::new(id, uid, origin))
    }

    #[allow(dead_code)]
    pub fn service_retitle(&mut self, query: &str, title: &str) -> Reply {
        self.service_retitle_request(query, "", title)
    }

    pub fn service_retitle_request(&mut self, query: &str, uid: &str, title: &str) -> Reply {
        let id = match self.known(query) {
            Ok(id) => id,
            Err(why) => return Reply::error(why),
        };
        if let Err(why) = self.meeting_uid_matches(&id, uid) {
            return Reply::error(why);
        }
        if self.meeting(&id).is_some_and(Meeting::working) {
            return Reply::error("it is being written up; rename it once that's done");
        }
        match self.retitle(&id, title) {
            Ok(renamed) => Reply::meeting(renamed),
            Err(e) => Reply::error(format!("{e:#}")),
        }
    }

    /// Whether the folder still holds the meeting the caller resolved. No uid is an older
    /// client from before requests carried one: still accepted as the person asked.
    fn meeting_uid_matches(&self, folder: &str, uid: &str) -> Result<(), String> {
        if uid.is_empty() {
            return Ok(());
        }
        let Some(engine) = self.engine.as_ref() else { return Err("Runola has no library open".into()) };
        let current =
            runola_core::store::Meeting::load(engine.library_root().join(folder)).map_err(|_| CHANGED.to_string())?;
        if current.id() != folder || current.uid() != uid {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    /// Old callers without a uid: look up the meeting the window is showing under this name.
    #[allow(dead_code)]
    pub fn service_trash(&mut self, query: &str) -> Reply {
        let uid = self.meeting(query).map(|m| m.uid.clone()).unwrap_or_default();
        self.service_trash_request(query, &uid)
    }

    /// Moves a meeting to the trash for the command line, in this running Runola and under its
    /// claim. Refuses while the meeting is being edited, recorded, played or written up, or has
    /// unsaved notes, and refuses if the folder now holds another meeting than the one the
    /// caller resolved.
    pub fn service_trash_request(&mut self, query: &str, uid: &str) -> Reply {
        let id = match self.known(query) {
            Ok(id) => id,
            Err(_) => return Reply::error(CHANGED_TRASH),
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
        if self.has_unsaved_notes(&id) {
            return Reply::error("it has unsaved notes; save or discard them first");
        }
        if self.engine.as_ref().is_some_and(|engine| engine.busy_elsewhere(&id)) {
            return Reply::error("it is being written up elsewhere (the command line, or an assistant)");
        }
        let Some(engine) = self.engine.as_ref() else { return Reply::error("Runola has no library open") };
        let root = engine.library_root().to_path_buf();
        let library = match runola_core::store::Library::open(&root) {
            Ok(library) => library,
            Err(e) => return Reply::error(format!("{e:#}")),
        };
        let mut meeting = match library.load_exact(&id) {
            Ok(Some(meeting)) => meeting,
            _ => return Reply::error(CHANGED_TRASH),
        };
        if std::fs::symlink_metadata(meeting.dir()).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Reply::error("it is a link, not a folder in the library, so it wasn't moved");
        }
        let claim = match meeting.claim() {
            Ok(claim) => claim,
            Err(e) if e.is::<runola_core::store::Busy>() => return Reply::error(format!("{e:#}")),
            Err(e) => return Reply::error(format!("{e:#}")),
        };
        if !claim.is_cross_process() {
            return Reply::error("it can't be locked against other Runolas: the runtime lock folder isn't usable");
        }
        if meeting.reload().is_err() || meeting.id() != id || meeting.uid() != uid {
            return Reply::error(CHANGED_TRASH);
        }
        let dir = match std::fs::canonicalize(meeting.dir()) {
            Ok(dir) => dir,
            Err(e) => return Reply::error(format!("finding the meeting's folder: {e}")),
        };
        let moved = runola_core::trash::to_trash(&dir);
        drop(claim);
        if let Err(e) = moved {
            return Reply::error(format!("moving the meeting to the trash: {e}"));
        }
        self.removed_from_library(&id);
        self.say("Moved to the trash from a terminal");
        Reply::meeting(id)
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
        let on_screen = self.in_sight(&id);
        match engine.reload(&id) {
            Ok(fresh) => {
                // Read here is read on disk too, or the next launch would call it news.
                if fresh.unread && on_screen {
                    let _ = engine.mark_notes_read(&id);
                }
                if let Some(m) = self.meeting_mut(&id) {
                    // What is on disk now, so a write-up the command line finished is unread; one
                    // for the meeting on screen is read as it lands.
                    let (day, when) = (m.day, m.when.clone());
                    let unread = fresh.unread && !on_screen;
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
            .map(|m| match kept.iter().position(|old| old.id == m.id && old.uid == m.uid) {
                Some(at) => kept.swap_remove(at),
                None => m,
            })
            .collect();
        self.sync_unsaved_targets();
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_control_client_can_see_and_stop_a_pending_start() {
        use runola_core::control::{self, Request};
        use std::sync::mpsc;
        use std::time::Duration;

        let folder = tempfile::tempdir().unwrap();
        let socket = folder.path().join("c");
        let library = runola_core::store::Library::open(folder.path().join("library")).unwrap();
        let engine = crate::engine::Engine::on_library(library, Arc::new(|| {}));
        let (send, requests) = mpsc::channel::<(Request, mpsc::SyncSender<Reply>)>();
        let (fail, failure) = mpsc::channel();
        let ui = std::thread::spawn(move || {
            let mut app = App { engine: Some(engine), ..App::default() };
            for (request, answer) in requests {
                match request {
                    Request::Start { .. } => {
                        // Hold the audio connection after acceptance until the test releases it.
                        assert!(app.accept_recording(|reply| answer.send(reply).is_ok()));
                    }
                    Request::Status => {
                        if failure.try_recv().is_ok() {
                            app.complete_start(Err(anyhow::anyhow!("no audio device")), None, None);
                        }
                        answer.send(Reply { status: Some(app.service_status()), ..Reply::ok() }).unwrap();
                    }
                    Request::Stop { origin } => {
                        answer.send(app.service_stop(origin)).unwrap();
                        app.start_from_hotkey(None, None);
                        assert!(!app.recording_or_starting());
                        assert!(app.engine.as_ref().unwrap().meetings().unwrap().is_empty());
                    }
                    Request::Quit => {
                        answer.send(Reply::ok()).unwrap();
                        break;
                    }
                    _ => panic!("unexpected request"),
                }
            }
        });
        let _server = control::serve_at(&socket, move |request| {
            let (reply, result) = mpsc::sync_channel(1);
            send.send((request, reply)).unwrap();
            result.recv().unwrap()
        })
        .unwrap();
        let call = |request| control::call_at(&socket, &request, Duration::from_secs(2)).unwrap();
        let start = || call(Request::Start { title: None, origin: Some(Origin::assistant("Test assistant")) });
        let accepted = start();
        assert!(accepted.ok && accepted.pending && accepted.meeting.is_some(), "{accepted:?}");
        let status = call(Request::Status).status.unwrap();
        assert_eq!(status.starting, accepted.meeting);
        assert!(status.recording.is_none());
        let stopped = call(Request::Stop { origin: Some(Origin::assistant("Test assistant")) });
        assert!(stopped.ok && stopped.cancelled_start);
        assert_eq!(stopped.meeting, accepted.meeting);
        let status = call(Request::Status).status.unwrap();
        assert!(status.starting.is_none() && status.recording.is_none() && status.start_failed.is_none());

        let accepted = start();
        assert!(accepted.ok && accepted.pending);
        fail.send(()).unwrap();
        let status = call(Request::Status).status.unwrap();
        let problem = status.start_failed.unwrap();
        assert_eq!(Some(problem.meeting), accepted.meeting);
        assert!(problem.message.contains("no audio device"));
        assert!(status.starting.is_none() && status.recording.is_none());
        assert!(call(Request::Quit).ok);
        ui.join().unwrap();
    }

    #[test]
    fn a_stop_while_the_hotkey_is_connecting_cancels_that_recording() {
        let start = crate::engine::RecordingStart::default();
        let mut s = App { starting: Some(start.clone()), ..App::default() };
        assert!(s.outlives_its_window());
        assert!(s.service_status().recording.is_none(), "the microphone isn't ready yet");
        assert!(!s.service_start(None, None).ok);
        assert!(s.service_stop(None).ok);
        assert!(start.cancel.is_cancelled());
        assert!(s.live.is_none());
    }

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
        let uid = app.meeting(&id).unwrap().uid.clone();
        app.unsaved.insert(uid.clone(), crate::unsaved::Unsaved::new(&id, "First", "ship friday", "disk full", false));
        let refused = app.service_trash(&id);
        assert!(!refused.ok && refused.error.as_deref().unwrap_or_default().contains("unsaved notes"), "{refused:?}");
        app.unsaved.remove(&uid);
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

    #[test]
    fn a_meeting_swapped_into_the_folder_after_resolving_is_not_trashed() {
        let tmp = tempfile::tempdir().unwrap();
        let library = runola_core::store::Library::open(tmp.path()).unwrap();
        let first = library.create("First", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
        let second = library.create("Second", "2026-11-11T09:00:00[UTC]".parse().unwrap()).unwrap();
        let (first_dir, second_dir) = (first.dir().to_path_buf(), second.dir().to_path_buf());
        let folder = first.id();
        let engine = crate::engine::Engine::on_library(library, Arc::new(|| {}));
        let mut app = App { meetings: engine.meetings().unwrap(), engine: Some(engine), ..App::default() };
        app.select(&folder);

        // Another meeting takes the folder after the CLI resolved and confirmed it.
        let aside = tmp.path().join("aside");
        std::fs::rename(&first_dir, &aside).unwrap();
        std::fs::rename(&second_dir, &first_dir).unwrap();
        std::fs::rename(&aside, &second_dir).unwrap();

        let refused = app.service_trash(&folder);
        assert!(!refused.ok, "{refused:?}");
        assert!(
            refused
                .error
                .as_deref()
                .unwrap_or_default()
                .contains("the meeting changed while you were deciding; nothing was moved"),
            "{refused:?}"
        );
        assert!(
            first_dir.join("meeting.json").is_file() && second_dir.join("meeting.json").is_file(),
            "both still there"
        );
    }
}
