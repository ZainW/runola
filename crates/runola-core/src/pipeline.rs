//! Writing a meeting up: from audio on disk to a transcript to finished notes. Each step
//! saves its result, so a failure part-way can be picked up from where it stopped.

use anyhow::{Result, bail};

use crate::capture;
use crate::config::{Config, SttEngine};
use crate::store::{Failure, Meeting, Status};
use crate::stt::{self, Partials, Tracks};

/// What the pipeline is doing, for whoever is watching.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Fetching the local engine's models, the first time it is used. Percent done.
    Downloading(u8),
    Transcribing,
    Writing,
}

/// Takes a meeting as far as finished notes, skipping what is already done. Only one Runola
/// works on a meeting at a time: this fails at once, with [`Busy`](crate::store::Busy), if another has it.
///
/// A failure is saved with the meeting, so whoever opens it next knows why it has no notes
/// and whether trying again by itself could help ([`should_resume`]).
pub fn write_up(config: &Config, meeting: &mut Meeting, on_step: &mut dyn FnMut(Step)) -> Result<()> {
    let _claim = meeting.claim()?;
    // Read again now that it is ours: whoever had it may have moved it on.
    meeting.reload()?;
    if meeting.meta.failed.is_some() {
        meeting.modify(|meta| meta.failed = None)?;
    }
    let outcome = write_up_claimed(config, meeting, on_step);
    if let Err(e) = &outcome {
        let failure = Failure { reason: format!("{e:#}"), lasting: lasting(e) };
        if let Err(saving) = meeting.modify(|meta| meta.failed = Some(failure)) {
            log::warn!("couldn't save why \"{}\" wasn't written up: {saving:#}", meeting.meta.title);
        }
    }
    outcome
}

fn write_up_claimed(config: &Config, meeting: &mut Meeting, on_step: &mut dyn FnMut(Step)) -> Result<()> {
    if meeting.meta.status == Status::Recording {
        // The recording was cut short. Measure what made it to disk and carry on.
        let recording = capture::recover(meeting.dir())?;
        meeting.modify(|meta| {
            meta.duration_ms = recording.duration.as_millis() as u64;
            meta.mic = recording.mic;
            meta.system = recording.system;
            meta.problems.extend(recording.problems);
            meta.status = Status::Recorded;
        })?;
    }
    if meeting.transcript()?.is_none() {
        let transcript = transcribe(config, meeting, on_step)?;
        meeting.set_transcript(&transcript)?;
    }
    if meeting.enhanced()?.is_none() {
        notes(config, meeting, on_step)?;
    }
    Ok(())
}

/// Whether trying the same thing again can't help until something changes: a missing or
/// refused key, audio Soniox can't read. Not being able to reach a service passes by itself.
pub fn lasting(error: &anyhow::Error) -> bool {
    let unreachable = error.downcast_ref::<stt::soniox::Unreachable>().is_some()
        || error.downcast_ref::<crate::notes::Unavailable>().is_some();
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
    unfinished && !meta.failed.as_ref().is_some_and(|f| f.lasting) && !meeting.claimed_elsewhere()
}

/// Writes the finished notes, from the transcript with its speakers as they are named now.
/// Notes already there are replaced only once the new ones have arrived.
pub fn write_notes(config: &Config, meeting: &mut Meeting, on_step: &mut dyn FnMut(Step)) -> Result<()> {
    let _claim = meeting.claim()?;
    meeting.reload()?;
    notes(config, meeting, on_step)
}

/// Transcribes a meeting and saves the transcript, replacing any it had.
pub fn transcribe_and_save(config: &Config, meeting: &mut Meeting, on_step: &mut dyn FnMut(Step)) -> Result<()> {
    let _claim = meeting.claim()?;
    meeting.reload()?;
    if meeting.meta.status == Status::Recording {
        bail!("\"{}\" is still recording, or its recording was interrupted; write it up instead", meeting.meta.title);
    }
    let transcript = transcribe(config, meeting, on_step)?;
    meeting.set_transcript(&transcript)
}

fn notes(config: &Config, meeting: &mut Meeting, on_step: &mut dyn FnMut(Step)) -> Result<()> {
    on_step(Step::Writing);
    let writer = config.notes_writer()?;
    let notes = writer.enhance(meeting)?;
    meeting.set_enhanced(&notes, writer.model())
}

/// Transcribes a recorded meeting with the engine the settings choose, leaving out a track
/// that stayed silent. Only each track's own transcript is saved, as it is done, for a retry
/// to pick up; the merged one is the caller's to save.
pub fn transcribe(config: &Config, meeting: &Meeting, on_step: &mut dyn FnMut(Step)) -> Result<stt::Transcript> {
    let (mic, system) = (meeting.mic_track(), meeting.system_track());
    let tracks = Tracks {
        mic: meeting.meta.mic.has_audio().then_some(mic.as_path()),
        system: meeting.meta.system.has_audio().then_some(system.as_path()),
    };
    match config.stt.engine {
        SttEngine::Soniox => {
            on_step(Step::Transcribing);
            stt::transcribe(&config.soniox()?, &tracks, meeting)
        }
        SttEngine::Local => transcribe_here(&tracks, meeting, on_step),
    }
}

/// Transcribes on this machine, fetching the models first if this is the first time.
#[cfg(feature = "local")]
fn transcribe_here(
    tracks: &Tracks<'_>,
    partials: &dyn Partials,
    on_step: &mut dyn FnMut(Step),
) -> Result<stt::Transcript> {
    use stt::local::{Local, models};
    let mut last = None;
    let models = models::ensure(&models::dir()?, &mut |received, total| {
        let percent = (received * 100 / total.max(1)).min(100) as u8;
        if last != Some(percent) {
            last = Some(percent);
            on_step(Step::Downloading(percent));
        }
    })?;
    on_step(Step::Transcribing);
    stt::transcribe(&Local::new(models), tracks, partials)
}

#[cfg(not(feature = "local"))]
fn transcribe_here(_: &Tracks<'_>, _: &dyn Partials, _: &mut dyn FnMut(Step)) -> Result<stt::Transcript> {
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

    #[test]
    fn a_recorded_meeting_ends_up_with_a_transcript_and_notes() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut meeting = recorded_meeting(&library);
        let mut steps = Vec::new();

        write_up(&config(&services()), &mut meeting, &mut |step| steps.push(step)).unwrap();

        assert_eq!(steps, [Step::Transcribing, Step::Writing]);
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
            steps,
            [Step::Transcribing, Step::Writing],
            "the models were already there, so nothing was downloaded"
        );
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
        assert_eq!(steps, [Step::Writing], "transcription is not paid for twice");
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

        // Another Runola (the command line, say) is writing this one up.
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
}
