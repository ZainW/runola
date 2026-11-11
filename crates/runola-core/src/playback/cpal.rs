//! Playback through cpal (Core Audio on macOS). The device asks for audio at its own rate
//! and channel count; the mix is mono 48 kHz, so it is resampled and copied to every channel.

use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, SupportedStreamConfig};

use super::{Command, Mixer, Shared};
use crate::audio::{Resampler, SAMPLE_RATE};

pub(super) struct Handle {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl Handle {
    pub(super) fn send(&self, command: Command) {
        // If the thread already ended there is nobody left to tell.
        let _ = self.commands.send(command);
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.send(Command::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The mix on its way to the device: what has been resampled but not yet played.
struct Feeder {
    mixer: Mixer,
    resampler: Resampler,
    ready: VecDeque<f32>,
    scratch: Vec<f32>,
    /// The mixer has nothing more to give.
    drained: bool,
}

impl Feeder {
    /// The next sample at the device's rate, or `None` once the recording is over.
    fn next(&mut self, shared: &Shared) -> Option<f32> {
        while self.ready.is_empty() && !self.drained {
            self.scratch.resize(2048, 0.0);
            let heard = self.mixer.read(&mut self.scratch);
            shared.position.fetch_add(heard as u64, Ordering::Relaxed);
            self.drained = heard < self.scratch.len();
            let mut resampled = Vec::with_capacity(heard * 2);
            for sample in &self.scratch[..heard] {
                self.resampler.push(*sample, &mut resampled);
            }
            self.ready.extend(resampled);
        }
        self.ready.pop_front()
    }
}

pub(super) fn start(mixer: Mixer, shared: Arc<Shared>) -> Result<Handle> {
    let (commands, inbox) = mpsc::channel::<Command>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
    // The stream lives and dies on one thread: not every platform lets it cross threads.
    let thread = std::thread::Builder::new()
        .name("runola-playback".into())
        .spawn(move || {
            let opened = open(mixer, shared.clone());
            let (stream, feeder) = match opened {
                Ok(opened) => {
                    let _ = ready_tx.send(Ok(()));
                    opened
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            for command in inbox {
                match command {
                    Command::Play => {
                        shared.playing.store(true, Ordering::Relaxed);
                        let _ = stream.play();
                    }
                    Command::Pause => {
                        shared.playing.store(false, Ordering::Relaxed);
                        let _ = stream.pause();
                    }
                    Command::Seek(sample) => {
                        let mut feeder = feeder.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        // A track that cannot seek falls silent rather than playing the wrong moment.
                        let _ = feeder.mixer.seek(sample);
                        feeder.ready.clear();
                        feeder.drained = false;
                        shared.position.store(sample, Ordering::Relaxed);
                    }
                    Command::Quit => break,
                }
            }
        })
        .context("starting the playback thread")?;
    ready_rx.recv().map_err(|_| anyhow!("the playback thread ended before it was ready"))??;
    Ok(Handle { commands, thread: Some(thread) })
}

fn open(mixer: Mixer, shared: Arc<Shared>) -> Result<(cpal::Stream, Arc<Mutex<Feeder>>)> {
    let device = cpal::default_host().default_output_device().context("no audio output was found")?;
    let config = device.default_output_config().context("asking the output for its format")?;
    let feeder = Arc::new(Mutex::new(Feeder {
        mixer,
        resampler: Resampler::new(SAMPLE_RATE, config.sample_rate()),
        ready: VecDeque::new(),
        scratch: Vec::new(),
        drained: false,
    }));
    let stream = match config.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, &config, feeder.clone(), shared),
        SampleFormat::I16 => build::<i16>(&device, &config, feeder.clone(), shared),
        SampleFormat::I32 => build::<i32>(&device, &config, feeder.clone(), shared),
        SampleFormat::U16 => build::<u16>(&device, &config, feeder.clone(), shared),
        other => bail!("the output wants {other:?} samples, which Runola can't write"),
    }?;
    // It starts paused.
    let _ = stream.pause();
    Ok((stream, feeder))
}

fn build<T>(
    device: &cpal::Device,
    config: &SupportedStreamConfig,
    feeder: Arc<Mutex<Feeder>>,
    shared: Arc<Shared>,
) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels().max(1) as usize;
    let on_audio = move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
        let playing = shared.playing.load(Ordering::Relaxed);
        let mut feeder = feeder.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        for frame in out.chunks_mut(channels) {
            let sample = if playing { feeder.next(&shared) } else { None };
            if playing && sample.is_none() {
                // The recording is over.
                shared.playing.store(false, Ordering::Relaxed);
                shared.ended.store(true, Ordering::Relaxed);
            }
            frame.fill(T::from_sample(sample.unwrap_or(0.0)));
        }
    };
    device.build_output_stream(config.config(), on_audio, |_: cpal::Error| {}, None).context("opening the audio output")
}
