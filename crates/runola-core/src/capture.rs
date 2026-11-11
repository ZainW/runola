//! Recording a meeting as two tracks: the microphone, and everything the
//! computer plays. Keeping them apart is what tells you from everyone else.
//!
//! A platform backend delivers mono 48 kHz chunks; this module lines them up
//! against the clock and encodes them.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};

use crate::audio::{OggOpusWriter, SAMPLE_RATE};
use crate::store::{MIC_TRACK, SYSTEM_TRACK, TrackStats};

/// Plenty for speech, about 14 MB an hour per track.
const BITRATE: i32 = 32_000;
/// A track that falls this far behind the clock has a hole in it.
const GAP_SAMPLES: u64 = SAMPLE_RATE as u64 / 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Track {
    Mic,
    System,
}

/// A microphone that can be recorded from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Microphone {
    /// What settings remember it by. Stays the same across restarts.
    pub id: String,
    /// What people call it: "MacBook Pro Microphone", "AirPods Pro".
    pub name: String,
}

/// The microphones connected right now.
pub fn microphones() -> Result<Vec<Microphone>> {
    platform::microphones()
}

/// What a backend sends: audio as it arrives, or word that a track broke.
pub(crate) enum Event {
    Audio { track: Track, at: Instant, samples: Vec<f32> },
    Problem(String),
}

/// A running platform capture. Stopping it drops its `Sender`s.
pub(crate) trait Backend: Send {
    fn stop(self: Box<Self>);
}

#[derive(Debug, Clone)]
pub struct Recording {
    pub duration: Duration,
    pub mic: TrackStats,
    pub system: TrackStats,
    /// Things that went wrong without ending the recording, such as a track
    /// that could not be opened.
    pub problems: Vec<String>,
}

/// Current input level per track, 0 to 1, for drawing meters.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Levels {
    pub mic: f32,
    pub system: f32,
}

#[derive(Default)]
struct Meters {
    mic: AtomicU32,
    system: AtomicU32,
}

pub struct Capture {
    backend: Box<dyn Backend>,
    writer: JoinHandle<Result<Recording>>,
    meters: Arc<Meters>,
    /// What has gone wrong so far without ending the recording.
    problems: Arc<Mutex<Vec<String>>>,
    started: Instant,
}

impl Capture {
    /// Starts recording `mic.ogg` and `system.ogg` into `dir`, from the microphone with id
    /// `microphone`, or from the system's default one. A chosen microphone that is not
    /// connected falls back to the default, and says so in the recording's problems.
    pub fn start(dir: &Path, microphone: Option<&str>) -> Result<Self> {
        let open = |name: &str| -> Result<TrackWriter<BufWriter<File>>> {
            let path = dir.join(name);
            let file = File::create(&path).with_context(|| format!("creating {}", path.display()))?;
            TrackWriter::new(BufWriter::new(file))
        };
        let (mic, system) = (open(MIC_TRACK)?, open(SYSTEM_TRACK)?);
        let (tx, rx) = mpsc::channel();
        let started = Instant::now();
        let backend = platform::start(tx, microphone)?;
        let meters = Arc::new(Meters::default());
        let problems = Arc::new(Mutex::new(Vec::new()));
        let writer = {
            let (meters, problems) = (meters.clone(), problems.clone());
            std::thread::Builder::new()
                .name("runola-encoder".into())
                .spawn(move || write_tracks(rx, mic, system, started, &meters, &problems))
                .context("starting the encoder thread")?
        };
        Ok(Self { backend, writer, meters, problems, started })
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    /// What has gone wrong so far without ending the recording, such as a microphone that
    /// isn't there. Worth showing while there is still time to do something about it.
    pub fn problems(&self) -> Vec<String> {
        self.problems.lock().map(|problems| problems.clone()).unwrap_or_default()
    }

    pub fn levels(&self) -> Levels {
        let read = |meter: &AtomicU32| f32::from_bits(meter.load(Ordering::Relaxed));
        Levels { mic: read(&self.meters.mic), system: read(&self.meters.system) }
    }

    /// Stops capturing and finishes both files.
    pub fn stop(self) -> Result<Recording> {
        self.backend.stop();
        self.writer.join().map_err(|_| anyhow!("the encoder thread panicked"))?
    }
}

/// Works out what an interrupted recording holds, from the audio files themselves.
///
/// A crash or power cut leaves the tracks on disk (they are flushed every second) but
/// nothing recorded about them. A track that is missing or unreadable counts as silent.
pub fn recover(dir: &Path) -> Result<Recording> {
    let read = |name: &str| crate::audio::read_ogg_opus(&dir.join(name));
    let (mic, system) = (read(MIC_TRACK), read(SYSTEM_TRACK));
    let mut problems = Vec::new();
    let mut measure = |track: Result<Vec<f32>>, what: &str| match track {
        Ok(samples) => {
            (samples.len(), TrackStats { peak: samples.iter().fold(0.0f32, |max, s| max.max(s.abs())).min(1.0) })
        }
        Err(e) => {
            problems.push(format!("{what} could not be read: {e:#}"));
            (0, TrackStats::default())
        }
    };
    let (mic_len, mic) = measure(mic, "The microphone track");
    let (system_len, system) = measure(system, "The system audio track");
    let duration = Duration::from_secs_f64(mic_len.max(system_len) as f64 / SAMPLE_RATE as f64);
    Ok(Recording { duration, mic, system, problems })
}

fn write_tracks<W: Write>(
    events: Receiver<Event>,
    mut mic: TrackWriter<W>,
    mut system: TrackWriter<W>,
    started: Instant,
    meters: &Meters,
    problems: &Mutex<Vec<String>>,
) -> Result<Recording> {
    // Ends when the backend stops and drops its senders.
    for event in events {
        match event {
            Event::Audio { track, at, samples } => {
                let (writer, meter) = match track {
                    Track::Mic => (&mut mic, &meters.mic),
                    Track::System => (&mut system, &meters.system),
                };
                let level = writer.write(at.saturating_duration_since(started), &samples)?;
                meter.store(level.to_bits(), Ordering::Relaxed);
            }
            Event::Problem(problem) => {
                // A stream that cannot connect keeps retrying and reporting the same thing.
                let mut known = problems.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if !known.contains(&problem) {
                    known.push(problem);
                }
            }
        }
    }
    let duration = started.elapsed();
    // A device clock can run a little ahead of ours; the longest track wins.
    let end = position(duration).max(mic.ogg.samples()).max(system.ogg.samples());
    let problems = problems.lock().map(|problems| problems.clone()).unwrap_or_default();
    Ok(Recording { duration, mic: mic.finish(end)?, system: system.finish(end)?, problems })
}

/// Encodes one track, keeping its timeline locked to the wall clock.
///
/// Audio does not arrive continuously: a monitor stream can go quiet while
/// nothing plays, and devices come and go. Whenever a chunk arrives later
/// than the audio written so far accounts for, the hole is filled with
/// silence, so a timestamp means the same moment on both tracks.
struct TrackWriter<W: Write> {
    ogg: OggOpusWriter<W>,
    peak: f32,
    level: f32,
}

impl<W: Write> TrackWriter<W> {
    fn new(out: W) -> Result<Self> {
        Ok(Self { ogg: OggOpusWriter::new(out, BITRATE)?, peak: 0.0, level: 0.0 })
    }

    /// Writes a chunk that finished arriving `at` after the recording began.
    /// Returns the meter level after it.
    fn write(&mut self, at: Duration, samples: &[f32]) -> Result<f32> {
        let chunk_start = position(at).saturating_sub(samples.len() as u64);
        let written = self.ogg.samples();
        if chunk_start > written + GAP_SAMPLES {
            self.ogg.push_silence(chunk_start - written)?;
        }
        self.ogg.push(samples)?;

        let loudest = samples.iter().fold(0.0f32, |max, s| max.max(s.abs())).min(1.0);
        self.peak = self.peak.max(loudest);
        // Fast attack, slow release, so a meter is readable.
        self.level = loudest.max(self.level * 0.8);
        Ok(self.level)
    }

    /// Pads the track with silence up to sample `end` and closes the file.
    fn finish(mut self, end: u64) -> Result<TrackStats> {
        if end > self.ogg.samples() {
            self.ogg.push_silence(end - self.ogg.samples())?;
        }
        self.ogg.finish()?;
        Ok(TrackStats { peak: self.peak })
    }
}

fn position(at: Duration) -> u64 {
    (at.as_secs_f64() * SAMPLE_RATE as f64) as u64
}

#[cfg(all(target_os = "linux", not(feature = "cpal-backend")))]
#[path = "capture/pipewire.rs"]
mod platform;

#[cfg(any(not(target_os = "linux"), feature = "cpal-backend"))]
#[path = "capture/cpal.rs"]
mod platform;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::decode_ogg_opus;
    use std::io::Cursor;

    const SECOND: usize = SAMPLE_RATE as usize;

    /// A sink the test can read back after the writer is done with it.
    #[derive(Clone, Default)]
    struct Shared(Arc<Mutex<Vec<u8>>>);

    impl Write for Shared {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Shared {
        fn decode(&self) -> Vec<f32> {
            decode_ogg_opus(Cursor::new(self.0.lock().unwrap().clone())).unwrap()
        }
    }

    fn loud(samples: usize) -> Vec<f32> {
        (0..samples).map(|i| if i % 96 < 48 { 0.5 } else { -0.5 }).collect()
    }

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    fn secs(s: f64) -> Duration {
        Duration::from_secs_f64(s)
    }

    #[test]
    fn steady_audio_is_written_back_to_back() {
        let out = Shared::default();
        let mut track = TrackWriter::new(out.clone()).unwrap();
        // 21 ms chunks arriving on time, with scheduling jitter under the gap threshold.
        for i in 1..=100u64 {
            let jitter = if i % 7 == 0 { 0.03 } else { 0.0 };
            track.write(secs(i as f64 * 1024.0 / 48_000.0 + jitter), &loud(1024)).unwrap();
        }
        let stats = track.finish(102_400).unwrap();
        assert_eq!(out.decode().len(), 102_400, "no silence was inserted");
        assert!(stats.has_audio());
    }

    #[test]
    fn a_stall_becomes_silence_of_the_same_length() {
        let out = Shared::default();
        let mut track = TrackWriter::new(out.clone()).unwrap();
        track.write(secs(1.0), &loud(SECOND)).unwrap();
        // Nothing arrives for two seconds, then another second of audio.
        track.write(secs(4.0), &loud(SECOND)).unwrap();
        track.finish(4 * SECOND as u64).unwrap();

        let audio = out.decode();
        assert_eq!(audio.len(), 4 * SECOND);
        assert!(rms(&audio[SECOND / 2..SECOND]) > 0.2, "first second is audio");
        assert!(rms(&audio[SECOND * 3 / 2..SECOND * 5 / 2]) < 0.01, "the hole is silent");
        assert!(rms(&audio[SECOND * 7 / 2..]) > 0.2, "audio resumes at the right time");
    }

    #[test]
    fn a_track_that_starts_late_and_stops_early_spans_the_whole_recording() {
        let out = Shared::default();
        let mut track = TrackWriter::new(out.clone()).unwrap();
        track.write(secs(3.0), &loud(SECOND)).unwrap();
        track.finish(5 * SECOND as u64).unwrap();

        let audio = out.decode();
        assert_eq!(audio.len(), 5 * SECOND);
        assert!(rms(&audio[..SECOND * 3 / 2]) < 0.01);
        assert!(rms(&audio[SECOND * 9 / 4..SECOND * 11 / 4]) > 0.2);
        assert!(rms(&audio[SECOND * 7 / 2..]) < 0.01);
    }

    #[test]
    fn an_interrupted_recording_is_measured_from_its_files() {
        let dir = tempfile::tempdir().unwrap();
        let mut mic = TrackWriter::new(File::create(dir.path().join(MIC_TRACK)).unwrap()).unwrap();
        mic.write(secs(2.0), &loud(2 * SECOND)).unwrap();
        // Dropped without finishing, as a crash would leave it. No system track at all.
        mic.ogg.push_silence(SECOND as u64).unwrap();
        drop(mic);

        let recording = recover(dir.path()).unwrap();
        assert!(recording.mic.has_audio());
        assert!(!recording.system.has_audio());
        assert!(recording.duration >= secs(1.9), "{:?}", recording.duration);
        assert_eq!(recording.problems.len(), 1, "{:?}", recording.problems);
    }

    #[test]
    fn both_tracks_come_out_the_same_length_even_if_one_never_spoke() {
        let (mic_out, system_out) = (Shared::default(), Shared::default());
        let (tx, rx) = mpsc::channel();
        let started = Instant::now() - secs(1.0);
        tx.send(Event::Audio { track: Track::Mic, at: started + secs(0.5), samples: loud(SECOND / 2) }).unwrap();
        tx.send(Event::Problem("system audio is unavailable".into())).unwrap();
        drop(tx);

        let meters = Meters::default();
        let mic = TrackWriter::new(mic_out.clone()).unwrap();
        let system = TrackWriter::new(system_out.clone()).unwrap();
        let recording = write_tracks(rx, mic, system, started, &meters, &Mutex::default()).unwrap();

        assert_eq!(mic_out.decode().len(), system_out.decode().len());
        assert!(recording.mic.has_audio());
        assert!(!recording.system.has_audio());
        assert_eq!(recording.problems, ["system audio is unavailable"]);
        assert!(f32::from_bits(meters.mic.load(Ordering::Relaxed)) > 0.4);
    }
}
