//! Writing a meeting up: from audio on disk to a transcript to finished notes. Each step
//! saves its result, so a failure part-way can be picked up from where it stopped.

use anyhow::{Result, bail};

use crate::capture;
use crate::config::{Config, SttEngine};
use crate::store::{Meeting, Status};
use crate::stt::{self, Tracks};

/// What the pipeline is doing, for whoever is watching.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Transcribing,
    Writing,
}

/// Takes a meeting as far as finished notes, skipping what is already done.
pub fn write_up(config: &Config, meeting: &mut Meeting, on_step: &mut dyn FnMut(Step)) -> Result<()> {
    if meeting.meta.status == Status::Recording {
        // The recording was cut short. Measure what made it to disk and carry on.
        let recording = capture::recover(meeting.dir())?;
        meeting.meta.duration_ms = recording.duration.as_millis() as u64;
        meeting.meta.mic = recording.mic;
        meeting.meta.system = recording.system;
        meeting.meta.status = Status::Recorded;
        meeting.save()?;
    }
    if meeting.transcript()?.is_none() {
        on_step(Step::Transcribing);
        let (mic, system) = (meeting.mic_track(), meeting.system_track());
        let tracks = Tracks {
            mic: meeting.meta.mic.has_audio().then_some(mic.as_path()),
            system: meeting.meta.system.has_audio().then_some(system.as_path()),
        };
        let transcript = match config.stt.engine {
            SttEngine::Soniox => stt::transcribe(&config.soniox()?, &tracks)?,
            SttEngine::Local => bail!("The local engine isn't built yet. Choose Soniox in Settings."),
        };
        meeting.set_transcript(&transcript)?;
    }
    if meeting.enhanced()?.is_none() {
        on_step(Step::Writing);
        let writer = config.notes_writer()?;
        let notes = writer.enhance(meeting)?;
        meeting.set_enhanced(&notes, writer.model())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::OggOpusWriter;
    use crate::store::{Library, MIC_TRACK, SYSTEM_TRACK, TrackStats};
    use serde_json::json;
    use std::fs::File;

    /// One server playing both Soniox and the notes provider.
    fn services() -> String {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", server.server_addr());
        std::thread::spawn(move || {
            for mut request in server.incoming_requests() {
                let mut body = String::new();
                let _ = request.as_reader().read_to_string(&mut body);
                let line = format!("{} {}", request.method(), request.url());
                let (code, reply) = match line.as_str() {
                    "POST /v1/files" => (201, json!({"id": "f"})),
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
                        assert!(body.contains("Ship it."), "the notes model is given the transcript");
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

    #[test]
    fn a_failure_keeps_what_was_done_and_a_retry_picks_up_from_there() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut meeting = recorded_meeting(&library);
        let base = services();
        let mut no_notes_key = config(&base);
        no_notes_key.notes.api_key.clear();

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
}
