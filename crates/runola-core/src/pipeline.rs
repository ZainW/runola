//! Writing a meeting up: from audio on disk to a transcript to finished notes. Each step
//! saves its result, so a failure part-way can be picked up from where it stopped.

use anyhow::{Context, Result, bail};

use crate::capture;
use crate::config::{Config, SttEngine};
use crate::jobs::{self, Cancel, Cancelled, Kind};
use crate::notes::Writing;
use crate::store::{Claim, DEFAULT_TITLE, Failure, MIC_TRACK, Meeting, SYSTEM_TRACK, Status};
use crate::stt::{self, Partials, Progress, Tracks};

/// What the pipeline is doing, for whoever is watching.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// Fetching the local engine's models, the first time it is used. Percent done.
    Downloading(u8),
    /// Transcribing, and how far it has got, as far as the engine can tell.
    Transcribing(Progress),
    /// Writing the notes, and which part of that.
    Writing(Writing),
}

impl Step {
    /// The step in a few plain words, for the command line and the service's status:
    /// "transcribing… 40%, about 4 min left", "writing the notes, part 2 of 4…". `left` is the
    /// time left in seconds, said only while transcription on this machine is measured.
    pub fn words(&self, left: Option<f64>) -> String {
        match *self {
            Step::Downloading(percent) => format!("downloading the transcription models… {percent}%"),
            Step::Transcribing(Progress::Started) => "transcribing…".into(),
            Step::Transcribing(Progress::Done(done)) => match left {
                Some(left) => format!("transcribing… {}%, {}", percent(done), crate::time_left::words(left)),
                None => format!("transcribing… {}%", percent(done)),
            },
            Step::Transcribing(Progress::Uploading(sent)) => {
                format!("uploading the audio to Soniox… {}%", percent(sent))
            }
            Step::Transcribing(Progress::AtService) => "Soniox is transcribing…".into(),
            Step::Transcribing(Progress::Fetching) => "fetching the transcript from Soniox…".into(),
            Step::Writing(Writing::Whole) => "writing the notes…".into(),
            Step::Writing(Writing::Part { part, parts }) => format!("writing the notes, part {part} of {parts}…"),
            Step::Writing(Writing::Joining) => "putting the notes from each part together…".into(),
        }
    }

    /// [`Self::words`] as a sentence: "Transcribing… 40%, about 4 min left".
    pub fn sentence(&self, left: Option<f64>) -> String {
        stt::capitalised(&self.words(left))
    }

    /// How far the whole write-up is, out of 100, for a progress that only goes up: fetching
    /// the models is the first half of a first run, transcribing runs from 55 to 89, and
    /// writing the notes from 90.
    pub fn progress(&self) -> u8 {
        let between = |from: f32, to: f32, share: f32| (from + (to - from) * share.clamp(0.0, 1.0)).floor() as u8;
        match *self {
            Step::Downloading(percent) => 1 + percent.min(100) / 2,
            Step::Transcribing(Progress::Started) => 55,
            Step::Transcribing(Progress::Done(done)) => between(55.0, 89.0, done),
            Step::Transcribing(Progress::Uploading(sent)) => between(55.0, 65.0, sent),
            Step::Transcribing(Progress::AtService) => 70,
            Step::Transcribing(Progress::Fetching) => 85,
            Step::Writing(Writing::Whole) => 90,
            Step::Writing(Writing::Part { part, parts }) => between(90.0, 98.0, part as f32 / parts.max(1) as f32),
            Step::Writing(Writing::Joining) => 99,
        }
    }
}

/// A share as a whole percent, never 100 before it is all done.
pub fn percent(share: f32) -> u32 {
    let percent = (share.clamp(0.0, 1.0) * 100.0).floor() as u32;
    if share < 1.0 { percent.min(99) } else { 100 }
}

/// Takes a meeting as far as finished notes, skipping what is already done. Only one Runola
/// works on a meeting at a time: this fails at once, with [`Busy`](crate::store::Busy), if another has it.
///
/// A failure is saved with the meeting, so whoever opens it next knows why it has no notes
/// and whether trying again by itself could help ([`should_resume`]).
pub fn write_up(config: &Config, meeting: &mut Meeting, on_step: &mut dyn FnMut(Step)) -> Result<()> {
    write_up_with(config, meeting, on_step, &Cancel::never())
}

pub const MEETING_CHANGED: &str = "the meeting changed; nothing was written up";

/// The folder is where to look; the uid is what the job is allowed to change.
#[derive(Clone)]
pub struct MeetingJob {
    pub folder: String,
    pub uid: String,
    pub origin: JobOrigin,
}

#[derive(Clone, Copy)]
pub enum JobOrigin {
    Person,
    Assistant,
    Resume,
}

impl MeetingJob {
    pub fn new(folder: impl Into<String>, uid: impl Into<String>, origin: JobOrigin) -> Self {
        Self { folder: folder.into(), uid: uid.into(), origin }
    }

    pub fn with_claim<T>(
        &self,
        library: &std::path::Path,
        work: impl FnOnce(&mut Meeting, &Claim) -> Result<T>,
    ) -> Result<T> {
        use std::path::Path;
        let folder = Path::new(&self.folder);
        anyhow::ensure!(
            folder.file_name() == Some(folder.as_os_str())
                && self.uid.starts_with('m')
                && self.uid.bytes().all(|byte| byte.is_ascii_alphanumeric()),
            MEETING_CHANGED,
        );
        let claim = Meeting::claim_uid(library, &self.uid, &self.folder)?;
        let dir = library.join(folder);
        let assistant = match self.origin {
            JobOrigin::Person => false,
            JobOrigin::Assistant => true,
            JobOrigin::Resume => jobs::job_is_assistant(&dir, &self.uid),
        };
        let mut meeting = if assistant { Meeting::load_for_assistants(dir) } else { Meeting::load(dir) }
            .map_err(|_| anyhow::anyhow!(MEETING_CHANGED))?;
        anyhow::ensure!(meeting.uid() == self.uid, MEETING_CHANGED);
        work(&mut meeting, &claim)
    }
}

fn reload_for_write_up(meeting: &mut Meeting) -> Result<Claim> {
    let uid = meeting.uid();
    let claim = meeting.claim()?;
    meeting.reload().map_err(|_| anyhow::anyhow!(MEETING_CHANGED))?;
    anyhow::ensure!(meeting.uid() == uid, MEETING_CHANGED);
    Ok(claim)
}

/// [`write_up`], stopping cleanly where it can once `cancel` is set.
pub fn write_up_with(
    config: &Config,
    meeting: &mut Meeting,
    on_step: &mut dyn FnMut(Step),
    cancel: &Cancel,
) -> Result<()> {
    let claim = reload_for_write_up(meeting)?;
    write_up_claimed_saving_failure(config, meeting, &claim, on_step, cancel)
}

pub fn write_up_claimed_saving_failure(
    config: &Config,
    meeting: &mut Meeting,
    claim: &Claim,
    on_step: &mut dyn FnMut(Step),
    cancel: &Cancel,
) -> Result<()> {
    with_job_origin(meeting, claim, |meeting| write_up_saving_failure(config, meeting, claim, on_step, cancel))
}

/// A failure or crash leaves the origin for the next launch. Only the holder can replace it.
fn with_job_origin(meeting: &mut Meeting, claim: &Claim, work: impl FnOnce(&mut Meeting) -> Result<()>) -> Result<()> {
    anyhow::ensure!(claim.is_for(meeting), MEETING_CHANGED);
    jobs::remember_job_origin(meeting, meeting.reads_for_assistants())?;
    let outcome = work(meeting);
    if outcome.is_ok()
        && let Err(e) = jobs::remember_job_origin(meeting, false)
    {
        log::warn!("couldn't clear who started the write-up: {e:#}");
    }
    outcome
}

/// Writes a replacement off to the side, keeping the previous write-up until it is ready.
pub fn write_up_again(
    config: &Config,
    meeting: &mut Meeting,
    on_step: &mut dyn FnMut(Step),
    cancel: &Cancel,
) -> Result<()> {
    let claim = reload_for_write_up(meeting)?;
    write_up_again_claimed(config, meeting, &claim, on_step, cancel)
}

pub fn write_up_again_claimed(
    config: &Config,
    meeting: &mut Meeting,
    claim: &Claim,
    on_step: &mut dyn FnMut(Step),
    cancel: &Cancel,
) -> Result<()> {
    with_job_origin(meeting, claim, |meeting| {
        cancel.check()?;
        let before = meeting.enhanced_revision()?;
        let (stage, mut staged) = meeting.stage_rewrite(claim)?;
        recover_if_recording(meeting)?;
        let transcript = transcribe_into(config, meeting, &staged, on_step, cancel)?;
        cancel.check()?;
        staged.set_transcript(&transcript)?;
        let writer = write_notes_to(config, &mut staged, on_step, cancel)?;
        cancel.check()?;
        meeting.publish_rewrite(&staged, before, claim)?;
        drop(stage);
        name_from_notes(meeting, claim, &writer, cancel);
        Ok(())
    })
}

fn write_up_saving_failure(
    config: &Config,
    meeting: &mut Meeting,
    claim: &Claim,
    on_step: &mut dyn FnMut(Step),
    cancel: &Cancel,
) -> Result<()> {
    if meeting.meta.failed.is_some() || meeting.meta.write_up_stopped {
        meeting.modify(|meta| {
            meta.failed = None;
            meta.write_up_stopped = false;
        })?;
    }
    let outcome = meeting.reconcile(claim).and_then(|_| write_up_claimed(config, meeting, claim, on_step, cancel));
    if let Err(e) = &outcome {
        if e.is::<Cancelled>() {
            meeting.modify(|meta| meta.write_up_stopped = true)?;
        } else {
            let failure = Failure { reason: format!("{e:#}"), lasting: lasting(e) };
            if let Err(saving) = meeting.modify(|meta| meta.failed = Some(failure)) {
                log::warn!("couldn't save why \"{}\" wasn't written up: {saving:#}", meeting.meta.title);
            }
        }
    }
    outcome
}

fn write_up_claimed(
    config: &Config,
    meeting: &mut Meeting,
    claim: &Claim,
    on_step: &mut dyn FnMut(Step),
    cancel: &Cancel,
) -> Result<()> {
    cancel.check()?;
    recover_if_recording(meeting)?;
    if meeting.transcript()?.is_none() {
        let transcript = transcribe_with(config, meeting, on_step, cancel)?;
        cancel.check()?;
        meeting.set_transcript(&transcript)?;
    }
    if meeting.enhanced()?.is_none() {
        cancel.check()?;
        notes(config, meeting, claim, on_step, cancel)?;
    }
    Ok(())
}

fn recover_if_recording(meeting: &mut Meeting) -> Result<()> {
    if meeting.meta.status == Status::Recording {
        // The recording was cut short. Measure what made it to disk and carry on.
        meeting.refuse_linked_tracks()?;
        let recording = capture::recover(meeting.dir())?;
        meeting.modify(|meta| {
            meta.duration_ms = recording.duration.as_millis() as u64;
            meta.mic = recording.mic;
            meta.system = recording.system;
            meta.problems.extend(recording.problems);
            meta.status = Status::Recorded;
        })?;
    }
    Ok(())
}

/// Whether trying the same thing again can't help until something changes: a missing or
/// refused key, audio Soniox can't read. Not being able to reach a service passes by itself.
pub fn lasting(error: &anyhow::Error) -> bool {
    let unreachable = error.downcast_ref::<stt::soniox::Unreachable>().is_some()
        || error.downcast_ref::<crate::notes::Unavailable>().is_some()
        || error.downcast_ref::<Cancelled>().is_some();
    let offline = matches!(
        error.downcast_ref::<ureq::Error>(),
        Some(ureq::Error::Io(_) | ureq::Error::Timeout(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed)
    );
    !unreachable && !offline
}

/// Whether a meeting found on disk should be written up without being asked: it was recorded
/// (or its recording was cut short) and has no notes yet, nothing is working on it, and it
/// didn't fail last time for a reason that trying again won't fix. Those wait for someone to
/// press Try again.
pub fn should_resume(meeting: &Meeting) -> bool {
    let meta = &meeting.meta;
    let unfinished = match meta.status {
        // What a cut-short recording holds isn't known until it is measured.
        Status::Recording => true,
        Status::Recorded => meta.mic.has_audio() || meta.system.has_audio(),
        Status::Transcribed => true,
        Status::Enhanced => false,
    };
    unfinished
        && !meta.write_up_stopped
        && !meta.failed.as_ref().is_some_and(|f| f.lasting)
        && !meeting.claimed_elsewhere()
}

/// Writes the finished notes, from the transcript with its speakers as they are named now.
/// Notes already there are replaced only once the new ones have arrived, and only if nobody
/// changed them meanwhile.
pub fn write_notes(config: &Config, meeting: &mut Meeting, on_step: &mut dyn FnMut(Step)) -> Result<()> {
    write_notes_with(config, meeting, on_step, &Cancel::never())
}

/// [`write_notes`], stopping cleanly where it can once `cancel` is set.
pub fn write_notes_with(
    config: &Config,
    meeting: &mut Meeting,
    on_step: &mut dyn FnMut(Step),
    cancel: &Cancel,
) -> Result<()> {
    let claim = reload_for_write_up(meeting)?;
    write_notes_claimed(config, meeting, &claim, on_step, cancel)
}

pub fn write_notes_claimed(
    config: &Config,
    meeting: &mut Meeting,
    claim: &Claim,
    on_step: &mut dyn FnMut(Step),
    cancel: &Cancel,
) -> Result<()> {
    with_job_origin(meeting, claim, |meeting| {
        meeting.reconcile(claim)?;
        notes(config, meeting, claim, on_step, cancel)
    })
}

/// Transcribes a meeting and saves the transcript, replacing any it had.
pub fn transcribe_and_save(config: &Config, meeting: &mut Meeting, on_step: &mut dyn FnMut(Step)) -> Result<()> {
    let claim = meeting.claim()?;
    meeting.reload()?;
    if meeting.meta.status == Status::Recording {
        bail!("\"{}\" is still recording, or its recording was interrupted; write it up instead", meeting.meta.title);
    }
    meeting.reconcile(&claim)?;
    let transcript = transcribe_with(config, meeting, on_step, &Cancel::never())?;
    meeting.set_transcript(&transcript)
}

/// Writes the finished notes, then names the meeting from them if nobody has named it.
fn notes(
    config: &Config,
    meeting: &mut Meeting,
    claim: &Claim,
    on_step: &mut dyn FnMut(Step),
    cancel: &Cancel,
) -> Result<()> {
    let writer = write_notes_to(config, meeting, on_step, cancel)?;
    name_from_notes(meeting, claim, &writer, cancel);
    Ok(())
}

fn write_notes_to(
    config: &Config,
    meeting: &mut Meeting,
    on_step: &mut dyn FnMut(Step),
    cancel: &Cancel,
) -> Result<crate::notes::Writer> {
    // What the finished notes were before: if they change while these are written (edited by
    // hand, say), the edit wins.
    let before = meeting.enhanced_revision()?;
    on_step(Step::Writing(Writing::Whole));
    cancel.check()?;
    let writer = config.notes_writer()?.cancel(cancel.clone());
    let kind = if writer.runs_here() { Kind::Local } else { Kind::Cloud };
    let notes = {
        let _slot = jobs::admit(kind, cancel)?;
        let result = writer.enhance_reporting(meeting, &mut |writing| on_step(Step::Writing(writing)));
        cancel.check()?;
        result?
    };
    meeting.set_enhanced_unless_changed(&notes, writer.model(), before)?;
    Ok(writer)
}

fn name_from_notes(meeting: &mut Meeting, claim: &Claim, writer: &crate::notes::Writer, cancel: &Cancel) {
    if meeting.meta.title == DEFAULT_TITLE {
        // Only a nicety: the notes are saved either way, and the meeting keeps its old name.
        let kind = if writer.runs_here() { Kind::Local } else { Kind::Cloud };
        let named = (|| {
            let _slot = jobs::admit(kind, cancel)?;
            let notes = meeting.enhanced()?.context("there are no finished notes to name the meeting")?;
            writer.title(&notes)
        })();
        match named.and_then(|title| meeting.retitle_claimed(&title, claim)) {
            Ok(()) => {}
            Err(e) if e.is::<Cancelled>() => {}
            Err(e) => log::warn!("couldn't name the meeting from its notes: {e:#}"),
        }
    }
}

/// Transcribes a recorded meeting with the engine the settings choose, leaving out a track
/// that stayed silent. Only each track's own transcript is saved, as it is done, for a retry
/// to pick up; the merged one is the caller's to save.
pub fn transcribe(config: &Config, meeting: &Meeting, on_step: &mut dyn FnMut(Step)) -> Result<stt::Transcript> {
    transcribe_with(config, meeting, on_step, &Cancel::never())
}

fn transcribe_with(
    config: &Config,
    meeting: &Meeting,
    on_step: &mut dyn FnMut(Step),
    cancel: &Cancel,
) -> Result<stt::Transcript> {
    transcribe_into(config, meeting, meeting, on_step, cancel)
}

fn transcribe_into(
    config: &Config,
    meeting: &Meeting,
    partials: &dyn Partials,
    on_step: &mut dyn FnMut(Step),
    cancel: &Cancel,
) -> Result<stt::Transcript> {
    cancel.check()?;
    if let Some(removed) = meeting.meta.audio_removed {
        bail!(
            "the recording of \"{}\" was removed after {} days, so there is nothing to transcribe",
            meeting.meta.title,
            removed.after_days
        );
    }
    let track = |heard: bool, name: &str| -> Result<Option<std::path::PathBuf>> {
        if !heard {
            return Ok(None);
        }
        meeting.recording_track(name).map(Some)
    };
    let mic = track(meeting.meta.mic.has_audio(), MIC_TRACK)?;
    let system = track(meeting.meta.system.has_audio(), SYSTEM_TRACK)?;
    let tracks = Tracks { mic: mic.as_deref(), system: system.as_deref() };
    match config.stt_engine() {
        SttEngine::Soniox => {
            let soniox = config.soniox()?.cancel(cancel.clone());
            on_step(Step::Transcribing(Progress::Started));
            let _slot = jobs::admit(Kind::Cloud, cancel)?;
            // Whatever an earlier run couldn't delete from Soniox goes first.
            soniox.clean_up_earlier();
            let _interrupt = soniox.interrupt_on_cancel()?;
            let outcome =
                stt::transcribe(&soniox, &tracks, partials, &mut |progress| on_step(Step::Transcribing(progress)));
            if let Err(stopped) = cancel.check() {
                soniox.clean_up_cancelled()?;
                return Err(stopped);
            }
            outcome
        }
        SttEngine::Local => transcribe_here(&config.stt.local, &tracks, partials, on_step, cancel),
    }
}

/// Deletes what earlier write-ups left at Soniox because they were cut off, or because deleting
/// failed then. Quick when there is nothing: it only reads a file.
pub fn clean_up_remote(config: &Config) {
    if let Ok(soniox) = config.soniox() {
        soniox.clean_up_earlier();
    }
}

/// Transcribes on this machine, fetching the models first if this is the first time.
#[cfg(feature = "local")]
fn transcribe_here(
    local: &crate::config::LocalConfig,
    tracks: &Tracks<'_>,
    partials: &dyn Partials,
    on_step: &mut dyn FnMut(Step),
    cancel: &Cancel,
) -> Result<stt::Transcript> {
    use stt::local::{Local, models};
    let mut last = None;
    let recogniser = models::recogniser(local.model);
    let dir = models::dir()?;
    let models = models::ensure_with(&dir, recogniser, cancel, &mut |received, total| {
        let percent = (received * 100 / total.max(1)).min(100) as u8;
        if last != Some(percent) {
            last = Some(percent);
            on_step(Step::Downloading(percent));
        }
    })?;
    // Settings clears out models nothing uses any more; this is for whoever never opens it.
    if let Err(e) = models::remove_retired(&dir) {
        log::warn!("couldn't remove a model nothing uses any more: {e:#}");
    }
    on_step(Step::Transcribing(Progress::Started));
    // One local job at a time, across every Runola: each wants gigabytes and every core.
    let _slot = jobs::admit(Kind::Local, cancel)?;
    let engine = Local::new(recogniser, models, local.language_hint()).cancel(cancel.clone());
    stt::transcribe(&engine, tracks, partials, &mut |progress| on_step(Step::Transcribing(progress)))
}

#[cfg(not(feature = "local"))]
fn transcribe_here(
    _: &crate::config::LocalConfig,
    _: &Tracks<'_>,
    _: &dyn Partials,
    _: &mut dyn FnMut(Step),
    _: &Cancel,
) -> Result<stt::Transcript> {
    anyhow::bail!("This build of Runola has no local engine. Choose Soniox in Settings.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::OggOpusWriter;
    use crate::store::{Library, MIC_TRACK, Meta, SYSTEM_TRACK, TrackStats};
    use serde_json::json;
    use std::fs::File;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    /// One server playing both Soniox and the notes provider.
    fn services() -> String {
        services_refusing(Arc::default(), Arc::default())
    }

    /// The same, refusing the system audio track's upload while `refuse` is set, and noting
    /// which tracks are uploaded in `uploads`.
    fn services_refusing(refuse: Arc<AtomicBool>, uploads: Arc<Mutex<Vec<String>>>) -> String {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", server.server_addr());
        std::thread::spawn(move || {
            for mut request in server.incoming_requests() {
                let mut body = Vec::new();
                let _ = request.as_reader().read_to_end(&mut body);
                let body = String::from_utf8_lossy(&body).into_owned();
                let line = format!("{} {}", request.method(), request.url());
                let track = if body.contains("filename=\"system.ogg\"") { SYSTEM_TRACK } else { MIC_TRACK };
                let (code, reply) = match line.as_str() {
                    "POST /v1/files" if track == SYSTEM_TRACK && refuse.load(Ordering::Relaxed) => {
                        (400, json!({"message": "Invalid audio file."}))
                    }
                    "POST /v1/files" => {
                        uploads.lock().unwrap().push(track.to_owned());
                        (201, json!({"id": "f"}))
                    }
                    "POST /v1/transcriptions" => (201, json!({"id": "t", "status": "queued"})),
                    "GET /v1/transcriptions/t" => (200, json!({"id": "t", "status": "completed"})),
                    "GET /v1/transcriptions/t/transcript" => (
                        200,
                        json!({"id": "t", "text": "Ship it.", "tokens": [
                            {"text": "Ship", "start_ms": 100, "end_ms": 300, "confidence": 0.9, "speaker": "1"},
                            {"text": " it.", "start_ms": 310, "end_ms": 500, "confidence": 0.9, "speaker": "1"},
                        ]}),
                    ),
                    "POST /v1/chat/completions" => {
                        assert!(
                            body.contains("<transcript>") && body.contains("]"),
                            "the notes model is given the transcript"
                        );
                        (
                            200,
                            json!({"choices": [{"message": {"content": "## Decision\n- **ship friday** as agreed"}}]}),
                        )
                    }
                    _ if line.starts_with("DELETE ") => (204, json!(null)),
                    _ => (404, json!({"message": line})),
                };
                let text = if code == 204 { String::new() } else { reply.to_string() };
                let _ = request.respond(tiny_http::Response::from_string(text).with_status_code(code));
            }
        });
        base
    }

    fn config(base: &str) -> Config {
        let mut config = Config::default();
        config.stt.engine = SttEngine::Soniox;
        config.stt.soniox.api_key = "s".into();
        config.stt.soniox.base_url = base.into();
        config.notes.api_key = "n".into();
        config.notes.base_url = base.into();
        config
    }

    fn recorded_meeting(library: &Library) -> Meeting {
        let mut meeting = library.create("Planning", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
        let tone: Vec<f32> = (0..48_000).map(|i| (i as f32 * 0.05).sin() * 0.4).collect();
        for name in [MIC_TRACK, SYSTEM_TRACK] {
            let mut writer = OggOpusWriter::new(File::create(meeting.dir().join(name)).unwrap(), 32_000).unwrap();
            writer.push(&tone).unwrap();
            writer.finish().unwrap();
        }
        meeting.set_notes("ship friday").unwrap();
        meeting.meta.mic = TrackStats { peak: 0.4 };
        meeting.meta.status = Status::Recorded;
        meeting.save().unwrap();
        meeting
    }

    /// Each kind of step, in the order they came, once for each run of it.
    fn kinds(steps: &[Step]) -> Vec<&'static str> {
        let mut kinds: Vec<&str> = steps
            .iter()
            .map(|step| match step {
                Step::Downloading(_) => "downloading",
                Step::Transcribing(_) => "transcribing",
                Step::Writing(_) => "writing",
            })
            .collect();
        kinds.dedup();
        kinds
    }

    #[test]
    fn the_write_up_only_moves_forward_from_one_step_to_the_next() {
        let local = [
            Step::Downloading(0),
            Step::Downloading(100),
            Step::Transcribing(Progress::Started),
            Step::Transcribing(Progress::Done(0.5)),
            Step::Transcribing(Progress::Done(1.0)),
            Step::Writing(Writing::Whole),
            Step::Writing(Writing::Part { part: 1, parts: 4 }),
            Step::Writing(Writing::Part { part: 4, parts: 4 }),
            Step::Writing(Writing::Joining),
        ];
        let soniox = [
            Step::Transcribing(Progress::Started),
            Step::Transcribing(Progress::Uploading(1.0)),
            Step::Transcribing(Progress::AtService),
            Step::Transcribing(Progress::Fetching),
            Step::Writing(Writing::Whole),
        ];
        for steps in [&local[..], &soniox[..]] {
            let progress: Vec<u8> = steps.iter().map(Step::progress).collect();
            assert!(progress.windows(2).all(|w| w[0] < w[1]), "each step further on: {progress:?}");
        }
        assert_eq!(
            Step::Transcribing(Progress::Done(0.4)).sentence(Some(230.0)),
            "Transcribing… 40%, about 4 min left"
        );
        assert_eq!(Step::Transcribing(Progress::AtService).sentence(Some(230.0)), "Soniox is transcribing…");
    }

    #[test]
    fn a_recorded_meeting_ends_up_with_a_transcript_and_notes() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut meeting = recorded_meeting(&library);
        let mut steps = Vec::new();

        write_up(&config(&services()), &mut meeting, &mut |step| steps.push(step)).unwrap();

        assert_eq!(kinds(&steps), ["transcribing", "writing"]);
        let soniox: Vec<Progress> =
            steps.iter().filter_map(|step| if let Step::Transcribing(p) = step { Some(*p) } else { None }).collect();
        assert!(soniox.iter().any(|p| matches!(p, Progress::Uploading(_))), "says it is uploading: {soniox:?}");
        let (waiting, fetching) = (
            soniox.iter().position(|p| *p == Progress::AtService),
            soniox.iter().position(|p| *p == Progress::Fetching),
        );
        assert!(waiting.is_some() && waiting < fetching, "then that Soniox has it, then fetching: {soniox:?}");
        assert_eq!(steps.last(), Some(&Step::Writing(Writing::Whole)));
        let reloaded = library.find("Planning").unwrap();
        assert_eq!(reloaded.meta.status, Status::Enhanced);
        assert_eq!(reloaded.transcript().unwrap().unwrap().segments[0].text, "Ship it.");
        assert_eq!(reloaded.enhanced().unwrap().unwrap(), "## Decision\n- **ship friday** as agreed\n");
    }

    /// The local engine, start to finish, on real speech: you on the microphone track, two
    /// other voices on the system track. `scripts/real-test.sh` provides models and samples.
    #[cfg(feature = "local")]
    #[test]
    #[ignore = "needs the models and sample audio; run scripts/real-test.sh"]
    fn a_call_is_written_up_without_uploading_audio() {
        let samples = std::path::PathBuf::from(
            std::env::var("RUNOLA_SAMPLES").expect("RUNOLA_SAMPLES points at the sample audio"),
        );
        assert!(std::env::var_os("RUNOLA_MODELS").is_some(), "RUNOLA_MODELS points at the models");
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut meeting = library.create("Local call", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
        std::fs::copy(samples.join("jfk.ogg"), meeting.dir().join(MIC_TRACK)).unwrap();
        std::fs::copy(samples.join("dots-full.ogg"), meeting.dir().join(SYSTEM_TRACK)).unwrap();
        (meeting.meta.mic, meeting.meta.system) = (TrackStats { peak: 0.5 }, TrackStats { peak: 0.5 });
        meeting.meta.status = Status::Recorded;
        meeting.save().unwrap();

        // Only the notes model is reachable: there is no Soniox to upload to.
        let mut config = config(&services());
        config.stt.engine = SttEngine::Local;
        config.stt.soniox.base_url = "http://127.0.0.1:9".into();
        let mut steps = Vec::new();
        let started = std::time::Instant::now();
        write_up(&config, &mut meeting, &mut |step| steps.push(step)).unwrap();
        println!("written up in {:.1}s", started.elapsed().as_secs_f32());

        assert_eq!(
            kinds(&steps),
            ["transcribing", "writing"],
            "the models were already there, so nothing was downloaded"
        );
        let done: Vec<f32> = steps
            .iter()
            .filter_map(|step| if let Step::Transcribing(Progress::Done(d)) = step { Some(*d) } else { None })
            .collect();
        println!("progress: {done:?}");
        assert!(done.len() > 3 && done.windows(2).all(|w| w[0] <= w[1]), "progress only goes up: {done:?}");
        assert!(done.last() == Some(&1.0), "and ends done: {done:?}");
        let transcript = meeting.transcript().unwrap().unwrap();
        assert!(transcript.engine.starts_with("local:"), "{}", transcript.engine);
        let yours: String =
            transcript.segments.iter().filter(|s| s.speaker == stt::YOU).map(|s| s.text.to_lowercase()).collect();
        assert!(yours.contains("ask not what your country can do for you"), "{yours}");
        let theirs: Vec<_> = transcript.segments.iter().filter(|s| s.speaker != stt::YOU).collect();
        let last = theirs.last().unwrap();
        println!("{} segments from the system track, the last at {} ms: {}", theirs.len(), last.start_ms, last.text);
        assert!(theirs.len() > 10 && last.start_ms > 240_000, "five minutes of speech, in order, to the end");
        assert!(transcript.segments.windows(2).all(|w| w[0].start_ms <= w[1].start_ms), "merged in time order");
        assert_eq!(meeting.meta.status, Status::Enhanced);
    }

    /// A recording made elsewhere, imported and written up on this machine: two voices in one
    /// mixed track, told apart, and nobody taken for you. `scripts/real-test.sh` provides the
    /// models and an M4A made from transcribe.cpp's two-speaker sample, as a phone saves one.
    #[cfg(feature = "local")]
    #[test]
    #[ignore = "needs the models and sample audio; run scripts/real-test.sh"]
    fn an_imported_recording_is_written_up_with_its_speakers_apart() {
        let samples = std::path::PathBuf::from(
            std::env::var("RUNOLA_SAMPLES").expect("RUNOLA_SAMPLES points at the sample audio"),
        );
        assert!(std::env::var_os("RUNOLA_MODELS").is_some(), "RUNOLA_MODELS points at the models");
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path().join("library")).unwrap();
        let file = tmp.path().join("Two of us talking.m4a");
        std::fs::copy(samples.join("multitalker-2spk-mix.m4a"), &file).unwrap();
        let imported =
            crate::import::import(&library, &file, &crate::import::Options::default(), &mut |_| {}, &Cancel::never());
        let mut meeting = imported.unwrap();
        assert_eq!(meeting.meta.title, "Two of us talking");

        let mut config = config(&services());
        config.stt.engine = SttEngine::Local;
        config.stt.soniox.base_url = "http://127.0.0.1:9".into();
        let started = std::time::Instant::now();
        write_up(&config, &mut meeting, &mut |_| {}).unwrap();
        println!("written up in {:.1}s", started.elapsed().as_secs_f32());

        let transcript = meeting.transcript().unwrap().unwrap();
        let speakers = transcript.speaker_ids();
        println!("{} segments, speakers {speakers:?}", transcript.segments.len());
        assert!(!speakers.iter().any(|s| s == stt::YOU), "nobody is you: {speakers:?}");
        assert!(speakers.len() >= 2, "two voices told apart: {speakers:?}");
        assert!(speakers.iter().all(|s| s.starts_with('s')), "{speakers:?}");
        assert_eq!(meeting.meta.status, Status::Enhanced);
        assert!(file.is_file(), "the original stays");
    }

    #[test]
    #[cfg(unix)]
    fn an_assistant_write_up_refuses_a_linked_recording_before_any_upload() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let meeting = recorded_meeting(&library);
        let outside = tmp.path().join("outside.ogg");
        std::fs::rename(meeting.mic_track(), &outside).unwrap();
        std::os::unix::fs::symlink(&outside, meeting.mic_track()).unwrap();

        let uploads = Arc::new(Mutex::new(Vec::new()));
        let base = services_refusing(Arc::default(), uploads.clone());
        let config = config(&base);

        let mut assistant = library.load_exact_for_assistants(&meeting.id()).unwrap().unwrap();
        let error = format!("{:#}", write_up_with(&config, &mut assistant, &mut |_| {}, &Cancel::never()).unwrap_err());
        assert!(error.contains("its recording can't be read"), "{error}");
        assert!(uploads.lock().unwrap().is_empty(), "nothing was uploaded: {:?}", uploads.lock().unwrap());

        // The same meeting written up by a person, from the command line, follows the link as before.
        let mut person = library.find(&meeting.id()).unwrap();
        write_up_with(&config, &mut person, &mut |_| {}, &Cancel::never()).unwrap();
        assert!(uploads.lock().unwrap().iter().any(|t| t == MIC_TRACK), "{:?}", uploads.lock().unwrap());
        assert_eq!(person.meta.status, Status::Enhanced);
    }

    #[test]
    fn a_failure_keeps_what_was_done_and_a_retry_picks_up_from_there() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut meeting = recorded_meeting(&library);
        let base = services();
        let mut no_notes_key = config(&base);
        no_notes_key.notes.api_key.clear();

        no_notes_key.notes.base_url = "https://llm.example.com/v1".into();
        let error = write_up(&no_notes_key, &mut meeting, &mut |_| {}).unwrap_err();
        assert!(error.to_string().contains("notes model needs an API key"), "{error}");
        assert_eq!(meeting.meta.status, Status::Transcribed, "the transcript was kept");

        let mut steps = Vec::new();
        write_up(&config(&base), &mut meeting, &mut |step| steps.push(step)).unwrap();
        assert_eq!(kinds(&steps), ["writing"], "transcription is not paid for twice");
        assert_eq!(meeting.meta.status, Status::Enhanced);
    }

    #[test]
    fn an_interrupted_recording_is_recovered_before_it_is_written_up() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut meeting = recorded_meeting(&library);
        // As a crash leaves it: still marked recording, nothing known about the tracks.
        meeting.meta.status = Status::Recording;
        meeting.meta.mic = TrackStats::default();
        meeting.meta.duration_ms = 0;
        meeting.save().unwrap();

        write_up(&config(&services()), &mut meeting, &mut |_| {}).unwrap();
        assert_eq!(meeting.meta.status, Status::Enhanced);
        assert!(meeting.meta.duration_ms >= 900, "{}", meeting.meta.duration_ms);
        assert!(meeting.meta.mic.has_audio() && meeting.meta.system.has_audio());
    }

    #[test]
    fn a_failed_track_is_named_and_the_other_is_kept_for_the_retry() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut meeting = recorded_meeting(&library);
        meeting.meta.system = TrackStats { peak: 0.4 };
        meeting.save().unwrap();
        let (refuse, uploads) = (Arc::new(AtomicBool::new(true)), Arc::default());
        let config = config(&services_refusing(refuse.clone(), Arc::clone(&uploads)));

        let error = format!("{:#}", write_up(&config, &mut meeting, &mut |_| {}).unwrap_err());
        assert!(error.starts_with("The system audio track couldn't be transcribed"), "{error}");
        let failed = library.find("Planning").unwrap().meta.failed.expect("the failure is saved with the meeting");
        assert_eq!(failed.reason, error);
        assert!(failed.lasting, "Soniox refused the audio: trying again unchanged won't help");
        assert!(meeting.dir().join("mic.partial.json").is_file(), "the microphone track is kept");

        refuse.store(false, Ordering::Relaxed);
        uploads.lock().unwrap().clear();
        write_up(&config, &mut meeting, &mut |_| {}).unwrap();
        assert_eq!(*uploads.lock().unwrap(), [SYSTEM_TRACK], "only the track that failed is sent again");
        assert_eq!((meeting.meta.status, meeting.meta.failed.as_ref()), (Status::Enhanced, None));
        assert!(!meeting.dir().join("mic.partial.json").exists());
    }

    #[test]
    fn a_failure_that_may_pass_is_saved_as_such() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut meeting = recorded_meeting(&library);
        let mut nobody_there = config(&services());
        nobody_there.notes.base_url = "http://127.0.0.1:9/v1".into();
        assert!(write_up(&nobody_there, &mut meeting, &mut |_| {}).is_err());
        let failed = meeting.meta.failed.clone().unwrap();
        assert!(!failed.lasting, "{}", failed.reason);
        assert!(should_resume(&meeting), "so it is tried again at the next launch");
    }

    #[test]
    fn only_unfinished_meetings_nobody_else_has_and_that_may_still_work_are_resumed() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut n = 0;
        let mut meeting = |change: &dyn Fn(&mut Meta)| {
            n += 1;
            let mut m = library.create("M", format!("2026-11-10T09:{n:02}:00.{n}[UTC]").parse().unwrap()).unwrap();
            m.meta.status = Status::Recorded;
            m.meta.mic = TrackStats { peak: 0.4 };
            change(&mut m.meta);
            m.save().unwrap();
            m
        };
        let failure = |lasting| Some(Failure { reason: "no".into(), lasting });
        assert!(should_resume(&meeting(&|_| {})), "recorded, never written up");
        assert!(should_resume(&meeting(&|m| m.status = Status::Recording)), "a recording cut short");
        assert!(should_resume(&meeting(&|m| m.status = Status::Transcribed)), "notes still to write");
        assert!(should_resume(&meeting(&|m| m.failed = failure(false))), "Soniox was down last time");
        assert!(!should_resume(&meeting(&|m| m.status = Status::Enhanced)), "done");
        assert!(!should_resume(&meeting(&|m| m.mic = TrackStats::default())), "nothing was heard");
        assert!(!should_resume(&meeting(&|m| m.failed = failure(true))), "a missing key waits for you");

        // Another Runola (the command line, say) is writing this one up. Played by the `flock`
        // command, which macOS doesn't have.
        if !cfg!(target_os = "linux") {
            return;
        }
        let busy = meeting(&|_| {});
        let lock = busy.claim_file().expect("this machine has a runtime folder");
        let mut other = std::process::Command::new("flock").arg("-n").arg(&lock).args(["sleep", "5"]).spawn().unwrap();
        let started = std::time::Instant::now();
        while !busy.claimed_elsewhere() && started.elapsed() < std::time::Duration::from_secs(3) {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!should_resume(&busy));
        other.kill().unwrap();
        other.wait().unwrap();
    }

    #[test]
    fn a_write_up_cut_off_between_saving_and_recording_is_finished_without_paying_twice() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut meeting = recorded_meeting(&library);
        let uploads = Arc::new(Mutex::new(Vec::new()));
        let base = services_refusing(Arc::default(), uploads.clone());
        // A transcript saved, then a crash before meeting.json heard of it.
        let transcript = transcribe(&config(&base), &meeting, &mut |_| {}).unwrap();
        uploads.lock().unwrap().clear();
        crate::store::FAIL_NEXT_MODIFY.with(|fail| fail.set(true));
        assert!(meeting.set_transcript(&transcript).is_err());
        assert_eq!(library.find("Planning").unwrap().meta.status, Status::Recorded);

        write_up(&config(&base), &mut meeting, &mut |_| {}).unwrap();
        assert!(uploads.lock().unwrap().is_empty(), "the transcript on disk was used");
        let read = library.find("Planning").unwrap();
        assert_eq!(read.meta.status, Status::Enhanced);
        assert_eq!(read.meta.transcribed_with.as_deref(), Some(transcript.engine.as_str()));
    }

    #[test]
    fn notes_edited_while_new_ones_are_written_are_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut meeting = recorded_meeting(&library);
        let base = services();
        write_up(&config(&base), &mut meeting, &mut |_| {}).unwrap();
        // The notes are rewritten; the edit lands while the model is writing.
        let mut editor = library.find("Planning").unwrap();
        let mut edited = false;
        let error = write_notes(&config(&base), &mut meeting, &mut |step| {
            if matches!(step, Step::Writing(_)) && !std::mem::replace(&mut edited, true) {
                editor.edit_enhanced("## Mine\n- typed by hand", true).unwrap();
            }
        })
        .unwrap_err();
        assert!(error.is::<crate::store::Edited>(), "{error:#}");
        assert!(crate::pipeline::lasting(&error), "not retried by itself");
        assert_eq!(library.find("Planning").unwrap().enhanced().unwrap().unwrap(), "## Mine\n- typed by hand");
    }

    #[test]
    fn writing_up_again_holds_the_meeting_throughout() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut meeting = recorded_meeting(&library);
        let base = services();
        write_up(&config(&base), &mut meeting, &mut |_| {}).unwrap();
        let other = library.find("Planning").unwrap();
        let mut claimed_meanwhile = Vec::new();
        write_up_again(
            &config(&base),
            &mut meeting,
            &mut |_| claimed_meanwhile.push(other.claim().is_ok()),
            &Cancel::never(),
        )
        .unwrap();
        assert!(!claimed_meanwhile.is_empty() && claimed_meanwhile.iter().all(|got| !got), "{claimed_meanwhile:?}");
        assert_eq!(meeting.meta.status, Status::Enhanced);
    }

    #[test]
    fn stopping_or_failing_a_rewrite_keeps_the_old_transcript_notes_and_names() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut meeting = recorded_meeting(&library);
        let base = services();
        let original = stt::Transcript { engine: "previous".into(), segments: Vec::new() };
        meeting.set_transcript(&original).unwrap();
        meeting.rename_speaker("s1", "Priya").unwrap();
        meeting.set_enhanced("Previous notes", "previous").unwrap();
        let alternate = meeting.dir().join("enhanced.new.md");
        std::fs::write(&alternate, "Alternate notes").unwrap();
        let check = |m: &Meeting| {
            let read = Meeting::load(m.dir()).unwrap();
            assert_eq!(read.meta.status, Status::Enhanced);
            assert_eq!(read.transcript().unwrap().unwrap().engine, "previous");
            assert_eq!(read.enhanced().unwrap().as_deref(), Some("Previous notes"));
            assert_eq!(read.speaker_name("s1"), "Priya");
            assert_eq!(std::fs::read_to_string(&alternate).unwrap(), "Alternate notes");
        };
        let cancel = Cancel::default();
        let check_during = meeting.clone();
        let error = write_up_again(
            &config(&base),
            &mut meeting,
            &mut |step| {
                if matches!(step, Step::Writing(_)) {
                    check(&check_during);
                    cancel.cancel();
                }
            },
            &cancel,
        )
        .unwrap_err();
        assert!(error.is::<Cancelled>());
        check(&meeting);

        let mut broken = config(&base);
        broken.notes.base_url = format!("{base}/missing");
        assert!(write_up_again(&broken, &mut meeting, &mut |_| {}, &Cancel::never()).is_err());
        check(&meeting);
    }

    #[test]
    fn stopping_notes_drops_the_request_and_leaves_the_recording_and_transcript_safe() {
        use std::time::Duration;
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut meeting = recorded_meeting(&library);
        let captured = std::fs::read(meeting.mic_track()).unwrap();
        let cancel = Cancel::default();
        let stop = cancel.clone();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let stalled = format!("http://{}/v1", server.server_addr());
        let (held, done) = std::sync::mpsc::channel();
        let service = std::thread::spawn(move || {
            // Other tests may hold both cloud slots while this write-up is queued.
            let mut request = server.recv_timeout(Duration::from_secs(120)).unwrap().unwrap();
            assert_eq!(request.url(), "/v1/chat/completions");
            std::io::copy(request.as_reader(), &mut std::io::sink()).unwrap();
            stop.cancel();
            // Hold up the response until the job has stopped on its own.
            done.recv_timeout(Duration::from_secs(5)).expect("cancelling closes the request");
        });
        let base = services();
        let mut stopped = config(&base);
        stopped.notes.base_url = stalled;
        assert!(write_up_with(&stopped, &mut meeting, &mut |_| {}, &cancel).unwrap_err().is::<Cancelled>());
        held.send(()).unwrap();
        service.join().unwrap();

        meeting.reload().unwrap();
        assert!(meeting.meta.write_up_stopped && meeting.meta.failed.is_none());
        assert_eq!(meeting.meta.status, Status::Transcribed);
        assert!(!should_resume(&meeting), "the stopped job waits for the user, even after reopening Runola");
        assert_eq!(std::fs::read(meeting.mic_track()).unwrap(), captured);

        let mut steps = Vec::new();
        write_up(&config(&base), &mut meeting, &mut |step| steps.push(step)).unwrap();
        assert_eq!(meeting.meta.status, Status::Enhanced);
        assert!(!meeting.meta.write_up_stopped);
        assert_eq!(kinds(&steps), ["writing"], "the kept transcript wasn't redone");
    }

    #[test]
    fn stopping_a_soniox_create_waits_for_the_id_and_deletes_everything_created() {
        use std::time::Duration;
        for stop_at_transcription in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let library = Library::open(tmp.path()).unwrap();
            let mut meeting = recorded_meeting(&library);
            let cancel = Cancel::default();
            let stop = cancel.clone();
            let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
            let base = format!("http://{}/v1", server.server_addr());
            let server = std::thread::spawn(move || {
                let next = || {
                    let mut request = server.recv_timeout(Duration::from_secs(120)).unwrap().unwrap();
                    std::io::copy(request.as_reader(), &mut std::io::sink()).unwrap();
                    request
                };
                let upload = next();
                assert_eq!((upload.method(), upload.url()), (&tiny_http::Method::Post, "/v1/files"));
                if !stop_at_transcription {
                    stop.cancel();
                    std::thread::sleep(Duration::from_millis(50));
                }
                upload.respond(tiny_http::Response::from_string(r#"{"id":"file"}"#).with_status_code(201)).unwrap();
                if stop_at_transcription {
                    let create = next();
                    assert_eq!((create.method(), create.url()), (&tiny_http::Method::Post, "/v1/transcriptions"));
                    stop.cancel();
                    std::thread::sleep(Duration::from_millis(50));
                    create.respond(tiny_http::Response::from_string(r#"{"id":"job"}"#).with_status_code(201)).unwrap();
                    let delete = server.recv_timeout(Duration::from_secs(3)).unwrap().expect("the job must be deleted");
                    assert_eq!((delete.method(), delete.url()), (&tiny_http::Method::Delete, "/v1/transcriptions/job"));
                    delete.respond(tiny_http::Response::empty(204)).unwrap();
                }
                let delete = server.recv_timeout(Duration::from_secs(3)).unwrap().expect("the file must be deleted");
                assert_eq!((delete.method(), delete.url()), (&tiny_http::Method::Delete, "/v1/files/file"));
                delete.respond(tiny_http::Response::empty(204)).unwrap();
            });
            let error = write_up_with(&config(&base), &mut meeting, &mut |_| {}, &cancel).unwrap_err();
            server.join().unwrap();
            assert!(error.is::<Cancelled>(), "{error:#}");
            assert!(meeting.meta.write_up_stopped && meeting.meta.failed.is_none());
        }
    }
}
