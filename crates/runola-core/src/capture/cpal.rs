//! Capture through cpal, which is Core Audio on macOS: the microphone as an ordinary input,
//! and system audio by opening the default *output* as an input, which cpal turns into a
//! loopback recording (macOS 14.6 or later).
//!
//! Devices deliver whatever rate, channel count and sample type they like; everything is
//! brought to mono 48 kHz before it leaves this file.

use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, SupportedStreamConfig};

use super::{Backend, Event, Microphone, Track};
use crate::audio::{Resampler, SAMPLE_RATE};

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

pub(super) fn start(events: Sender<Event>, microphone: Option<&str>) -> Result<Box<dyn Backend>> {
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
                    let _ = events.send(Event::Problem(format!("{what} is not being recorded: {e:#}")));
                }
            }
            let _ = ready_tx.send(outcome);
            // Hold the streams until told to stop.
            let _ = stopped.recv();
            drop((mic, system));
        })
        .context("starting the capture thread")?;
    ready_rx.recv().map_err(|_| anyhow!("the capture thread ended before it was ready"))??;
    Ok(Box::new(Streams { stop, thread }))
}

fn open_microphone(host: &cpal::Host, wanted: Option<&str>, events: &Sender<Event>) -> Result<cpal::Stream> {
    let chosen = wanted.and_then(|id| {
        host.input_devices().ok()?.find(|device| device.id().is_ok_and(|found| found.to_string() == id))
    });
    if wanted.is_some() && chosen.is_none() {
        let _ = events
            .send(Event::Problem("The chosen microphone isn't connected, so the default one is being used".into()));
    }
    let device = chosen.or_else(|| host.default_input_device()).context("no microphone was found")?;
    let config = device.default_input_config().context("asking the microphone for its format")?;
    listen(&device, config, Track::Mic, events.clone())
}

/// Opens the default output as an input. Where the system supports it, that records what the
/// output plays.
fn open_system(host: &cpal::Host, events: &Sender<Event>) -> Result<cpal::Stream> {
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
    listen(&device, config, Track::System, events.clone())
        .context("this needs macOS 14.6 or later, and permission to record system audio")
}

fn listen(
    device: &cpal::Device,
    config: SupportedStreamConfig,
    track: Track,
    events: Sender<Event>,
) -> Result<cpal::Stream> {
    let stream = match config.sample_format() {
        SampleFormat::F32 => build::<f32>(device, &config, track, events),
        SampleFormat::I16 => build::<i16>(device, &config, track, events),
        SampleFormat::I32 => build::<i32>(device, &config, track, events),
        SampleFormat::U16 => build::<u16>(device, &config, track, events),
        other => bail!("{} delivers {other:?} samples, which Runola can't read", name_of(device)),
    }?;
    stream.play().with_context(|| format!("starting {}", name_of(device)))?;
    Ok(stream)
}

fn build<T>(
    device: &cpal::Device,
    config: &SupportedStreamConfig,
    track: Track,
    events: Sender<Event>,
) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let what = match track {
        Track::Mic => "The microphone",
        Track::System => "System audio",
    };
    let mut feed = Feed {
        channels: config.channels().max(1) as usize,
        resampler: Resampler::new(config.sample_rate(), SAMPLE_RATE),
        track,
        events: events.clone(),
    };
    let on_audio =
        move |data: &[T], _: &cpal::InputCallbackInfo| feed.push(data.iter().map(|sample| f32::from_sample(*sample)));
    let on_error = move |e: cpal::Error| {
        let _ = events.send(Event::Problem(format!("{what} is not being recorded: {e}")));
    };
    device
        .build_input_stream(config.config(), on_audio, on_error, None)
        .with_context(|| format!("opening {}", name_of(device)))
}

/// Turns a device's frames into mono 48 kHz chunks.
struct Feed {
    channels: usize,
    resampler: Resampler,
    track: Track,
    events: Sender<Event>,
}

impl Feed {
    fn push(&mut self, mut interleaved: impl Iterator<Item = f32>) {
        let mut samples = Vec::new();
        // Every channel of a frame, averaged into one.
        while let Some(first) = interleaved.next() {
            let frame = first + interleaved.by_ref().take(self.channels - 1).sum::<f32>();
            self.resampler.push(frame / self.channels as f32, &mut samples);
        }
        // The receiver only goes away once recording has stopped.
        let _ = self.events.send(Event::Audio { track: self.track, at: Instant::now(), samples });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_frames_become_mono_at_the_recording_rate() {
        let (tx, rx) = mpsc::channel();
        let mut feed =
            Feed { channels: 2, resampler: Resampler::new(44_100, SAMPLE_RATE), track: Track::Mic, events: tx };
        // One second of stereo: left at 0.5, right silent.
        feed.push((0..44_100 * 2).map(|i| if i % 2 == 0 { 0.5 } else { 0.0 }));
        let Ok(Event::Audio { track, samples, .. }) = rx.try_recv() else { panic!("audio was sent") };
        assert_eq!(track, Track::Mic);
        assert!((47_990..=48_010).contains(&samples.len()), "44.1 kHz in, 48 kHz out: {}", samples.len());
        assert!(samples[100..].iter().all(|s| (s - 0.25).abs() < 1e-4), "the two channels are averaged");
    }
}
