//! Playback through cpal (Core Audio on macOS). The device asks for audio at its own rate
//! and channel count; the mix is mono 48 kHz, so it is resampled and copied to every channel.
//! The speed is changed before resampling, so the device always gets its own rate.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, TryLockError};
use std::thread::JoinHandle;

use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, SupportedStreamConfig};

use super::{Command, Shared, Stretched};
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
    mixer: Stretched,
    resampler: Resampler,
    ready: VecDeque<f32>,
    scratch: Vec<f32>,
    /// The mixer has nothing more to give.
    drained: bool,
    /// Samples of the mix to one of the device's.
    ratio: f64,
    /// The seek the mix last made, which what it plays follows.
    made: u32,
}

impl Feeder {
    /// The next sample at the device's rate, or `None` once the recording is over.
    fn next(&mut self, speed: f64) -> Option<f32> {
        while self.ready.is_empty() && !self.drained {
            self.scratch.resize(1024, 0.0);
            let heard = self.mixer.read(&mut self.scratch, speed);
            self.drained = heard < self.scratch.len();
            let mut resampled = Vec::with_capacity(heard * 2);
            for sample in &self.scratch[..heard] {
                self.resampler.push(*sample, &mut resampled);
            }
            self.ready.extend(resampled);
        }
        self.ready.pop_front()
    }

    /// Where in the recording the device has got to: where the mix is, less what is resampled
    /// and waiting.
    fn position(&self, speed: f64) -> f64 {
        self.mixer.position() - self.ready.len() as f64 * self.ratio * speed
    }
}

pub(super) fn start(mixer: Stretched, shared: Arc<Shared>) -> Result<Handle> {
    let (commands, inbox) = mpsc::channel::<Command>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
    // The stream lives and dies on one thread: not every platform lets it cross threads.
    let thread = std::thread::Builder::new()
        .name("runola-playback".into())
        .spawn(move || {
            let opened = open(mixer, shared.clone());
            let (stream, feeder, loudest) = match opened {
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
                        report(&loudest);
                    }
                    // A seek with a newer one behind it is skipped: held arrow keys ask for many.
                    // Meanwhile the device plays silence rather than wait for the lock.
                    Command::Seek(sample, seek) if shared.is_latest(seek) => {
                        let mut feeder = feeder.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        // A track that cannot seek falls silent rather than playing the wrong moment.
                        let _ = feeder.mixer.seek(sample);
                        feeder.ready.clear();
                        feeder.drained = false;
                        feeder.made = seek;
                    }
                    Command::Seek(..) => {}
                    Command::Quit => break,
                }
            }
            report(&loudest);
        })
        .context("starting the playback thread")?;
    ready_rx.recv().map_err(|_| anyhow!("the playback thread ended before it was ready"))??;
    Ok(Handle { commands, thread: Some(thread) })
}

/// Says how loud what reached the output was since the last report, so silence that comes from
/// the recording can be told from silence after it.
fn report(loudest: &AtomicU32) {
    let peak = f32::from_bits(loudest.swap(0, Ordering::Relaxed));
    log::info!("played up to {:.1} dBFS", 20.0 * peak.max(1e-9).log10());
}

type Opened = (cpal::Stream, Arc<Mutex<Feeder>>, Arc<AtomicU32>);

fn open(mixer: Stretched, shared: Arc<Shared>) -> Result<Opened> {
    let device = cpal::default_host().default_output_device().context("no audio output was found")?;
    let config = device.default_output_config().context("asking the output for its format")?;
    let name = device.description().map(|d| d.name().to_owned()).unwrap_or_else(|_| "an unnamed device".into());
    log::info!(
        "playing through {name}: {} Hz, {} channels, {:?}",
        config.sample_rate(),
        config.channels(),
        config.sample_format()
    );
    let loudest = Arc::new(AtomicU32::new(0));
    let feeder = Arc::new(Mutex::new(Feeder {
        mixer,
        resampler: Resampler::new(SAMPLE_RATE, config.sample_rate()),
        ready: VecDeque::new(),
        scratch: Vec::new(),
        drained: false,
        ratio: SAMPLE_RATE as f64 / config.sample_rate() as f64,
        made: 0,
    }));
    let l = loudest.clone();
    let stream = match config.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, &config, feeder.clone(), shared, l),
        SampleFormat::I16 => build::<i16>(&device, &config, feeder.clone(), shared, l),
        SampleFormat::I32 => build::<i32>(&device, &config, feeder.clone(), shared, l),
        SampleFormat::U16 => build::<u16>(&device, &config, feeder.clone(), shared, l),
        other => bail!("the output wants {other:?} samples, which Runola can't write"),
    }?;
    // It starts paused.
    let _ = stream.pause();
    Ok((stream, feeder, loudest))
}

fn build<T>(
    device: &cpal::Device,
    config: &SupportedStreamConfig,
    feeder: Arc<Mutex<Feeder>>,
    shared: Arc<Shared>,
    loudest: Arc<AtomicU32>,
) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels().max(1) as usize;
    let on_audio = move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
        let playing = shared.playing.load(Ordering::Relaxed);
        let speed = shared.speed();
        // The audio thread never waits: while a seek holds the mix, this buffer is silent.
        let mut feeder = match feeder.try_lock() {
            Ok(feeder) => feeder,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return out.fill(T::from_sample(0.0f32)),
        };
        let mut peak = 0f32;
        for frame in out.chunks_mut(channels) {
            let sample = if playing { feeder.next(speed) } else { None };
            if playing && sample.is_none() {
                // The recording is over.
                shared.playing.store(false, Ordering::Relaxed);
                shared.ended.store(true, Ordering::Relaxed);
            }
            let sample = sample.unwrap_or(0.0);
            peak = peak.max(sample.abs());
            frame.fill(T::from_sample(sample));
        }
        if playing {
            shared.played_to(feeder.position(speed), feeder.made);
        }
        // Positive floats order as their bits do, so the loudest is kept without a lock.
        loudest.fetch_max(peak.to_bits(), Ordering::Relaxed);
    };
    let on_error = |e: cpal::Error| log::warn!("the audio output failed: {e}");
    device.build_output_stream(config.config(), on_audio, on_error, None).context("opening the audio output")
}
