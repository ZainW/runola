//! Capture through cpal, which is Core Audio on macOS: the microphone as an ordinary input,
//! and system audio from a tap on everything the Mac plays ([`tap`]). Elsewhere system audio
//! comes from opening the default *output* as an input, which cpal turns into a loopback
//! recording where it can.
//!
//! Devices deliver whatever rate, channel count and sample type they like; everything is
//! brought to mono 48 kHz before it leaves this file.
//!
//! The device's callback runs on a realtime thread, where allocating or taking a lock can make
//! the system drop audio. It only copies samples into a ring buffer made in advance; the
//! capture thread empties it every few milliseconds and does the rest.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, SupportedStreamConfig};

use super::{Backend, Events, Microphone, Track};
use crate::audio::{Resampler, SAMPLE_RATE};

/// How often the ring buffers are emptied.
const DRAIN_EVERY: Duration = Duration::from_millis(10);
/// How much audio a ring buffer holds, enough for the capture thread to fall well behind.
const BUFFERED: Duration = Duration::from_secs(2);
/// A tap delivers audio, silent or not, from the moment it starts. One that has delivered none
/// by now has been refused.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const TAP_STARTS_WITHIN: Duration = Duration::from_secs(5);
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const NO_SYSTEM_AUDIO: &str = "macOS isn't letting Runola hear system audio, so only your side is being recorded. Turn Runola on under System Settings → Privacy & Security → Screen & System Audio Recording, then quit and reopen Runola";

#[cfg(target_os = "macos")]
const DEVICE_APPEARS_WITHIN: Duration = Duration::from_secs(2);

#[cfg(target_os = "macos")]
#[path = "tap.rs"]
mod tap;

struct Streams {
    stop: Sender<()>,
    thread: JoinHandle<()>,
}

impl Backend for Streams {
    fn stop(self: Box<Self>) {
        // If the thread already ended there is nobody left to tell.
        let _ = self.stop.send(());
        let _ = self.thread.join();
    }
}

pub(super) fn microphones() -> Result<Vec<Microphone>> {
    let devices = cpal::default_host().input_devices().context("listing microphones")?;
    let mut found: Vec<Microphone> = devices
        .filter_map(|device| Some(Microphone { id: device.id().ok()?.to_string(), name: name_of(&device) }))
        .collect();
    found.sort_by_key(|microphone| microphone.name.to_lowercase());
    Ok(found)
}

fn name_of(device: &cpal::Device) -> String {
    device.description().map(|d| d.name().to_owned()).unwrap_or_else(|_| "Unnamed device".to_owned())
}

pub(super) fn start(events: Events, microphone: Option<&str>) -> Result<Box<dyn Backend>> {
    let microphone = microphone.map(str::to_owned);
    let (stop, stopped) = mpsc::channel::<()>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
    // The streams live and die on one thread: not every platform lets them cross threads.
    let thread = std::thread::Builder::new()
        .name("runola-capture".into())
        .spawn(move || {
            let host = cpal::default_host();
            let mic = open_microphone(&host, microphone.as_deref(), &events);
            let system = open_system(&host, &events);
            let outcome = match (&mic, &system) {
                (Err(mic), Err(system)) => {
                    Err(anyhow!("neither the microphone ({mic:#}) nor system audio ({system:#}) could be opened"))
                }
                _ => Ok(()),
            };
            // One of them failing is not the end: the other is still worth recording.
            for (failed, what) in [(mic.as_ref().err(), "The microphone"), (system.as_ref().err(), "System audio")] {
                if let (Some(e), Ok(())) = (failed, &outcome) {
                    events.problem(format!("{what} is not being recorded: {e:#}"));
                }
            }
            let _ = ready_tx.send(outcome);
            let mut drains: Vec<Drain> = Vec::new();
            let mut streams = Vec::new();
            for (stream, drain) in [mic, system].into_iter().flatten() {
                streams.push(stream);
                drains.push(drain);
            }
            #[cfg(target_os = "macos")]
            let mut refusal = Refusal::new(Instant::now());
            // Hold the streams until told to stop, passing their audio on as it comes.
            while let Err(RecvTimeoutError::Timeout) = stopped.recv_timeout(DRAIN_EVERY) {
                drains.iter_mut().for_each(Drain::drain);
                #[cfg(target_os = "macos")]
                if let Some(system) = drains.iter().find(|drain| drain.feed.track == Track::System) {
                    refusal.check(system.heard, Instant::now(), &events);
                }
            }
            drop(streams);
            drains.iter_mut().for_each(Drain::drain);
        })
        .context("starting the capture thread")?;
    ready_rx.recv().map_err(|_| anyhow!("the capture thread ended before it was ready"))??;
    Ok(Box::new(Streams { stop, thread }))
}

/// Notices system audio that never arrives. Without the permission, macOS runs the tap but
/// hands it nothing: no error, just a silent track. Saying so while the call is still on gives
/// the user a chance to fix it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct Refusal {
    started: Instant,
    said: bool,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
impl Refusal {
    fn new(started: Instant) -> Self {
        Refusal { started, said: false }
    }

    /// Says so once the tap is late, and takes it back if audio comes after all.
    fn check(&mut self, heard: bool, now: Instant, events: &Events) {
        if !self.said && !heard && now.saturating_duration_since(self.started) >= TAP_STARTS_WITHIN {
            self.said = true;
            events.problem(NO_SYSTEM_AUDIO.into());
        } else if self.said && heard {
            self.said = false;
            events.fixed(NO_SYSTEM_AUDIO.into());
        }
    }
}

/// A stream and whatever has to outlive it. Fields drop in order: the stream stops first.
struct Source {
    _stream: cpal::Stream,
    #[cfg(target_os = "macos")]
    _tap: Option<tap::SystemTap>,
}

impl From<cpal::Stream> for Source {
    fn from(stream: cpal::Stream) -> Self {
        Source {
            _stream: stream,
            #[cfg(target_os = "macos")]
            _tap: None,
        }
    }
}

fn open_microphone(host: &cpal::Host, wanted: Option<&str>, events: &Events) -> Result<(Source, Drain)> {
    let chosen = wanted.and_then(|id| {
        host.input_devices().ok()?.find(|device| device.id().is_ok_and(|found| found.to_string() == id))
    });
    if wanted.is_some() && chosen.is_none() {
        events.problem("The chosen microphone isn't connected, so the default one is being used".into());
    }
    let device = chosen.or_else(|| host.default_input_device()).context("no microphone was found")?;
    let config = device.default_input_config().context("asking the microphone for its format")?;
    let (stream, drain) = listen(&device, config, Track::Mic, events.clone())?;
    Ok((stream.into(), drain))
}

/// Records what every app plays, through a tap made for this recording.
#[cfg(target_os = "macos")]
fn open_system(host: &cpal::Host, events: &Events) -> Result<(Source, Drain)> {
    let tap = tap::SystemTap::new()?;
    let device = appeared(host, tap.uid())?;
    let config = device.default_input_config().context("asking the system audio tap for its format")?;
    let (stream, drain) = listen(&device, config, Track::System, events.clone())?;
    Ok((Source { _stream: stream, _tap: Some(tap) }, drain))
}

/// The device with this unique id. Core Audio lists a device it has just made a moment later,
/// longer on a busy or slow Mac.
#[cfg(target_os = "macos")]
fn appeared(host: &cpal::Host, uid: &str) -> Result<cpal::Device> {
    let deadline = Instant::now() + DEVICE_APPEARS_WITHIN;
    loop {
        let mut devices = host.devices().context("listing audio devices")?;
        if let Some(device) = devices.find(|device| device.id().is_ok_and(|id| id.id() == uid)) {
            return Ok(device);
        }
        if Instant::now() >= deadline {
            bail!("the device made to read system audio from didn't appear");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Opens the default output as an input. Where the system supports it, that records what the
/// output plays.
#[cfg(not(target_os = "macos"))]
fn open_system(host: &cpal::Host, events: &Events) -> Result<(Source, Drain)> {
    let device = host.default_output_device().context("no audio output was found")?;
    // Opening an output as an input only means "record what it plays" when the device has no
    // input of its own. A headset or audio interface that is both would hand over its
    // microphone instead, and you would be recorded twice, once as everyone else.
    if device.supported_input_configs().is_ok_and(|mut configs| configs.next().is_some()) {
        bail!(
            "{} is a microphone as well as an output, so what it plays can't be recorded; play the call through another output",
            name_of(&device)
        );
    }
    let config = device.default_output_config().context("asking the output for its format")?;
    let (stream, drain) = listen(&device, config, Track::System, events.clone())?;
    Ok((stream.into(), drain))
}

fn listen(
    device: &cpal::Device,
    config: SupportedStreamConfig,
    track: Track,
    events: Events,
) -> Result<(cpal::Stream, Drain)> {
    let (stream, drain) = match config.sample_format() {
        SampleFormat::F32 => build::<f32>(device, &config, track, events),
        SampleFormat::I16 => build::<i16>(device, &config, track, events),
        SampleFormat::I32 => build::<i32>(device, &config, track, events),
        SampleFormat::U16 => build::<u16>(device, &config, track, events),
        other => bail!("{} delivers {other:?} samples, which Runola can't read", name_of(device)),
    }?;
    stream.play().with_context(|| format!("starting {}", name_of(device)))?;
    Ok((stream, drain))
}

fn build<T>(
    device: &cpal::Device,
    config: &SupportedStreamConfig,
    track: Track,
    events: Events,
) -> Result<(cpal::Stream, Drain)>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let what = match track {
        Track::Mic => "The microphone",
        Track::System => "System audio",
    };
    let channels = config.channels().max(1) as usize;
    let feed =
        Feed { channels, resampler: Resampler::new(config.sample_rate(), SAMPLE_RATE), track, events: events.clone() };
    let capacity = (config.sample_rate() as f64 * BUFFERED.as_secs_f64()) as usize * channels;
    let (mut on_audio, drain) = ring::<T>(capacity, feed);
    let on_error = move |e: cpal::Error| {
        events.problem(format!("{what} is not being recorded: {e}"));
    };
    let stream = device
        .build_input_stream(
            config.config(),
            move |data: &[T], _: &cpal::InputCallbackInfo| on_audio(data),
            on_error,
            None,
        )
        .with_context(|| format!("opening {}", name_of(device)))?;
    Ok((stream, drain))
}

/// A ring buffer of `capacity` samples: the callback that fills it from the device's
/// realtime thread, and the [`Drain`] that empties it into `feed`. The callback never
/// allocates or blocks; when the buffer is full it drops what doesn't fit, whole frames only.
fn ring<T>(capacity: usize, feed: Feed) -> (impl FnMut(&[T]) + Send + 'static, Drain)
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(capacity);
    let overflowed = Arc::new(AtomicBool::new(false));
    let channels = feed.channels;
    let on_audio = {
        let overflowed = overflowed.clone();
        move |data: &[T]| {
            let fits = data.len().min(producer.slots() / channels * channels);
            if fits < data.len() {
                overflowed.store(true, Ordering::Relaxed);
            }
            if let Ok(chunk) = producer.write_chunk_uninit(fits) {
                chunk.fill_from_iter(data[..fits].iter().map(|sample| f32::from_sample(*sample)));
            }
        }
    };
    (on_audio, Drain { consumer, feed, overflowed, heard: false })
}

/// Takes what a device's callback left in its ring buffer and passes it on.
struct Drain {
    consumer: rtrb::Consumer<f32>,
    feed: Feed,
    overflowed: Arc<AtomicBool>,
    /// Whether the device has delivered anything at all, silence included.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    heard: bool,
}

impl Drain {
    fn drain(&mut self) {
        if self.overflowed.swap(false, Ordering::Relaxed) {
            // The gap is filled with silence when the next audio arrives late.
            log::warn!("capture fell behind its device and dropped some audio");
        }
        let Ok(chunk) = self.consumer.read_chunk(self.consumer.slots()) else { return };
        self.heard |= !chunk.is_empty();
        let (first, second) = chunk.as_slices();
        self.feed.push(first.iter().chain(second).copied());
        chunk.commit_all();
    }
}

/// Turns a device's frames into mono 48 kHz chunks.
struct Feed {
    channels: usize,
    resampler: Resampler,
    track: Track,
    events: Events,
}

impl Feed {
    fn push(&mut self, mut interleaved: impl Iterator<Item = f32>) {
        let mut samples = self.events.buffer(self.track);
        // Every channel of a frame, averaged into one.
        while let Some(first) = interleaved.next() {
            let frame = first + interleaved.by_ref().take(self.channels - 1).sum::<f32>();
            self.resampler.push(frame / self.channels as f32, &mut samples);
        }
        if samples.is_empty() {
            return;
        }
        self.events.audio(self.track, Instant::now(), samples);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a backend has said so far, problems and fixes in order.
    fn notes(inbox: &super::super::Inbox) -> Vec<String> {
        inbox
            .notes
            .try_iter()
            .map(|note| match note {
                super::super::Note::Problem(problem) => format!("problem: {problem}"),
                super::super::Note::Fixed(problem) => format!("fixed: {problem}"),
            })
            .collect()
    }

    #[test]
    fn system_audio_that_never_arrives_is_said_to_be_refused_until_it_comes() {
        let (events, inbox) = super::super::handoff(16);
        let started = Instant::now();
        let mut refusal = Refusal::new(started);
        let at = |secs: f64| started + Duration::from_secs_f64(secs);
        refusal.check(false, at(4.9), &events);
        assert!(notes(&inbox).is_empty(), "a tap has a few seconds to start");
        refusal.check(false, at(5.0), &events);
        refusal.check(false, at(30.0), &events);
        assert_eq!(notes(&inbox), [format!("problem: {NO_SYSTEM_AUDIO}")], "said once");
        refusal.check(true, at(31.0), &events);
        refusal.check(true, at(32.0), &events);
        assert_eq!(notes(&inbox), [format!("fixed: {NO_SYSTEM_AUDIO}")], "and taken back once audio comes");
    }

    #[test]
    fn a_tap_that_delivers_from_the_start_is_never_said_to_be_refused() {
        let (events, inbox) = super::super::handoff(16);
        let started = Instant::now();
        let mut refusal = Refusal::new(started);
        for secs in [0.1, 5.0, 60.0] {
            refusal.check(true, started + Duration::from_secs_f64(secs), &events);
        }
        assert!(notes(&inbox).is_empty());
    }

    /// System audio on the Mac comes from a tap on everything played, not from the default
    /// output: tapping the output records nothing through a Bluetooth headset, which is a
    /// microphone as well as an output, or once a call moves to another output. Runs in CI.
    /// There macOS hands the tap no audio, as it does any process not allowed system audio,
    /// so this proves the tap is made, found, opened and taken down, not what it hears.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_system_audio_tap_is_made_opened_and_taken_down() {
        let host = cpal::default_host();
        let listed = |uid: &str| host.devices().unwrap().any(|device| device.id().is_ok_and(|id| id.id() == uid));
        let (events, _inbox) = super::super::handoff(1024);
        let (source, mut drain) = open_system(&host, &events).expect("system audio opens");
        let uid = source._tap.as_ref().expect("system audio comes from a tap").uid().to_owned();
        assert!(listed(&uid), "the tap's device is there while recording");
        std::thread::sleep(Duration::from_millis(500));
        drain.drain();
        drop(source);
        // Core Audio updates the device list a moment later.
        let gone = (0..40).any(|_| {
            std::thread::sleep(Duration::from_millis(50));
            !listed(&uid)
        });
        assert!(gone, "and gone afterwards");
        // A second recording makes its own.
        let (again, _) = open_system(&host, &events).expect("system audio opens again");
        assert_ne!(again._tap.as_ref().unwrap().uid(), uid);
    }

    /// The whole of recording on a Mac, as a meeting would: another app plays a tone and the
    /// system audio track hears it. Run it from Terminal on the Mac, which needs permission for
    /// the microphone and System Audio Recording (over ssh macOS hands the tap nothing). It plays
    /// a quiet tone out loud for three seconds:
    ///
    ///     cargo test -p runola-core --no-default-features --lib -- --ignored --nocapture the_mac_records_what_another_app_plays
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "plays a tone out loud and needs the System Audio Recording permission; run it from Terminal on a Mac"]
    fn the_mac_records_what_another_app_plays() {
        let dir = tempfile::tempdir().unwrap();
        let tone = dir.path().join("tone.wav");
        write_tone(&tone, Duration::from_secs(4));
        let capture = super::super::Capture::start(dir.path(), None).unwrap();
        // Another process: Runola leaves what it plays itself out of the recording.
        let mut player = std::process::Command::new("afplay").arg(&tone).spawn().expect("afplay runs");
        std::thread::sleep(Duration::from_secs(3));
        let recording = capture.stop().unwrap();
        let _ = player.kill();
        let _ = player.wait();
        println!("system peak {:.4}, problems: {:?}", recording.system.peak, recording.problems);
        assert!(!recording.problems.iter().any(|p| p == NO_SYSTEM_AUDIO), "macOS let Runola hear system audio");
        assert!(recording.system.has_audio(), "the system audio track heard the tone: {recording:?}");
    }

    /// A 440 Hz tone at a fifth of full scale, as 16-bit mono WAV.
    #[cfg(target_os = "macos")]
    fn write_tone(path: &std::path::Path, length: Duration) {
        let rate = 48_000u32;
        let samples: Vec<i16> = (0..(rate as f64 * length.as_secs_f64()) as u32)
            .map(|i| ((i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.2 * i16::MAX as f32) as i16)
            .collect();
        let data = (samples.len() * 2) as u32;
        let mut wav = Vec::with_capacity(44 + data as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        for field in [16u32.to_le_bytes(), [1, 0, 1, 0], rate.to_le_bytes(), (rate * 2).to_le_bytes(), [2, 0, 16, 0]] {
            wav.extend_from_slice(&field);
        }
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data.to_le_bytes());
        samples.iter().for_each(|sample| wav.extend_from_slice(&sample.to_le_bytes()));
        std::fs::write(path, wav).unwrap();
    }

    #[test]
    fn stereo_frames_become_mono_at_the_recording_rate() {
        let (tx, rx) = super::super::handoff(16);
        let mut feed =
            Feed { channels: 2, resampler: Resampler::new(44_100, SAMPLE_RATE), track: Track::Mic, events: tx };
        // One second of stereo: left at 0.5, right silent.
        feed.push((0..44_100 * 2).map(|i| if i % 2 == 0 { 0.5 } else { 0.0 }));
        let Ok(super::super::Chunk { track, samples, .. }) = rx.audio.try_recv() else { panic!("audio was sent") };
        assert_eq!(track, Track::Mic);
        assert!((47_990..=48_010).contains(&samples.len()), "44.1 kHz in, 48 kHz out: {}", samples.len());
        assert!(samples[100..].iter().all(|s| (s - 0.25).abs() < 1e-4), "the two channels are averaged");
    }

    #[test]
    fn the_ring_buffer_passes_whole_frames_on_and_drops_what_does_not_fit() {
        let (tx, rx) = super::super::handoff(16);
        let feed =
            Feed { channels: 2, resampler: Resampler::new(48_000, SAMPLE_RATE), track: Track::System, events: tx };
        let (mut on_audio, mut drain) = ring::<i16>(1001, feed);
        // Two callbacks' worth of stereo, as a device would deliver it: left loud, right silent.
        let callback: Vec<i16> = (0..400).map(|i| if i % 2 == 0 { i16::MAX / 2 } else { 0 }).collect();
        on_audio(&callback);
        on_audio(&callback);
        drain.drain();
        let Ok(super::super::Chunk { samples, .. }) = rx.audio.try_recv() else { panic!("audio was sent") };
        assert_eq!(samples.len(), 400, "two callbacks of 200 frames");
        assert!(samples[10..].iter().all(|s| (s - 0.25).abs() < 1e-3), "{:?}", &samples[..20]);

        // Three more don't fit in what is left: the third is cut to whole frames.
        for _ in 0..3 {
            on_audio(&callback);
        }
        assert!(drain.overflowed.load(Ordering::Relaxed));
        drain.drain();
        let Ok(super::super::Chunk { samples, .. }) = rx.audio.try_recv() else { panic!("audio was sent") };
        assert_eq!(samples.len(), 500, "1001 samples of room hold 500 frames");
        assert!(samples.iter().all(|s| (s - 0.25).abs() < 1e-3), "frames stay aligned");
        drain.drain();
        assert!(rx.audio.try_recv().is_err(), "nothing is sent for an empty buffer");
    }
}
