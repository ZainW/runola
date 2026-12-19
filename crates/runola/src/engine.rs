//! The real thing behind the window: the library on disk, recording, writing meetings up in
//! the background, and noticing when a call starts. Everything here goes through `runola-core`.

use std::collections::{HashMap, HashSet, hash_map::Entry};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{Context, Result};
use jiff::ZonedDateTime;
use rune::Waker;
use runola_core::capture::Capture;
use runola_core::config::{Config, LocalModel};
use runola_core::detect::{MeetingDetector, MicEvent, Watcher};
use runola_core::import;
use runola_core::jobs::{Cancel, Cancelled};
use runola_core::pipeline::{self, JobOrigin, MeetingJob, Step};
use runola_core::playback::Player;
use runola_core::retention::{self, KeepAudio};
use runola_core::store::{self, DEFAULT_TITLE, Library, Status};
use runola_core::stt::{Transcript, YOU};
use runola_core::trash::to_trash;

use crate::app::{Meeting, ModelFetch, Rough, Stage, Turn, Voice};
use crate::doc;

/// The rough transcript during a call, where this build transcribes on this computer.
#[cfg(feature = "local")]
mod live {
    use std::sync::{Arc, Mutex};

    use rune::Waker;
    use runola_core::capture::{Hearing, Listener};
    use runola_core::config::LocalModel;
    use runola_core::stt::local::live::{Kind, State};
    use runola_core::stt::local::models;

    use crate::app::{ModelFetch, Rough, RoughKind, RoughLine, RoughState};

    pub use runola_core::stt::local::live::LiveTranscript as Transcript;

    pub fn listener() -> Option<(Listener, Hearing)> {
        Some(runola_core::stt::local::live::listener())
    }

    pub fn start(hearing: Hearing) -> Option<Transcript> {
        match models::dir().and_then(|dir| Transcript::start(dir, hearing)) {
            Ok(transcript) => Some(transcript),
            Err(e) => {
                log::warn!("couldn't start the rough transcript: {e:#}");
                None
            }
        }
    }

    pub fn rough(transcript: &Transcript, revision: Option<u64>) -> Option<Rough> {
        let now = transcript.snapshot(revision)?;
        Some(Rough {
            state: match now.state {
                State::GettingModels(percent) => RoughState::GettingModels(percent),
                State::Starting => RoughState::Starting,
                State::Listening => RoughState::Listening,
                State::Failed(why) => RoughState::Failed(why),
            },
            lines: now
                .lines
                .into_iter()
                .map(|line| RoughLine {
                    id: line.id,
                    kind: match line.kind {
                        Kind::Me => RoughKind::Me,
                        Kind::Others => RoughKind::Others,
                        Kind::Skipped => RoughKind::Skipped,
                    },
                    at: (line.start_ms / 1000) as u32,
                    until: line.end_ms.div_ceil(1000) as u32,
                    text: line.text,
                })
                .collect(),
            revision: now.revision,
        })
    }

    /// How much of what `model` needs is still to be downloaded, in bytes.
    pub fn missing(model: LocalModel) -> u64 {
        models::dir().map_or(0, |dir| models::missing(&dir, models::recogniser(model)))
    }

    /// Deletes the models nothing uses any more, saying how many bytes that freed.
    pub fn remove_retired() -> u64 {
        match models::dir().and_then(|dir| models::remove_retired(&dir)) {
            Ok(freed) => freed,
            Err(e) => {
                log::warn!("couldn't remove a model nothing uses any more: {e:#}");
                0
            }
        }
    }

    /// Downloads what `model` needs, saying how far it has got in `state` and waking the
    /// window whenever that changes.
    pub fn fetch(model: LocalModel, state: Arc<Mutex<ModelFetch>>, waker: Waker) {
        let set = move |now: ModelFetch| {
            *state.lock().unwrap_or_else(|e| e.into_inner()) = now;
            waker();
        };
        std::thread::spawn(move || {
            let mut shown = None;
            let fetched = models::dir().and_then(|dir| {
                models::ensure(&dir, models::recogniser(model), &mut |got, of| {
                    let percent = (got * 100 / of.max(1)).min(100) as u8;
                    if shown != Some(percent) {
                        shown = Some(percent);
                        set(ModelFetch::Fetching(Some(percent)));
                    }
                })
            });
            match fetched {
                Ok(_) => set(ModelFetch::Done),
                Err(e) => {
                    log::warn!("couldn't download the models for {}: {e:#}", model.name());
                    set(ModelFetch::Failed(format!("{e:#}")));
                }
            }
        });
    }
}

/// This build has no engine of its own, so there is never a rough transcript.
#[cfg(not(feature = "local"))]
mod live {
    use std::sync::{Arc, Mutex};

    use rune::Waker;
    use runola_core::capture::{Hearing, Listener};
    use runola_core::config::LocalModel;

    use crate::app::{ModelFetch, Rough};

    pub enum Transcript {}

    pub fn listener() -> Option<(Listener, Hearing)> {
        None
    }

    pub fn start(_: Hearing) -> Option<Transcript> {
        None
    }

    pub fn rough(transcript: &Transcript, _: Option<u64>) -> Option<Rough> {
        match *transcript {}
    }

    pub fn missing(_: LocalModel) -> u64 {
        0
    }

    pub fn remove_retired() -> u64 {
        0
    }

    pub fn fetch(_: LocalModel, state: Arc<Mutex<ModelFetch>>, waker: Waker) {
        *state.lock().unwrap_or_else(|e| e.into_inner()) =
            ModelFetch::Failed("this copy of Runola can't transcribe on this computer".into());
        waker();
    }
}

/// News from the engine's background workers.
pub enum Update {
    Watching(Watcher),
    Step(String, Step),
    Finished(String, Result<(), String>),
    WriteUpStopped(String),
    /// A meeting nobody had named was named from its notes, which moved its folder: the old
    /// id, the new one, and the title.
    Renamed(String, String, String),
    /// Another Runola (the command line, an assistant) got to the meeting first.
    Elsewhere(String),
    /// How much of the file being imported has been read, 0 to 1.
    Importing(f32),
    /// The import is done: the new meeting's id, or why there is none.
    Imported(Result<MeetingJob, String>),
    /// The import was stopped, and left nothing.
    ImportStopped,
    /// These meetings' recordings were deleted, after so many days; those `restored` were
    /// noted as deleted by a removal that was cut off, and keep theirs after all.
    Audio {
        removed: Vec<String>,
        days: u32,
        restored: Vec<String>,
    },
    /// A meeting moved to the trash is back in the library, or couldn't be brought back.
    Restored(String, Result<(), String>),
}

/// A recording in progress.
pub struct Recording {
    pub seconds: f64,
    /// The microphone's and the system audio's levels, as meter positions from 0 to 1.
    pub mic: f32,
    pub system: f32,
    /// Things that have gone wrong without ending it.
    pub problems: Vec<String>,
    /// The audio can no longer be saved, so it has to be stopped; why is among the problems.
    pub failed: bool,
}

/// What call detection noticed.
pub struct Detected {
    /// The app that has just started a call. Reported once per call.
    pub started: Option<String>,
    /// A call is still settling: look again in a few seconds.
    pub settling: bool,
    /// Some meeting app holds the microphone right now.
    pub on_call: bool,
}

/// How a recording ended.
pub struct Stopped {
    /// Things that went wrong without ending it, such as a microphone that wasn't there.
    pub problems: Vec<String>,
    /// Neither track heard anything, so there is nothing to write up.
    pub silent: bool,
    /// Silent with no notes either, so the meeting's folder was removed.
    pub discarded: bool,
}

/// A capture ready to hand to the window, with its meeting still claimed.
pub struct Started {
    meeting: Meeting,
    capture: Connecting,
    claim: store::Claim,
    hearing: Option<runola_core::capture::Hearing>,
}

#[derive(Clone)]
pub struct RecordingStart {
    pub cancel: Cancel,
    at: ZonedDateTime,
}

impl Default for RecordingStart {
    fn default() -> Self {
        Self { cancel: Cancel::default(), at: ZonedDateTime::now() }
    }
}

impl RecordingStart {
    pub fn uid(&self) -> String {
        store::uid_for(&self.at)
    }
}

/// A connection that is cancelled or never attaches keeps neither audio nor a meeting.
struct Connecting {
    capture: Option<Capture>,
    dir: PathBuf,
}

impl Drop for Connecting {
    fn drop(&mut self) {
        if let Some(capture) = self.capture.take() {
            let _ = capture.stop();
            if let Err(e) = std::fs::remove_dir_all(&self.dir) {
                log::warn!("couldn't discard an unstarted recording: {e:#}");
            }
        }
    }
}

struct WriteUp {
    cancel: Arc<Cancel>,
    running: bool,
    target: MeetingJob,
}

pub struct Engine {
    library: Library,
    /// Reserved before the first frame, run afterwards, oldest first.
    recovery: Vec<(Arc<Cancel>, String)>,
    /// Eligible write-ups waiting for the person to resolve recovered notes, by meeting uid.
    deferred_write_ups: HashSet<String>,
    /// The recording in progress, and the meeting it belongs to.
    capture: Option<(String, Capture)>,
    /// Held while recording, so no other Runola writes the meeting up underneath it.
    claim: Option<store::Claim>,
    /// The rough transcript of the recording in progress, when it is turned on.
    live: Option<live::Transcript>,
    /// Downloading the rough transcript's models, when Settings asked for it.
    fetch: Arc<Mutex<ModelFetch>>,
    /// Downloading a model ahead of the next meeting, when Settings asked for it, and which.
    fetch_chosen: Arc<Mutex<ModelFetch>>,
    fetching: Mutex<Option<LocalModel>>,
    /// The meeting being played back.
    player: Option<(String, Player)>,
    /// The meeting in the player, shared with sweeps, which never delete its audio.
    playing: Arc<Mutex<Option<String>>>,
    /// How fast recordings play, which a new player starts at.
    speed: f64,
    /// Saves the speed in the settings off the window's thread, since saving reads the
    /// keyring. Started the first time the speed changes.
    speed_saver: Option<Sender<f64>>,
    updates_tx: Sender<Update>,
    updates_rx: Receiver<Update>,
    /// The meetings this process is writing up, or will once those before them are done. A
    /// second start of one of them is let go: it would only find the meeting claimed.
    working: Arc<Mutex<HashMap<String, WriteUp>>>,
    /// Stops the import under way, while there is one.
    importing: Arc<Mutex<Option<Cancel>>>,
    waker: Waker,
    mic_events: Receiver<MicEvent>,
    /// Kept alive so detection keeps running. `None` where it isn't available.
    pub watcher: Option<Watcher>,
    detector: MeetingDetector,
}

impl Engine {
    #[cfg(test)]
    pub fn open(waker: Waker) -> Result<Engine> {
        Self::from_config(waker, &Config::for_launch()?)
    }

    pub fn from_config(waker: Waker, config: &Config) -> Result<Engine> {
        let library = Library::open(config.library_dir()?)?;
        let speed = crate::app::nearest_speed(config.playback.speed as f64);
        Ok(Engine { speed, ..Engine::on(library, waker) })
    }

    /// Connecting to the audio server can wait. Recording by hand doesn't need it.
    pub fn watch_calls(&mut self) {
        let (mic_tx, mic_events) = channel();
        self.mic_events = mic_events;
        let (updates, wake) = (self.updates_tx.clone(), self.waker.clone());
        std::thread::spawn(move || {
            let on_event = wake.clone();
            if let Ok(watcher) = Watcher::start(move |event| {
                let _ = mic_tx.send(event);
                on_event();
            }) {
                let _ = updates.send(Update::Watching(watcher));
                wake();
            }
        });
    }

    /// An engine on `library` that notices no calls.
    fn on(library: Library, waker: Waker) -> Engine {
        let (updates_tx, updates_rx) = channel();
        Engine {
            library,
            recovery: Vec::new(),
            deferred_write_ups: HashSet::new(),
            capture: None,
            claim: None,
            live: None,
            fetch: Arc::default(),
            fetch_chosen: Arc::default(),
            fetching: Mutex::default(),
            player: None,
            playing: Arc::default(),
            speed: 1.0,
            speed_saver: None,
            updates_tx,
            updates_rx,
            working: Arc::default(),
            importing: Arc::default(),
            waker,
            mic_events: channel().1,
            watcher: None,
            detector: MeetingDetector::default(),
        }
    }

    /// An engine on `library` alone, for tests elsewhere in the window.
    #[cfg(test)]
    pub fn on_library(library: Library, waker: Waker) -> Engine {
        Engine::on(library, waker)
    }

    /// The folder meetings are kept in.
    pub fn library_root(&self) -> &Path {
        self.library.root()
    }

    /// Keeps meetings in `dir` from now on, and gives the meetings already there. Refused while
    /// recording or writing up, since that meeting's folder is in the old one. The old folder
    /// goes only if it is the default one Runola made on first launch and is still empty.
    pub fn move_library(&mut self, dir: &Path) -> Result<Vec<Meeting>> {
        if self.capture.is_some() {
            anyhow::bail!("stop recording first, then choose where meetings are kept");
        }
        if !self.working.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
            anyhow::bail!("wait until the meetings being written up are done, then choose again");
        }
        if self.importing.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
            anyhow::bail!("wait until the recording being imported is in, then choose again");
        }
        let library = Library::open(dir)?;
        writable(dir)?;
        let old = std::mem::replace(&mut self.library, library);
        if old.root() != self.library.root()
            && runola_core::config::default_library_dir().is_ok_and(|default| default == old.root())
        {
            // Fails, harmlessly, unless the folder is empty.
            let _ = std::fs::remove_dir(old.root());
        }
        self.meetings()
    }

    /// Every meeting, newest first, without its notes or transcript.
    pub fn meetings(&self) -> Result<Vec<Meeting>> {
        Ok(Self::summaries(&self.library.meetings()?))
    }

    fn summaries(meetings: &[store::Meeting]) -> Vec<Meeting> {
        let now = ZonedDateTime::now();
        meetings.iter().map(|m| summary(m, &now)).collect()
    }

    fn find(&self, id: &str) -> Result<store::Meeting> {
        store::Meeting::load(self.library.root().join(id))
    }

    /// The folder of the meeting someone outside the window means: `last`, an id, a folder
    /// name, or part of one. Never anything outside the library.
    pub fn resolve(&self, query: &str) -> Result<String> {
        Ok(self.library.find(query)?.id())
    }

    /// Reads a meeting's notes and transcript from disk.
    pub fn load(&self, m: &mut Meeting) {
        load_from(self.library.root(), m);
    }

    /// A meeting as it now is on disk, read in full.
    pub fn reload(&self, id: &str) -> Result<Meeting> {
        let mut m = summary(&self.find(id)?, &ZonedDateTime::now());
        self.load(&mut m);
        m.guess_names();
        Ok(m)
    }

    /// The hotkey can start Runola itself. Connect on a worker in that case.
    pub fn connect(&self, start: RecordingStart, title: Option<String>) -> impl FnOnce() -> Result<Started> + use<> {
        let library = self.library.clone();
        move || Self::start_in(&library, &start, title.as_deref().unwrap_or(DEFAULT_TITLE))
    }

    fn start_in(library: &Library, start: &RecordingStart, title: &str) -> Result<Started> {
        start.cancel.check()?;
        // Only a live transcript with Soniox selected depends on whether a key exists.
        let config = Config::peek().ok().and_then(|file| {
            if file.stt.local.live && file.stt.engine == runola_core::config::SttEngine::Soniox {
                Config::load().ok()
            } else {
                Some(file)
            }
        });
        start.cancel.check()?;
        let on_disk = library.create(title, start.at.clone())?;
        // Nothing was recorded, so the folder made a moment ago would only be clutter.
        let discard = |e: anyhow::Error| {
            let _ = std::fs::remove_dir_all(on_disk.dir());
            e
        };
        let claim = on_disk.claim().map_err(discard)?;
        // Read afresh each time, so a microphone just chosen in Settings is the one used.
        let microphone = config.as_ref().and_then(|config| config.capture.microphone.clone());
        // The rough transcript never holds the recording up: it hears only what the recording
        // offers it, and gets its models and starts on a thread of its own.
        let (listener, hearing) = config.filter(Config::live_transcript).and_then(|_| live::listener()).unzip();
        start.cancel.check().map_err(discard)?;
        let capture = Capture::connect_paused(on_disk.dir(), microphone.as_deref(), listener).map_err(discard)?;
        let capture = Connecting { capture: Some(capture), dir: on_disk.dir().to_owned() };
        start.cancel.check()?;
        let mut m = summary(&on_disk, &start.at);
        m.stage = Stage::Recording;
        m.interrupted = false;
        m.when = "now".into();
        m.loaded = true;
        Ok(Started { meeting: m, capture, claim, hearing })
    }

    pub fn start(&mut self) -> Result<Meeting> {
        let started = Self::start_in(&self.library, &RecordingStart::default(), DEFAULT_TITLE)?;
        Ok(self.attach(started))
    }

    pub fn attach(&mut self, mut started: Started) -> Meeting {
        self.claim = Some(started.claim);
        let capture = started.capture.capture.take().expect("a capture is handed over only once");
        capture.begin();
        self.capture = Some((started.meeting.id.clone(), capture));
        // Only once the recording has started, so a recording that couldn't start downloads nothing.
        self.live = started.hearing.and_then(live::start);
        started.meeting
    }

    /// How the recording in progress is going.
    pub fn recording(&self) -> Option<Recording> {
        let (_, capture) = self.capture.as_ref()?;
        let levels = capture.levels();
        Some(Recording {
            seconds: capture.elapsed().as_secs_f64(),
            mic: meter(levels.mic),
            system: meter(levels.system),
            problems: capture.problems(),
            failed: capture.failed(),
        })
    }

    /// The rough transcript of the recording in progress, if it is on and has changed since
    /// `revision`.
    pub fn rough(&self, revision: Option<u64>) -> Option<Rough> {
        live::rough(self.live.as_ref()?, revision)
    }

    /// How much the rough transcript has to download before it can start, in bytes.
    pub fn rough_download() -> u64 {
        live::missing(LocalModel::Parakeet)
    }

    /// Downloads what the rough transcript needs, in the background, unless that is under way.
    /// [`Engine::rough_fetch`] says how it is going.
    pub fn fetch_rough_models(&self) {
        let mut fetch = self.fetch.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*fetch, ModelFetch::Fetching(_)) {
            return;
        }
        *fetch = ModelFetch::Fetching(None);
        drop(fetch);
        live::fetch(LocalModel::Parakeet, self.fetch.clone(), self.waker.clone());
    }

    pub fn rough_fetch(&self) -> ModelFetch {
        self.fetch.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// How much `model` has to download before a meeting can be transcribed with it, in bytes.
    pub fn model_download(model: LocalModel) -> u64 {
        live::missing(model)
    }

    /// Downloads what `model` needs now, rather than with the next meeting, unless a model is
    /// downloading already, saying whether it started. [`Engine::model_fetch`] says how it is
    /// going.
    pub fn fetch_model(&self, model: LocalModel) -> bool {
        let mut fetching = self.fetching.lock().unwrap_or_else(|e| e.into_inner());
        let mut state = self.fetch_chosen.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*state, ModelFetch::Fetching(_)) {
            return false;
        }
        (*fetching, *state) = (Some(model), ModelFetch::Fetching(None));
        // Unlocked first: without the local engine, fetching fails at once, on this thread.
        drop((state, fetching));
        live::fetch(model, self.fetch_chosen.clone(), self.waker.clone());
        true
    }

    /// How downloading `model` ahead of time is going: idle if it isn't the one asked for.
    pub fn model_fetch(&self, model: LocalModel) -> ModelFetch {
        if *self.fetching.lock().unwrap_or_else(|e| e.into_inner()) != Some(model) {
            return ModelFetch::Idle;
        }
        self.fetch_chosen.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Deletes the models an earlier Runola downloaded that nothing uses any more, saying how
    /// many bytes that freed.
    pub fn remove_retired_models() -> u64 {
        live::remove_retired()
    }

    /// Stops the rough transcript of the recording in progress, as when it is turned off in
    /// Settings mid-call. What it heard goes with it; the recording goes on.
    pub fn stop_rough(&mut self) {
        self.live = None;
    }

    /// Stops recording, saves what is known about it, and starts writing it up.
    pub fn stop(&mut self, uid: &str, id: &str, notes_empty: bool, notes_saved: bool) -> Result<Stopped> {
        let (_, capture) = self.capture.take().context("nothing is being recorded")?;
        // The rough transcript goes with the call. Nothing it heard is kept: the write-up below
        // transcribes the recording in full, as it would without it.
        self.live = None;
        // Stopped before anything else can fail: a capture that is only dropped keeps recording.
        let recording = capture.stop();
        // Held until what is known about the recording is saved, so nobody else (the command
        // line, an assistant) starts writing it up from a half-saved meeting. Let go however
        // this ends, so the write-up (or a retry) can claim it.
        let _claim = self.claim.take();
        let mut on_disk = self.library.find_by_uid(uid, id)?;
        let recording = recording?;
        let silent = !recording.mic.has_audio() && !recording.system.has_audio();
        if silent && notes_empty && notes_saved {
            // Started and stopped with nothing said or written: keeping it would only be clutter.
            std::fs::remove_dir_all(on_disk.dir()).context("removing the empty meeting")?;
            return Ok(Stopped { problems: recording.problems, silent, discarded: true });
        }
        on_disk.modify(|meta| {
            meta.duration_ms = recording.duration.as_millis() as u64;
            meta.mic = recording.mic;
            meta.system = recording.system;
            meta.problems = recording.problems.clone();
            meta.status = Status::Recorded;
        })?;
        // Saved: the write-up claims it for itself.
        drop(_claim);
        if !silent && notes_saved {
            self.write_up(MeetingJob::new(on_disk.id(), uid, JobOrigin::Person));
        }
        Ok(Stopped { problems: recording.problems, silent, discarded: false })
    }

    /// Makes a meeting from a recording made elsewhere, on another thread. How much has been
    /// read, and then the new meeting (or why there is none), arrive as [`Update`]s; writing
    /// it up is the window's to start. One at a time.
    pub fn import(&self, file: PathBuf) -> Result<()> {
        let cancel = Cancel::default();
        {
            let mut importing = self.importing.lock().unwrap_or_else(|e| e.into_inner());
            if importing.is_some() {
                anyhow::bail!("another recording is being imported");
            }
            *importing = Some(cancel.clone());
        }
        let (library, tx, waker, importing) =
            (self.library.clone(), self.updates_tx.clone(), self.waker.clone(), self.importing.clone());
        std::thread::spawn(move || {
            let mut ended = Ended { importing, tx: tx.clone(), waker: waker.clone(), update: None };
            let mut said = 0.0;
            let outcome = import::import(
                &library,
                &file,
                &import::Options::default(),
                &mut |done| {
                    // A percent at a time is all the window shows.
                    if done - said >= 0.01 || done >= 1.0 {
                        said = done;
                        let _ = tx.send(Update::Importing(done));
                        waker();
                    }
                },
                &cancel,
            );
            ended.update = Some(match outcome {
                Ok(meeting) => Update::Imported(Ok(MeetingJob::new(meeting.id(), meeting.uid(), JobOrigin::Person))),
                Err(e) if e.is::<Cancelled>() => Update::ImportStopped,
                Err(e) => {
                    log::warn!("couldn't import {}: {e:#}", file.display());
                    Update::Imported(Err(match e.downcast_ref::<import::Unreadable>() {
                        Some(said) => said.0.clone(),
                        None => format!("{e:#}"),
                    }))
                }
            });
        });
        Ok(())
    }

    /// Stops the import under way. What it had made goes; [`Update::ImportStopped`] follows.
    pub fn stop_import(&self) {
        if let Some(cancel) = self.importing.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            cancel.cancel();
        }
    }

    /// Writes a meeting up on another thread. Progress and the outcome arrive as [`Update`]s.
    /// Does nothing if this process is already writing it up.
    pub fn write_up(&self, target: MeetingJob) -> bool {
        self.in_background(target, write_up_job)
    }

    /// Asks the write-up to stop. The window waits for the worker to release the files.
    pub fn stop_write_up(&self, id: &str) -> bool {
        let mut working = self.working.lock().unwrap_or_else(|e| e.into_inner());
        let Some(work) = working.get(id) else { return false };
        if work.running {
            let cancel = work.cancel.clone();
            drop(working);
            cancel.cancel();
            return true;
        }
        // The resume worker hasn't started it. Remove its place in line before taking the
        // meeting's claim, and save the stop before the window can quit.
        let target = work.target.clone();
        working.remove(id);
        drop(working);
        let outcome = target.with_claim(self.library.root(), |meeting, _| {
            meeting.modify(|meta| {
                meta.failed = None;
                meta.write_up_stopped = true;
            })
        });
        let _ = self.updates_tx.send(match outcome {
            Ok(()) => Update::WriteUpStopped(id.to_owned()),
            Err(e) if e.is::<store::Busy>() => Update::Elsewhere(id.to_owned()),
            Err(e) => Update::Finished(id.to_owned(), Err(format!("{e:#}"))),
        });
        (self.waker)();
        true
    }

    /// [`Engine::write_up`], transcribing on this computer this once, whatever Settings choose.
    pub fn write_up_here(&self, target: MeetingJob) -> bool {
        self.in_background(target, |meeting, claim, on_step, cancel| {
            let mut config = Config::load()?;
            config.stt.engine = runola_core::config::SttEngine::Local;
            pipeline::write_up_claimed_saving_failure(&config, meeting, claim, on_step, cancel)
        })
    }

    /// Whether Runola notices calls starting here, to offer to record them.
    pub fn detects_calls(&self) -> bool {
        self.watcher.is_some()
    }

    /// Writes a meeting's notes again, with its speakers' names as they are now, on another thread.
    pub fn rewrite_notes(&self, target: MeetingJob) {
        self.in_background(target, |meeting, claim, on_step, cancel| {
            pipeline::write_notes_claimed(&Config::load()?, meeting, claim, on_step, cancel)
        });
    }

    /// Reads the library once for both the sidebar and the write-ups left unfinished last time.
    pub fn initial_meetings(&mut self, waiting: &HashSet<&str>) -> Result<Vec<Meeting>> {
        let meetings = self.library.meetings()?;
        let mut rows = Self::summaries(&meetings);
        // The sidebar is newest first, but write-ups resume in the order they were recorded.
        for (meeting, row) in meetings.iter().zip(&mut rows).rev() {
            if !pipeline::should_resume(meeting) {
                continue;
            }
            if waiting.contains(row.uid.as_str()) {
                self.deferred_write_ups.insert(row.uid.clone());
            } else if let Some(cancel) = self.take_on(MeetingJob::new(&row.id, &row.uid, JobOrigin::Resume)) {
                (row.stage, row.problem) = (Stage::Transcribing, None);
                self.recovery.push((cancel, row.id.clone()));
            }
        }
        Ok(rows)
    }

    pub fn resume(&mut self) {
        self.resume_with(write_up_job);
        std::thread::spawn(|| {
            if runola_core::stt::soniox::cleanup_pending()
                && let Ok(config) = Config::load()
            {
                pipeline::clean_up_remote(&config);
            }
        });
    }

    pub fn resume_after_recovery(&mut self, uid: &str, hint: &str) -> Option<String> {
        self.resume_after_recovery_with(uid, hint, write_up_job)
    }

    fn resume_after_recovery_with(&mut self, uid: &str, hint: &str, job: Job) -> Option<String> {
        if !self.deferred_write_ups.remove(uid) {
            return None;
        }
        let meeting = self.library.find_by_uid(uid, hint).ok()?;
        let id = meeting.id();
        let target = MeetingJob::new(&id, uid, JobOrigin::Resume);
        (pipeline::should_resume(&meeting) && self.in_background(target, job)).then_some(id)
    }

    fn resume_with(&mut self, job: Job) {
        let queued = std::mem::take(&mut self.recovery);
        if queued.is_empty() {
            return;
        }
        let (root, tx, waker, working) =
            (self.library.root().to_path_buf(), self.updates_tx.clone(), self.waker.clone(), self.working.clone());
        // One at a time: on this machine each write-up wants every core and gigabytes of memory.
        std::thread::spawn(move || {
            for (cancel, id) in queued {
                run(&root, &id, job, &tx, &waker, &working, &cancel);
            }
        });
    }

    /// Marks a meeting as this process's to write up, unless it already is.
    fn take_on(&self, target: MeetingJob) -> Option<Arc<Cancel>> {
        let mut working = self.working.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Entry::Vacant(slot) = working.entry(target.folder.clone()) else { return None };
        Some(slot.insert(WriteUp { target, cancel: Arc::default(), running: false }).cancel.clone())
    }

    fn in_background(&self, target: MeetingJob, job: Job) -> bool {
        let id = target.folder.clone();
        let Some(cancel) = self.take_on(target) else { return false };
        let (root, tx, waker, working) =
            (self.library.root().to_path_buf(), self.updates_tx.clone(), self.waker.clone(), self.working.clone());
        std::thread::spawn(move || run(&root, &id, job, &tx, &waker, &working, &cancel));
        true
    }

    /// Deletes, on another thread, the recordings older than Settings keeps them, or only those
    /// of `only` (the meetings Settings showed when you confirmed), leaving the meetings this
    /// process is working on and the one in the player. Also takes back the note on a meeting
    /// whose removal was cut off before it deleted anything. What changed arrives as an
    /// [`Update::Audio`].
    pub fn sweep_audio(&self, only: Option<Vec<String>>) {
        let keep = Config::peek().map_or_else(|_| KeepAudio::Forever, |config| config.capture.keep_audio);
        let (library, tx, waker, working, playing) = (
            self.library.clone(),
            self.updates_tx.clone(),
            self.waker.clone(),
            self.working.clone(),
            self.playing.clone(),
        );
        let recording = self.capture.as_ref().map(|(id, _)| id.clone());
        std::thread::spawn(move || {
            match sweep_in(&library, keep, only.as_deref(), &playing, recording.as_deref(), &working) {
                Ok(swept) if !swept.removed.is_empty() || !swept.restored.is_empty() => {
                    let days = keep.days().unwrap_or_default();
                    let _ = tx.send(Update::Audio { removed: swept.removed, days, restored: swept.restored });
                    waker();
                }
                Ok(_) => {}
                Err(e) => log::warn!("couldn't look for recordings to remove: {e:#}"),
            }
        });
    }

    /// Whether the settings say to transcribe on this machine.
    pub fn transcribes_here() -> bool {
        Config::load().is_ok_and(|config| config.stt_engine() == runola_core::config::SttEngine::Local)
    }

    /// Plays a meeting's recording from `at` seconds.
    pub fn play(&mut self, id: &str, at: f64) -> Result<()> {
        let player = self.player_for(id)?;
        player.seek(at);
        player.play();
        Ok(())
    }

    /// Wakes the window from another thread.
    pub fn waker(&self) -> Waker {
        self.waker.clone()
    }

    /// Moves to `at` seconds into a meeting's recording, playing on if it was.
    pub fn seek(&mut self, id: &str, at: f64) -> Result<()> {
        self.player_for(id)?.seek(at);
        Ok(())
    }

    fn player_for(&mut self, id: &str) -> Result<&Player> {
        if self.player.as_ref().is_none_or(|(playing, _)| playing != id) {
            // Named as playing before its files are opened, under the lock a sweep holds while it
            // deletes: either the sweep leaves this meeting, or its files are gone before this
            // opens them and playing fails plainly.
            let shared = self.playing.clone();
            let mut playing = shared.lock().unwrap_or_else(|e| e.into_inner());
            *playing = Some(id.to_string());
            let opened = self.find(id).and_then(|m| Player::open(&m.mic_track(), &m.system_track()));
            match opened {
                Ok(player) => {
                    player.set_speed(self.speed);
                    self.player = Some((id.to_string(), player));
                }
                Err(e) => {
                    *playing = self.player.as_ref().map(|(id, _)| id.clone());
                    return Err(e);
                }
            }
        }
        Ok(&self.player.as_ref().expect("a player was just ensured").1)
    }

    /// The speed recordings play at.
    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// Plays at `speed` from now on, this recording and the next, and remembers it.
    pub fn set_speed(&mut self, speed: f64) {
        self.speed = speed;
        if let Some((_, player)) = &self.player {
            player.set_speed(speed);
        }
        let saver = self.speed_saver.get_or_insert_with(|| {
            let (tx, rx) = channel::<f64>();
            std::thread::spawn(move || {
                while let Ok(speed) = rx.recv() {
                    // Of several quick presses, only the last is written.
                    let speed = rx.try_iter().last().unwrap_or(speed);
                    let saved = Config::update(|config| {
                        config.playback.speed = speed as f32;
                        Ok(())
                    });
                    if let Err(e) = saved {
                        log::warn!("Couldn't remember the playback speed: {e:#}");
                    }
                }
            });
            tx
        });
        let _ = saver.send(speed);
    }

    pub fn pause(&self) {
        if let Some((_, player)) = &self.player {
            player.pause();
        }
    }

    pub fn close_player(&mut self) {
        self.player = None;
        *self.playing.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Where playback is, in seconds, and whether it is still going.
    pub fn playback(&self) -> Option<(f64, bool)> {
        self.player.as_ref().map(|(_, player)| (player.position(), player.is_playing()))
    }

    pub fn updates(&self) -> Vec<Update> {
        self.updates_rx.try_iter().collect()
    }

    /// What call detection has to say since it was last asked.
    pub fn detect(&mut self) -> Detected {
        let now = Instant::now();
        let mut settling = false;
        for event in self.mic_events.try_iter() {
            settling |= matches!(&event, MicEvent::Opened(user) if user.is_meeting_app());
            self.detector.handle(event, now);
        }
        Detected {
            started: self.detector.poll(now).map(|user| app_name(&user.app)),
            settling,
            on_call: self.detector.in_meeting(),
        }
    }

    /// Makes a meeting of notes whose own meeting is gone: the title it had, starting now, with
    /// the text as its notes. Returns its folder name.
    pub fn save_as_new_meeting(&self, title: &str, text: &str, hidden: bool) -> Result<String> {
        let title = Some(title.trim()).filter(|t| !t.is_empty()).unwrap_or(DEFAULT_TITLE);
        Ok(self.library.create_notes_only(title, text, hidden)?.id())
    }

    pub fn can_save_notes_as_new(&self, uid: &str, hint: &str) -> bool {
        self.library.find_by_uid(uid, hint).is_err_and(|error| error.is::<store::NotesMeetingGone>())
    }

    pub fn write_notes<'a>(
        &self,
        uid: &str,
        hint: &str,
        file: store::NotesFile,
        draft: impl Fn() -> Option<store::NotesChange<'a>>,
    ) -> Result<store::NotesWritten> {
        self.library.find_by_uid(uid, hint)?.write_notes(uid, file, draft)
    }

    /// Saves the finished notes as edited by hand, or puts back the ones written.
    #[cfg(test)]
    pub fn save_enhanced(&self, id: &str, markdown: &str, edited: bool) -> Result<()> {
        let meeting = self.library.load_exact(id)?.context("meeting is gone")?;
        self.write_notes(&meeting.uid(), id, store::NotesFile::Finished { edited }, || {
            Some(store::NotesChange::Replace(markdown))
        })?;
        Ok(())
    }

    /// Renames a meeting, which moves its folder. Returns its new id and cleaned-up title.
    pub fn rename(&mut self, id: &str, title: &str) -> Result<(String, String)> {
        let mut on_disk = self.find(id)?;
        // The meeting being recorded is already claimed, by this engine.
        let recording = self.capture.as_ref().is_some_and(|(recording, _)| recording == id);
        match (&self.claim, recording) {
            (Some(claim), true) => on_disk.retitle_claimed(title, claim)?,
            _ => on_disk.set_title(title)?,
        }
        let renamed = (on_disk.id(), on_disk.meta.title.clone());
        if let Some((recording, _)) = self.capture.as_mut().filter(|(recording, _)| recording == id) {
            *recording = renamed.0.clone();
        }
        Ok(renamed)
    }

    /// Names a voice. Returns whether the finished notes now predate the names.
    pub fn rename_speaker(&self, id: &str, index: usize, name: &str) -> Result<bool> {
        let mut on_disk = self.find(id)?;
        on_disk.rename_speaker(&Voice::Other(index).id(), name)?;
        Ok(on_disk.notes_predate_names())
    }

    /// Ticks an action item off, or back on, beside the meeting's notes.
    pub fn mark_action_item(&self, id: &str, index: usize, owner: Option<&str>, text: &str, done: bool) -> Result<()> {
        self.find(id)?.mark_action_item(index, owner, text, done)
    }

    /// Records on disk that the window opened this meeting, so its notes stay read across
    /// launches. A failure is the caller's to ignore: the worst case is a mark that comes back.
    pub fn mark_notes_read(&self, id: &str) -> Result<()> {
        self.find(id)?.mark_notes_read()
    }

    pub fn keep_from_assistants(&self, id: &str, keep: bool) -> Result<()> {
        self.find(id)?.set_keep_from_assistants(keep)
    }

    /// Keeps a meeting's recording whatever Settings says about how long recordings stay, or lets
    /// it follow the setting again. Holds the meeting's claim while it changes, so a sweep can't
    /// be part-way through deleting the audio; a meeting being recorded or written up can't.
    pub fn keep_recording(&self, id: &str, keep: bool) -> Result<()> {
        let mut meeting = self.find(id)?;
        let claim = meeting.claim().context("it is being recorded or written up, so wait until that is done")?;
        meeting.reload()?;
        if keep && meeting.meta.audio_removed.is_some() {
            anyhow::bail!("its recording is already gone, so it can't be kept");
        }
        meeting.set_keep_audio(keep, &claim)
    }

    /// The kind of meeting its notes are written for; `None` follows Settings.
    pub fn set_template(&self, id: &str, template: Option<&str>) -> Result<()> {
        self.find(id)?.set_template(template)
    }

    /// Writes a replacement, keeping the current write-up until the new one is ready.
    pub fn write_up_again(&self, target: MeetingJob) -> bool {
        self.in_background(target, |meeting, claim, on_step, cancel| {
            pipeline::write_up_again_claimed(&Config::load()?, meeting, claim, on_step, cancel)
        })
    }

    /// Whether another Runola (the command line, an assistant) is recording or writing this
    /// meeting up.
    pub fn busy_elsewhere(&self, id: &str) -> bool {
        self.find(id).is_ok_and(|m| m.claimed_elsewhere())
    }

    /// Moves a meeting's folder to the trash, where it can still be recovered, and says where
    /// it went for [`Engine::restore`].
    pub fn trash(&mut self, id: &str) -> Result<Trashed> {
        if self.busy_elsewhere(id) {
            anyhow::bail!("it is being recorded or written up elsewhere");
        }
        // Held while it moves, so nothing here or elsewhere starts writing to the folder as it
        // goes; refused if this Runola is recording it or writing it up.
        let claim = self.find(id)?.claim().context("it is being recorded or written up")?;
        if !claim.is_cross_process() {
            anyhow::bail!("it can't be locked against other Runolas: the runtime lock folder isn't usable");
        }
        if self.player.as_ref().is_some_and(|(playing, _)| playing == id) {
            self.player = None;
        }
        // As the trash will record it, so it can be found there again.
        let dir = std::fs::canonicalize(self.library.root().join(id)).context("finding the meeting's folder")?;
        let moved = to_trash(&dir).context("moving the meeting to the trash");
        drop(claim);
        Ok(Trashed { dir, in_trash: moved? })
    }

    /// Puts a meeting moved to the trash back where it was, on another thread: finding it can
    /// mean reading everything in the trash. How it went arrives as [`Update::Restored`].
    pub fn restore(&self, id: &str, trashed: Trashed) {
        let (id, tx, waker) = (id.to_string(), self.updates_tx.clone(), self.waker.clone());
        std::thread::spawn(move || {
            let outcome = restore_now(&trashed).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Update::Restored(id, outcome));
            waker();
        });
    }

    /// Whether the local engine's models for the chosen model are on disk already. Never,
    /// built without the local engine.
    pub fn local_models_present() -> bool {
        #[cfg(feature = "local")]
        {
            use runola_core::stt::local::models;
            let Ok(config) = Config::peek() else { return false };
            models::dir().is_ok_and(|dir| models::present(&dir, models::recogniser(config.stt.local.model)))
        }
        #[cfg(not(feature = "local"))]
        false
    }

    /// [`Engine::write_up`] with a job of the test's choosing, such as one with its own settings.
    #[cfg(test)]
    pub fn write_up_with(&self, id: &str, job: Job) -> bool {
        self.in_background(MeetingJob::new(id, self.find(id).unwrap().uid(), JobOrigin::Person), job)
    }
}

/// Puts a meeting's folder back from the trash, unless something else has taken its place.
fn restore_now(trashed: &Trashed) -> Result<()> {
    if trashed.dir.exists() {
        anyhow::bail!("another meeting has its folder now");
    }
    from_trash(trashed)
}

/// A meeting's folder in the trash.
pub struct Trashed {
    /// Where it was, and goes back to.
    dir: std::path::PathBuf,
    /// Where it is now, where the trash says.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    in_trash: Option<std::path::PathBuf>,
}

/// The folder moved back from where the Trash put it. macOS guards the Trash: without Full
/// Disk Access the move may be refused, and then the Finder's Put Back still works.
#[cfg(target_os = "macos")]
fn from_trash(trashed: &Trashed) -> Result<()> {
    let from = trashed.in_trash.as_deref().context("the Trash didn’t say where it put it")?;
    // Asking whether it is there can be refused as well, so only the move itself says.
    std::fs::rename(from, &trashed.dir).map_err(|e| {
        log::warn!("couldn't move {} back out of the Trash: {e}", from.display());
        match e.kind() {
            std::io::ErrorKind::NotFound => anyhow::anyhow!("it isn’t in the Trash any more"),
            _ => anyhow::anyhow!(
                "macOS didn’t let Runola into the Trash. It’s still there: choose Put Back on it in the Finder"
            ),
        }
    })
}

/// The newest item in the trash that came from the folder, put back.
#[cfg(not(target_os = "macos"))]
fn from_trash(trashed: &Trashed) -> Result<()> {
    let item = trash::os_limited::list()?
        .into_iter()
        .filter(|item| item.original_path() == trashed.dir)
        .max_by_key(|item| item.time_deleted)
        .context("it isn’t in the trash any more")?;
    Ok(trash::os_limited::restore_all([item])?)
}

/// Says an import ended, however it did, as it goes: one that died some way nobody planned
/// for would otherwise leave its card waiting, and every import after it refused.
struct Ended {
    importing: Arc<Mutex<Option<Cancel>>>,
    tx: Sender<Update>,
    waker: Waker,
    /// How it went, once it is known.
    update: Option<Update>,
}

impl Drop for Ended {
    fn drop(&mut self) {
        *self.importing.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let update = self.update.take().unwrap_or_else(|| {
            Update::Imported(Err("The import stopped unexpectedly. The file may be damaged.".into()))
        });
        let _ = self.tx.send(update);
        (self.waker)();
    }
}

/// Reads page details for the one result the sidebar may open by itself.
pub fn search_details(dir: &Path) -> Option<Meeting> {
    let on_disk = store::Meeting::load(dir.to_path_buf()).ok()?;
    let mut meeting = summary(&on_disk, &ZonedDateTime::now());
    let texts = runola_core::search::read_for_search(dir, None)?;
    if let Some(transcript) = &texts.transcript {
        place_voices(&mut meeting, &on_disk, transcript);
    }
    (meeting.notes, meeting.markdown, meeting.loaded) = (texts.notes, texts.enhanced, true);
    if let Some(problem) = texts.problem {
        meeting.problem = Some(format!("This meeting couldn’t be read: {problem}"));
    }
    meeting.read_doc();
    meeting.guess_names();
    Some(meeting)
}

/// Reads a meeting's notes and transcript from the library at `root`.
fn load_from(root: &std::path::Path, m: &mut Meeting) {
    m.loaded = true;
    let mut read = || -> Result<()> {
        let on_disk = store::Meeting::load(root.join(&m.id))?;
        m.notes = on_disk.notes()?;
        m.markdown = on_disk.enhanced()?.unwrap_or_default();
        let transcript = on_disk.transcript();
        match &transcript {
            Ok(Some(transcript)) => place_voices(m, &on_disk, transcript),
            Ok(None) => m.transcript.clear(),
            Err(_) => {}
        }
        // The notes show though the transcript can't be read; their times are then checked
        // against the recording's length alone.
        m.read_doc();
        transcript.map(|_| ())
    };
    if let Err(e) = read() {
        m.problem = Some(format!("This meeting couldn’t be read: {e:#}"));
    }
}

/// Something done to a meeting on disk, reporting its steps as it goes. It reads the settings
/// itself, afresh each time, so a key just added in Settings is used.
pub type Job = fn(&mut store::Meeting, &store::Claim, &mut dyn FnMut(Step), &Cancel) -> Result<()>;

fn write_up_job(
    meeting: &mut store::Meeting,
    claim: &store::Claim,
    on_step: &mut dyn FnMut(Step),
    cancel: &Cancel,
) -> Result<()> {
    pipeline::write_up_claimed_saving_failure(&Config::load()?, meeting, claim, on_step, cancel)
}

/// Does `job` to a meeting the caller has taken on, here and now, and says how it went.
fn run(
    root: &std::path::Path,
    id: &str,
    job: Job,
    tx: &Sender<Update>,
    waker: &Waker,
    working: &Mutex<HashMap<String, WriteUp>>,
    cancel: &Arc<Cancel>,
) {
    let target = {
        let mut working = working.lock().unwrap_or_else(|e| e.into_inner());
        let Some(work) = working.get_mut(id).filter(|work| Arc::ptr_eq(&work.cancel, cancel)) else { return };
        work.running = true;
        work.target.clone()
    };
    let mut now = id.to_string();
    let outcome = target.with_claim(root, |meeting, claim| {
        let done = job(
            meeting,
            claim,
            &mut |step| {
                let _ = tx.send(Update::Step(id.to_string(), step));
                waker();
            },
            cancel,
        );
        if meeting.id() != id {
            now = meeting.id();
            let _ = tx.send(Update::Renamed(id.to_string(), now.clone(), meeting.meta.title.clone()));
        }
        done
    });
    working.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(id);
    let update = match outcome {
        Err(e) if e.is::<Cancelled>() => Update::WriteUpStopped(now),
        Err(e) if e.is::<store::Busy>() => Update::Elsewhere(now),
        outcome => Update::Finished(now, outcome.map_err(|e| format!("{e:#}"))),
    };
    let _ = tx.send(update);
    waker();
}

/// A linear level as a meter position: -48 dB to 0 dB across the bar.
fn meter(level: f32) -> f32 {
    ((20.0 * level.max(1e-6).log10() + 48.0) / 48.0).clamp(0.0, 1.0)
}

/// "Google Chrome input" and "ZOOM VoiceEngine" as people would say them.
fn app_name(reported: &str) -> String {
    let name = reported.trim_end_matches(" input").trim_end_matches(" VoiceEngine").trim();
    if name.chars().all(|c| !c.is_lowercase()) && name.len() > 1 {
        // An all-caps name such as ZOOM reads as shouting.
        let mut chars = name.chars();
        return chars.next().into_iter().chain(chars.flat_map(char::to_lowercase)).collect();
    }
    name.to_string()
}

fn summary(m: &store::Meeting, now: &ZonedDateTime) -> Meeting {
    let started = &m.meta.started_at;
    let days_ago = (now.date() - started.date()).get_days();
    let (day, when) = match days_ago {
        i32::MIN..=0 => ("Today", started.strftime("%H:%M").to_string()),
        1 => ("Yesterday", started.strftime("%H:%M").to_string()),
        2..=6 => ("This week", started.strftime("%a").to_string()),
        7..=30 => ("This month", started.strftime("%-d %b").to_string()),
        _ => ("Older", started.strftime("%-d %b").to_string()),
    };
    let (stage, interrupted) = match m.meta.status {
        // Marked recording but found on disk: it was cut short.
        Status::Recording => (Stage::Unfinished, true),
        Status::Recorded | Status::Transcribed => (Stage::Unfinished, false),
        Status::Enhanced => (Stage::Done, false),
    };
    let silent = m.meta.status == Status::Recorded && !m.meta.mic.has_audio() && !m.meta.system.has_audio();
    let problem = match &m.meta.failed {
        Some(failed) if stage == Stage::Unfinished => Some(failed.reason.clone()),
        // Kept for its notes, but there is nothing to write up.
        _ if silent => Some(crate::app::SILENT.to_string()),
        _ => None,
    };
    Meeting {
        id: m.id(),
        uid: m.uid(),
        title: m.meta.title.clone(),
        day,
        when,
        date: started.strftime(crate::app::DATE_FORMAT).to_string(),
        minutes: m.meta.duration_ms.div_ceil(60_000) as u32,
        seconds: (m.meta.duration_ms / 1000) as u32,
        stage,
        interrupted,
        others: Vec::new(),
        has_you: false,
        said: Vec::new(),
        guesses: Vec::new(),
        names_changed: m.notes_predate_names(),
        rewriting: false,
        notes: String::new(),
        doc: doc::Doc::default(),
        markdown: String::new(),
        transcript: Vec::new(),
        heard_by: m.meta.transcribed_with.as_deref().map(engine_name),
        written_by: m.meta.enhanced_with.clone(),
        unread: m.meta.notes_unread,
        problem,
        write_up_stopped: m.meta.write_up_stopped,
        replacing_write_up: false,
        stopping_write_up: false,
        transcribed: matches!(m.meta.status, Status::Transcribed | Status::Enhanced),
        here_once: false,
        recording_problems: m.meta.problems.clone(),
        downloading: None,
        step: None,
        time_left: Default::default(),
        dir: Some(m.dir().to_path_buf()),
        loaded: false,
        kept: m.meta.keep_from_assistants,
        keep_audio: m.meta.keep_audio,
        template: m.meta.template.clone(),
        edited: m.meta.notes_edited,
        imported: m.meta.imported.as_ref().map(|from| from.file.clone()),
        audio_removed: m.meta.audio_removed.map(|r| r.after_days),
        speakers: m.meta.speakers.clone(),
    }
}

/// What the chips call transcription done on this machine.
pub const HERE: &str = "this machine";

/// "soniox:stt-async-v6" names the service and its model; the chip shows the service.
fn engine_name(recorded: &str) -> String {
    let service = recorded.split(':').next().unwrap_or(recorded);
    if service == "local" {
        return HERE.to_string();
    }
    let mut chars = service.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// Turns the transcript's speaker ids into the window's voices, with the names people gave them.
fn place_voices(m: &mut Meeting, on_disk: &store::Meeting, transcript: &Transcript) {
    let others = |s: &&runola_core::stt::Segment| match Voice::of(&s.speaker) {
        Voice::Other(i) => Some(i),
        Voice::You => None,
    };
    let count = transcript.segments.iter().filter_map(|s| others(&s)).max().map_or(0, |max| max + 1);
    m.others =
        (0..count).map(|i| on_disk.meta.speakers.get(&Voice::Other(i).id()).cloned().unwrap_or_default()).collect();
    m.has_you = transcript.segments.iter().any(|s| s.speaker == YOU);
    m.transcript = transcript
        .segments
        .iter()
        .map(|s| Turn { at: (s.start_ms / 1000) as u32, voice: Voice::of(&s.speaker), text: s.text.clone() })
        .collect();
    m.said = transcript.segments.clone();
    // Name guesses are only worked out for a meeting being opened.
}

/// A sweep of `library` (see [`retention::sweep`]) that leaves the meeting `playing`, the one
/// `recording`, and those being written up in `working`. Whether one is playing is asked just
/// before its files go, and held until they have.
fn sweep_in(
    library: &Library,
    keep: KeepAudio,
    only: Option<&[String]>,
    playing: &Mutex<Option<String>>,
    recording: Option<&str>,
    working: &Mutex<HashMap<String, WriteUp>>,
) -> Result<retention::Swept> {
    let hold = |id: &str| {
        let held = playing.lock().unwrap_or_else(|e| e.into_inner());
        let busy = held.as_deref() == Some(id)
            || recording == Some(id)
            || working.lock().unwrap_or_else(|e| e.into_inner()).contains_key(id);
        (!busy).then_some(held)
    };
    retention::sweep(library, keep, &ZonedDateTime::now(), only, hold)
}

/// Whether a file can be made in `dir`, checked with one that is new and gone again at once.
fn writable(dir: &Path) -> Result<()> {
    let probe =
        dir.join(format!(".runola-{}-{}", std::process::id(), ZonedDateTime::now().timestamp().as_nanosecond()));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .with_context(|| format!("{} can't be written to", dir.display()))?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use runola_core::stt::Segment;

    fn at(text: &str) -> ZonedDateTime {
        text.parse().unwrap()
    }

    fn library() -> (tempfile::TempDir, Library) {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        (tmp, library)
    }

    #[test]
    fn meetings_are_grouped_by_how_long_ago_they_were() {
        let (_tmp, library) = library();
        let now = at("2026-11-10T15:00:00[UTC]");
        let group = |started: &str| {
            let m = summary(&library.create("M", at(started)).unwrap(), &now);
            (m.day, m.when)
        };
        assert_eq!(group("2026-11-10T14:05:00[UTC]"), ("Today", "14:05".into()));
        assert_eq!(group("2026-11-09T23:59:00[UTC]"), ("Yesterday", "23:59".into()));
        assert_eq!(group("2026-11-05T09:00:00[UTC]"), ("This week", "Thu".into()));
        assert_eq!(group("2026-10-20T09:00:00[UTC]"), ("This month", "20 Oct".into()));
        assert_eq!(group("2026-03-02T09:00:00[UTC]"), ("Older", "2 Mar".into()));
    }

    #[test]
    fn notes_show_though_the_transcript_cannot_be_read() {
        let (tmp, library) = library();
        let mut on_disk = library.create("Pricing call", at("2026-11-10T14:00:00[UTC]")).unwrap();
        on_disk.set_enhanced("## Pricing\n- **$12** agreed [00:42, 5:00]\n", "glm-5.3").unwrap();
        on_disk.meta.duration_ms = 61_000;
        on_disk.save().unwrap();
        std::fs::write(on_disk.dir().join("transcript.json"), "{ not json").unwrap();

        let mut m = summary(&store::Meeting::load(on_disk.dir()).unwrap(), &at("2026-11-10T15:00:00[UTC]"));
        load_from(tmp.path(), &mut m);
        assert!(m.problem.as_deref().is_some_and(|p| p.contains("couldn’t be read")), "{:?}", m.problem);
        assert!(!m.doc.is_empty(), "the notes are still there");
        assert_eq!(m.doc.blocks().next().unwrap().at, [42_000], "checked against the recording's length");
    }

    #[test]
    fn a_meeting_on_disk_becomes_what_the_window_shows() {
        let (_tmp, library) = library();
        let mut on_disk = library.create("Pricing call", at("2026-11-10T14:00:00[UTC]")).unwrap();
        on_disk.set_notes("- $12?").unwrap();
        let said = |speaker: &str, start_ms, text: &str| Segment {
            speaker: speaker.into(),
            start_ms,
            end_ms: start_ms + 900,
            text: text.into(),
        };
        let transcript = Transcript {
            engine: "soniox:stt-async-v6".into(),
            segments: vec![said("s2", 1_000, "Twelve."), said(YOU, 62_000, "Agreed.")],
        };
        on_disk.set_transcript(&transcript).unwrap();
        on_disk.rename_speaker("s2", "Priya").unwrap();
        on_disk.set_enhanced("## Pricing\n- **$12** agreed\n", "glm-5.3").unwrap();
        on_disk.meta.duration_ms = 61_000;
        on_disk.save().unwrap();

        let mut m = summary(&store::Meeting::load(on_disk.dir()).unwrap(), &at("2026-11-10T15:00:00[UTC]"));
        assert_eq!((m.stage, m.minutes, m.date.as_str()), (Stage::Done, 2, "Tue 10 Nov · 14:00"));
        assert_eq!((m.heard_by.as_deref(), m.written_by.as_deref()), (Some("Soniox"), Some("glm-5.3")));

        place_voices(&mut m, &on_disk, &transcript);
        // s1 never spoke but keeps its slot, so s2 stays the second voice.
        assert_eq!(m.others, ["", "Priya"]);
        assert!(m.has_you);
        assert_eq!(m.voice_name(m.transcript[0].voice), "Priya");
        assert_eq!((m.transcript[1].voice, m.transcript[1].at), (Voice::You, 62));
    }

    #[test]
    fn an_abandoned_recording_reads_as_interrupted() {
        let (_tmp, library) = library();
        let on_disk = library.create("Standup", at("2026-11-10T09:00:00[UTC]")).unwrap();
        let m = summary(&on_disk, &at("2026-11-10T15:00:00[UTC]"));
        assert_eq!((m.stage, m.interrupted), (Stage::Unfinished, true));
    }

    #[test]
    fn a_silent_recording_still_reads_as_silent_after_a_restart() {
        let (_tmp, library) = library();
        let mut on_disk = library.create("Nobody spoke", at("2026-11-10T09:00:00[UTC]")).unwrap();
        on_disk.modify(|meta| meta.status = Status::Recorded).unwrap();
        let m = summary(&on_disk, &at("2026-11-10T15:00:00[UTC]"));
        assert_eq!((m.stage, m.problem.as_deref()), (Stage::Unfinished, Some(crate::app::SILENT)));
    }

    /// Write-ups done by the tests below, in order, and a gate that holds them until opened.
    static DONE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    static GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn note_it(meeting: &mut store::Meeting, _: &store::Claim, _: &mut dyn FnMut(Step), _: &Cancel) -> Result<()> {
        let _wait = GATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        DONE.lock().unwrap().push(meeting.meta.title.clone());
        Ok(())
    }

    fn resuming(rows: &[Meeting]) -> Vec<String> {
        rows.iter().rev().filter(|m| m.stage == Stage::Transcribing).map(|m| m.id.clone()).collect()
    }

    fn finished(engine: &Engine, how_many: usize) -> Vec<String> {
        let started = Instant::now();
        let mut ids = Vec::new();
        while ids.len() < how_many && started.elapsed() < std::time::Duration::from_secs(5) {
            ids.extend(engine.updates().into_iter().filter_map(|u| match u {
                Update::Finished(id, _) => Some(id),
                _ => None,
            }));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        ids
    }

    #[test]
    fn on_launch_unfinished_meetings_are_written_up_oldest_first_and_only_once() {
        let (_tmp, library) = library();
        let make = |title: &str, minute: u32, status: Status| {
            let mut m = library.create(title, at(&format!("2026-11-10T09:{minute:02}:00.77[UTC]"))).unwrap();
            m.meta.status = status;
            m.meta.mic = store::TrackStats { peak: 0.5 };
            m.save().unwrap();
            m
        };
        make("Cut short", 3, Status::Recording);
        let first = make("Recorded", 1, Status::Recorded);
        make("Half done", 2, Status::Transcribed);
        make("Done", 4, Status::Enhanced);
        let mut keyless = make("No key", 5, Status::Recorded);
        keyless.meta.failed = Some(store::Failure { reason: "needs an API key".into(), lasting: true });
        keyless.save().unwrap();

        let mut engine = Engine::on(library, Arc::new(|| {}));
        let rows = engine.initial_meetings(&HashSet::new()).unwrap();
        assert_eq!(
            rows.iter().map(|m| m.title.as_str()).collect::<Vec<_>>(),
            ["No key", "Done", "Cut short", "Half done", "Recorded"]
        );
        assert_eq!(rows[0].problem.as_deref(), Some("needs an API key"));
        assert_eq!(rows[1].stage, Stage::Done);
        let queued = resuming(&rows);
        assert_eq!(queued.len(), 3, "{queued:?}");
        assert!(!engine.write_up_with(&first.id(), note_it), "a meeting waiting its turn isn't started twice");
        assert!(engine.working.lock().unwrap().values().all(|work| !work.running));
        engine.resume_with(note_it);
        assert_eq!(finished(&engine, 3), queued);
        let done = DONE.lock().unwrap().clone();
        let ours: Vec<&String> =
            done.iter().filter(|t| ["Recorded", "Half done", "Cut short"].contains(&t.as_str())).collect();
        assert_eq!(ours, ["Recorded", "Half done", "Cut short"], "one after another, oldest first");
    }

    #[test]
    fn stopping_a_background_write_up_leaves_it_free_to_run_again() {
        let (_tmp, library) = library();
        let meeting = library.create("Planning", at("2026-11-10T09:01:00[UTC]")).unwrap();
        let id = meeting.id();
        let engine = Engine::on(library, Arc::new(|| {}));
        assert!(engine.write_up_with(&id, |_, _, _, cancel| cancel.sleep(std::time::Duration::from_secs(5))));
        assert!(engine.stop_write_up(&id));
        let until = Instant::now() + std::time::Duration::from_secs(2);
        loop {
            if engine
                .updates()
                .into_iter()
                .any(|update| matches!(update, Update::WriteUpStopped(stopped) if stopped == id))
            {
                break;
            }
            assert!(Instant::now() < until, "the stopped job never reported back");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(engine.write_up_with(&id, |_, _, _, cancel| cancel.check()));
        assert_eq!(finished(&engine, 1), [id]);
    }

    #[test]
    fn stopping_a_queued_write_up_persists_it_before_the_job_ahead_finishes() {
        let (_tmp, library) = library();
        let make = |name, date| {
            let mut m = library.create(name, at(date)).unwrap();
            m.modify(|meta| {
                meta.status = Status::Recorded;
                meta.mic.peak = 0.5;
            })
            .unwrap();
            m.id()
        };
        let first = make("First", "2026-11-10T09:01:00[UTC]");
        let queued = make("Queued", "2026-11-10T09:02:00[UTC]");
        let mut engine = Engine::on(library.clone(), Arc::new(|| {}));
        let gate = GATE.lock().unwrap();
        let rows = engine.initial_meetings(&HashSet::new()).unwrap();
        engine.resume_with(|_, _, _, _| {
            let _gate = GATE.lock().unwrap();
            Ok(())
        });
        assert_eq!(resuming(&rows), [first.clone(), queued.clone()]);
        assert!(engine.stop_write_up(&queued));
        assert!(
            engine.updates().into_iter().any(|update| matches!(update, Update::WriteUpStopped(id) if id == queued))
        );
        let stopped = library.find(&queued).unwrap();
        assert!(stopped.meta.write_up_stopped && !pipeline::should_resume(&stopped));
        drop(gate);
        assert_eq!(finished(&engine, 1), [first]);
        assert!(engine.write_up_with(&queued, |_, _, _, _| Ok(())));
        assert_eq!(finished(&engine, 1), [queued]);
    }

    #[test]
    fn a_queued_write_up_refuses_a_replacement_in_the_same_folder() {
        let (_tmp, library) = library();
        let mut original = library.create("Original", at("2026-11-10T09:10:00[UTC]")).unwrap();
        original.modify(|meta| meta.status = Status::Transcribed).unwrap();
        let mut engine = Engine::on(library.clone(), Arc::new(|| {}));
        engine.initial_meetings(&HashSet::new()).unwrap();
        let other = library.create("Replacement", at("2026-11-10T09:11:00[UTC]")).unwrap();
        std::fs::rename(original.dir(), library.root().join(".original")).unwrap();
        std::fs::rename(other.dir(), original.dir()).unwrap();
        engine.resume_with(|_, _, _, _| Ok(()));
        let outcome = engine.updates_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert!(
            matches!(&outcome, Update::Finished(id, Err(why)) if *id == original.id()
                && why.contains("the meeting changed; nothing was written up")),
            "the worker did not report that the meeting changed"
        );
    }

    #[test]
    fn a_busy_retry_cannot_change_whose_write_up_resumes() {
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
        let mut config = Config::default();
        config.notes.provider = Some(runola_core::config::NotesProvider::Endpoint);
        config.notes.base_url = format!("http://{}/v1", server.server_addr());
        config.notes.api_key = "test".into();
        let responder = {
            let server = server.clone();
            std::thread::spawn(move || {
                for mut request in server.incoming_requests() {
                    std::io::copy(&mut request.as_reader(), &mut std::io::sink()).unwrap();
                    let response = tiny_http::Response::from_string("busy")
                        .with_status_code(503)
                        .with_header(tiny_http::Header::from_bytes("Retry-After", "0").unwrap());
                    request.respond(response).unwrap();
                }
            })
        };
        for assistant in [true, false] {
            let (tmp, library) = library();
            let mut meeting = library.create("Claimed", at("2026-11-10T09:12:00[UTC]")).unwrap();
            meeting
                .set_transcript(&Transcript {
                    engine: "test".into(),
                    segments: vec![Segment { speaker: "s1".into(), start_ms: 0, end_ms: 900, text: "Hi.".into() }],
                })
                .unwrap();
            let outside = tmp.path().join("outside.md");
            std::fs::write(&outside, "linked notes").unwrap();
            std::os::unix::fs::symlink(&outside, meeting.dir().join("notes.md")).unwrap();
            let (first, second) = if assistant {
                (JobOrigin::Assistant, JobOrigin::Person)
            } else {
                (JobOrigin::Person, JobOrigin::Assistant)
            };
            let (entered, claimed) = std::sync::mpsc::sync_channel(0);
            let (release, proceed) = std::sync::mpsc::channel();
            let running = {
                let target = MeetingJob::new(meeting.id(), meeting.uid(), first);
                let root = library.root().to_owned();
                let config = config.clone();
                std::thread::spawn(move || {
                    target.with_claim(&root, |meeting, claim| {
                        let mut first = true;
                        pipeline::write_up_claimed_saving_failure(
                            &config,
                            meeting,
                            claim,
                            &mut |_| {
                                if std::mem::take(&mut first) {
                                    entered.send(()).unwrap();
                                    proceed.recv().unwrap();
                                }
                            },
                            &Cancel::never(),
                        )
                    })
                })
            };
            claimed.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
            let engine = Engine::on(library.clone(), Arc::new(|| {}));
            assert!(engine.in_background(
                MeetingJob::new(meeting.id(), meeting.uid(), second),
                |meeting, claim, step, cancel| {
                    pipeline::write_up_claimed_saving_failure(&Config::default(), meeting, claim, step, cancel)
                },
            ));
            let outcome = engine.updates_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
            assert!(matches!(outcome, Update::Elsewhere(_)));
            release.send(()).unwrap();
            assert!(running.join().unwrap().is_err());
            meeting.reload().unwrap();
            assert!(pipeline::should_resume(&meeting), "{:?}", meeting.meta.failed);
            drop(engine);
            let mut reopened = Engine::on(library, Arc::new(|| {}));
            reopened.initial_meetings(&HashSet::new()).unwrap();
            reopened.resume_with(note_resume_meeting);
            let outcome = reopened.updates_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
            assert!(matches!(outcome, Update::Finished(_, Ok(()))));
            assert_eq!(resumed_notes(&meeting.id()).as_deref(), Some(if assistant { "" } else { "linked notes" }));
        }
        server.unblock();
        responder.join().unwrap();
    }

    /// What each resumed meeting's notes read as, by the meeting's folder: tests run side by
    /// side, so one slot for all of them would be the other test's answer half the time.
    static RESUME_NOTES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

    fn resumed_notes(id: &str) -> Option<String> {
        RESUME_NOTES.lock().unwrap().iter().rev().find(|(of, _)| of == id).map(|(_, notes)| notes.clone())
    }

    fn note_resume_meeting(
        meeting: &mut store::Meeting,
        _: &store::Claim,
        _: &mut dyn FnMut(Step),
        _: &Cancel,
    ) -> Result<()> {
        let notes = meeting.notes()?;
        RESUME_NOTES.lock().unwrap().push((meeting.id(), notes));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn deferred_assistant_write_up_keeps_its_origin_when_released() {
        let (tmp, library) = library();
        let mut meeting = library.create("Deferred assistant", at("2026-11-10T09:07:00[UTC]")).unwrap();
        meeting.modify(|meta| meta.status = Status::Transcribed).unwrap();
        let outside = tmp.path().join("outside.txt");
        std::fs::write(&outside, "external notes").unwrap();
        std::os::unix::fs::symlink(&outside, meeting.dir().join("notes.md")).unwrap();
        std::fs::write(meeting.dir().join(".write-up-job.json"), r#"{"assistant":true}"#).unwrap();

        let (id, uid) = (meeting.id(), meeting.uid());
        let mut engine = Engine::on(library, Arc::new(|| {}));
        let rows = engine.initial_meetings(&HashSet::from([uid.as_str()])).unwrap();
        assert!(resuming(&rows).is_empty());
        assert!(!engine.working.lock().unwrap().contains_key(&id));
        engine.resume_with(note_resume_meeting);
        assert_eq!(engine.resume_after_recovery_with(&uid, &id, note_resume_meeting), Some(id.clone()));
        let outcome = engine.updates_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert!(matches!(outcome, Update::Finished(done, Ok(())) if done == id), "{id}");
        assert_eq!(resumed_notes(&id).as_deref(), Some(""), "the assistant must not read the linked notes");
        assert_eq!(engine.resume_after_recovery_with(&uid, &id, note_resume_meeting), None);
    }

    #[test]
    fn an_assistant_job_resumed_after_a_transient_failure_stays_the_assistants() {
        let (tmp, library) = library();
        let mut m = library.create("Writing", at("2026-11-10T09:01:00[UTC]")).unwrap();
        m.set_notes("- mine").unwrap();
        m.set_transcript(&Transcript {
            engine: "test".into(),
            segments: vec![Segment { speaker: "s1".into(), start_ms: 0, end_ms: 900, text: "Hi.".into() }],
        })
        .unwrap();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", server.server_addr());
        std::thread::spawn(move || {
            for mut request in server.incoming_requests() {
                let mut body = Vec::new();
                let _ = std::io::Read::read_to_end(&mut request.as_reader(), &mut body);
                let mut response = tiny_http::Response::from_string("busy").with_status_code(503);
                response.add_header(tiny_http::Header::from_bytes("Retry-After", "0").unwrap());
                let _ = request.respond(response);
            }
        });
        let mut config = Config::default();
        config.notes.provider = Some(runola_core::config::NotesProvider::Endpoint);
        config.notes.base_url = base;
        config.notes.api_key = "n".into();
        let mut assistant = library.load_exact_for_assistants(&m.id()).unwrap().unwrap();
        assert!(
            pipeline::write_up_with(&config, &mut assistant, &mut |_| {}, &Cancel::never()).is_err(),
            "the notes model is unreachable"
        );
        let failed = library.find(&m.id()).unwrap();
        assert!(pipeline::should_resume(&failed), "{:?}", failed.meta.failed);

        // If resume treats it as a person's job, this linked note is read.
        let outside = tmp.path().join("secret-notes.md");
        std::fs::write(&outside, "SECRET").unwrap();
        std::fs::remove_file(m.dir().join("notes.md")).unwrap();
        std::os::unix::fs::symlink(&outside, m.dir().join("notes.md")).unwrap();
        let mut engine = Engine::on(library.clone(), Arc::new(|| {}));
        let queued = resuming(&engine.initial_meetings(&HashSet::new()).unwrap());
        engine.resume_with(note_resume_meeting);
        assert_eq!(queued, vec![m.id()]);
        assert_eq!(finished(&engine, 1), queued);
        assert_eq!(resumed_notes(&m.id()).unwrap(), "", "resumed as an assistant's job");
    }

    #[test]
    fn a_persons_retry_clears_the_assistants_recorded_origin() {
        let (tmp, library) = library();
        let mut m = library.create("Writing", at("2026-11-10T09:02:00[UTC]")).unwrap();
        m.set_notes("- mine").unwrap();
        m.set_transcript(&Transcript {
            engine: "test".into(),
            segments: vec![Segment { speaker: "s1".into(), start_ms: 0, end_ms: 900, text: "Hi.".into() }],
        })
        .unwrap();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", server.server_addr());
        std::thread::spawn(move || {
            for mut request in server.incoming_requests() {
                let mut body = Vec::new();
                let _ = std::io::Read::read_to_end(&mut request.as_reader(), &mut body);
                let mut response = tiny_http::Response::from_string("busy").with_status_code(503);
                response.add_header(tiny_http::Header::from_bytes("Retry-After", "0").unwrap());
                let _ = request.respond(response);
            }
        });
        let mut config = Config::default();
        config.notes.provider = Some(runola_core::config::NotesProvider::Endpoint);
        config.notes.base_url = base;
        config.notes.api_key = "n".into();
        let mut assistant = library.load_exact_for_assistants(&m.id()).unwrap().unwrap();
        assert!(pipeline::write_up_with(&config, &mut assistant, &mut |_| {}, &Cancel::never()).is_err());
        assert!(pipeline::should_resume(&library.find(&m.id()).unwrap()));

        // The person presses Try again: their job clears the assistant's marker even though
        // this attempt fails too.
        let mut person = library.find(&m.id()).unwrap();
        assert!(pipeline::write_up_with(&config, &mut person, &mut |_| {}, &Cancel::never()).is_err());

        let outside = tmp.path().join("secret-notes.md");
        std::fs::write(&outside, "SECRET").unwrap();
        std::fs::remove_file(m.dir().join("notes.md")).unwrap();
        std::os::unix::fs::symlink(&outside, m.dir().join("notes.md")).unwrap();
        let mut engine = Engine::on(library.clone(), Arc::new(|| {}));
        let queued = resuming(&engine.initial_meetings(&HashSet::new()).unwrap());
        engine.resume_with(note_resume_meeting);
        assert_eq!(queued, vec![m.id()]);
        assert_eq!(finished(&engine, 1), queued);
        assert_eq!(resumed_notes(&m.id()).unwrap(), "SECRET", "the person's retry stays a person's");
    }

    /// The news from an import, waited for.
    fn imported(engine: &Engine) -> Update {
        let started = Instant::now();
        while started.elapsed() < std::time::Duration::from_secs(30) {
            if let Some(update) = engine.updates().into_iter().find(|u| !matches!(u, Update::Importing(_))) {
                return update;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("the import never said how it went");
    }

    #[test]
    fn an_import_always_says_how_it_went_and_frees_the_way_for_the_next() {
        let (tmp, library) = library();
        let media = Path::new(env!("CARGO_MANIFEST_DIR")).join("../runola-core/tests/media");
        let engine = Engine::on(library, Arc::new(|| {}));
        // Damaged where the decoders assert, and panic: a WebM with its EBML header broken.
        let mut webm = std::fs::read(media.join("tone.webm")).unwrap();
        webm[4] = 0;
        let damaged = tmp.path().join("damaged.webm");
        std::fs::write(&damaged, webm).unwrap();
        engine.import(damaged).unwrap();
        assert!(engine.import(media.join("tone.m4a")).is_err(), "one at a time");
        assert!(matches!(imported(&engine), Update::Imported(Err(why)) if why.contains("damaged")));
        engine.import(media.join("tone.m4a")).unwrap();
        let Update::Imported(Ok(target)) = imported(&engine) else { panic!("the next import goes ahead") };
        assert_eq!(engine.reload(&target.folder).unwrap().uid, target.uid);

        // However the thread ends, even in a way nobody planned for, the window hears.
        *engine.importing.lock().unwrap() = Some(Cancel::default());
        drop(Ended {
            importing: engine.importing.clone(),
            tx: engine.updates_tx.clone(),
            waker: engine.waker.clone(),
            update: None,
        });
        assert!(matches!(imported(&engine), Update::Imported(Err(_))));
        assert!(engine.importing.lock().unwrap().is_none(), "and another can start");
    }

    #[test]
    fn a_second_write_up_while_the_first_runs_is_let_go() {
        let (_tmp, library) = library();
        let m = library.create("Twice", at("2026-11-10T09:00:00.31[UTC]")).unwrap();
        let engine = Engine::on(library, Arc::new(|| {}));
        let gate = GATE.lock().unwrap();
        assert!(engine.write_up_with(&m.id(), note_it));
        assert!(!engine.write_up_with(&m.id(), note_it), "already under way");
        drop(gate);
        assert_eq!(finished(&engine, 1), [m.id()]);
        assert!(engine.updates().is_empty(), "and nothing more is reported");
        assert!(engine.write_up_with(&m.id(), note_it), "once done, it can be written up again");
        assert_eq!(finished(&engine, 1), [m.id()]);
    }

    #[test]
    fn levels_and_app_names_are_made_readable() {
        assert_eq!(meter(1.0), 1.0);
        assert_eq!(meter(0.0), 0.0);
        assert!((meter(0.063) - 0.5).abs() < 0.01, "-24 dB sits mid-bar");
        assert_eq!(app_name("Google Chrome input"), "Google Chrome");
        assert_eq!(app_name("ZOOM VoiceEngine"), "Zoom");
        assert_eq!(app_name("Firefox"), "Firefox");
    }

    /// Moves a meeting to the real trash, so only with a throwaway one: `scripts/real-test.sh`.
    #[test]
    #[ignore = "uses the desktop's trash; run scripts/real-test.sh"]
    fn a_real_meeting_comes_back_from_the_trash() {
        let data = std::env::var("XDG_DATA_HOME").unwrap_or_default();
        assert!(data.contains("runola-real-test"), "the trash must be the throwaway one");
        std::fs::create_dir_all(&data).unwrap();
        // Beside the trash, on the same disk, as a library in your home folder is.
        let tmp = tempfile::tempdir_in(&data).unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let m = library.create("Thrown away", at("2026-11-10T09:00:00.41[UTC]")).unwrap();
        std::fs::write(m.dir().join("notes.md"), "keep me").unwrap();
        let mut engine = Engine::on(library, Arc::new(|| {}));
        let trashed = engine.trash(&m.id()).unwrap();
        assert!(!m.dir().exists(), "moved out of the library");
        let back = |engine: &Engine, trashed| {
            engine.restore(&m.id(), trashed);
            loop {
                if let Some(Update::Restored(_, outcome)) = engine.updates().pop() {
                    return outcome;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };
        let dir = trashed.dir.clone();
        back(&engine, trashed).unwrap();
        assert_eq!(std::fs::read_to_string(m.dir().join("notes.md")).unwrap(), "keep me", "back as it was");
        let again = Trashed { dir, in_trash: None };
        assert!(back(&engine, again).is_err(), "and only once");
    }

    #[test]
    fn a_meeting_being_written_up_here_is_not_moved_to_the_trash() {
        let (_tmp, library) = library();
        let m = library.create("Busy", at("2026-11-10T09:00:00.41[UTC]")).unwrap();
        let mut engine = Engine::on(library, Arc::new(|| {}));
        // A write-up in this process holds it, as `run` would.
        let claim = m.claim().unwrap();
        assert!(engine.trash(&m.id()).is_err());
        assert!(m.dir().is_dir(), "left where the write-up expects it");
        drop(claim);
    }

    /// A written-up meeting with audio, recorded long ago.
    fn old_meeting(library: &Library, title: &str, started: &str) -> store::Meeting {
        let mut m = library.create(title, at(started)).unwrap();
        std::fs::write(m.mic_track(), b"audio").unwrap();
        m.modify(|meta| meta.status = Status::Recorded).unwrap();
        let said = runola_core::stt::Segment { speaker: "s1".into(), start_ms: 0, end_ms: 900, text: "Hi".into() };
        m.set_transcript(&Transcript { engine: "local:parakeet".into(), segments: vec![said] }).unwrap();
        m.set_enhanced("## Notes", "model").unwrap();
        m
    }

    #[test]
    fn a_sweep_leaves_what_plays_records_or_is_written_up_at_that_moment() {
        let (_tmp, library) = library();
        let playing = old_meeting(&library, "Playing", "2026-01-05T09:00:00[UTC]");
        let working = old_meeting(&library, "Working", "2026-01-06T09:00:00[UTC]");
        let free = old_meeting(&library, "Free", "2026-01-07T09:00:00[UTC]");
        let shared = Mutex::new(Some(playing.id()));
        let busy = Mutex::new(HashMap::from([(
            working.id(),
            WriteUp {
                target: MeetingJob::new(working.id(), working.uid(), JobOrigin::Person),
                cancel: Arc::default(),
                running: true,
            },
        )]));
        let swept = sweep_in(&library, KeepAudio::Days30, None, &shared, None, &busy).unwrap();
        assert_eq!(swept.removed, vec![free.id()]);
        for kept in [&playing, &working] {
            assert!(kept.mic_track().is_file(), "{}", kept.meta.title);
        }
        // Once it stops playing, it goes like any other.
        *shared.lock().unwrap() = None;
        let swept = sweep_in(&library, KeepAudio::Days30, None, &shared, None, &busy).unwrap();
        assert_eq!(swept.removed, vec![playing.id()]);
    }

    #[test]
    fn write_up_again_never_clears_a_meeting_whose_audio_went_after_it_was_listed() {
        let (_tmp, library) = library();
        let m = old_meeting(&library, "Old", "2026-01-05T09:00:00[UTC]");
        // The window listed it with audio; then a sweep took it.
        sweep_in(&library, KeepAudio::Days30, None, &Mutex::new(None), None, &Mutex::default()).unwrap();
        let mut fresh = m.clone();
        assert!(pipeline::write_up_again(&Config::default(), &mut fresh, &mut |_| {}, &Cancel::never()).is_err());
        let read = store::Meeting::load(m.dir()).unwrap();
        assert!(read.transcript().unwrap().is_some() && read.enhanced().unwrap().is_some());
    }
}
