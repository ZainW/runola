//! Linux capture through PipeWire: one stream on the default microphone and
//! one on the default output's monitor, both asked for as mono 48 kHz so
//! PipeWire does the mixing and resampling.

use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;
use std::time::Instant;

use anyhow::{Context, Result, anyhow};
use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use pw::stream::{StreamBox, StreamFlags, StreamListener, StreamState};

use super::{Backend, Event, Track};
use crate::audio::SAMPLE_RATE;

struct PipeWire {
    quit: pw::channel::Sender<()>,
    thread: JoinHandle<()>,
}

impl Backend for PipeWire {
    fn stop(self: Box<Self>) {
        // If the loop already ended there is nobody left to tell.
        let _ = self.quit.send(());
        let _ = self.thread.join();
    }
}

pub(super) fn start(events: Sender<Event>) -> Result<Box<dyn Backend>> {
    let (quit, quit_rx) = pw::channel::channel::<()>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
    let thread = std::thread::Builder::new()
        .name("runola-pipewire".into())
        .spawn(move || {
            if let Err(e) = run(events, quit_rx, &ready_tx) {
                let _ = ready_tx.send(Err(e));
            }
        })
        .context("starting the PipeWire thread")?;
    ready_rx.recv().map_err(|_| anyhow!("the PipeWire thread ended before it was ready"))??;
    Ok(Box::new(PipeWire { quit, thread }))
}

fn run(events: Sender<Event>, quit: pw::channel::Receiver<()>, ready: &Sender<Result<()>>) -> Result<()> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None).context("creating a PipeWire loop")?;
    let context = pw::context::ContextRc::new(&mainloop, None).context("creating a PipeWire context")?;
    let core = context.connect_rc(None).context("connecting to PipeWire (is it running?)")?;

    // The streams and their listeners must outlive the loop.
    let _mic = open(&core, Track::Mic, events.clone())?;
    let _system = open(&core, Track::System, events)?;

    let _quit = quit.attach(mainloop.loop_(), {
        let mainloop = mainloop.clone();
        move |()| mainloop.quit()
    });
    let _ = ready.send(Ok(()));
    mainloop.run();
    Ok(())
}

fn open(core: &pw::core::CoreRc, track: Track, events: Sender<Event>) -> Result<(StreamBox<'_>, StreamListener<()>)> {
    let (name, what) = match track {
        Track::Mic => ("runola-mic", "The microphone"),
        Track::System => ("runola-system", "System audio"),
    };
    let mut props = properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Music",
        *pw::keys::APP_NAME => crate::detect::OWN_APP_NAME,
        *pw::keys::NODE_NAME => name,
    };
    if track == Track::System {
        // Record what the default output plays instead of a microphone.
        props.insert(*pw::keys::STREAM_CAPTURE_SINK, "true");
    }
    let stream = StreamBox::new(core, name, props).with_context(|| format!("creating a stream for {name}"))?;

    let on_state = events.clone();
    let listener = stream
        .add_local_listener()
        .state_changed(move |_, _, _, new| {
            if let StreamState::Error(reason) = new {
                let _ = on_state.send(Event::Problem(format!("{what} is not being recorded: {reason}")));
            }
        })
        .process(move |stream, _| {
            let Some(mut buffer) = stream.dequeue_buffer() else { return };
            let Some(data) = buffer.datas_mut().first_mut() else { return };
            let (offset, size) = (data.chunk().offset() as usize, data.chunk().size() as usize);
            let Some(bytes) = data.data() else { return };
            let end = (offset + size).min(bytes.len());
            let samples =
                bytes[offset.min(end)..end].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
            // The receiver only goes away once recording has stopped.
            let _ = events.send(Event::Audio { track, at: Instant::now(), samples });
        })
        .register()
        .with_context(|| format!("listening to {name}"))?;

    let mut format = spa::param::audio::AudioInfoRaw::new();
    format.set_format(spa::param::audio::AudioFormat::F32LE);
    format.set_rate(SAMPLE_RATE);
    format.set_channels(1);
    let mut position = [0; spa::sys::SPA_AUDIO_MAX_CHANNELS as usize];
    position[0] = spa::sys::SPA_AUDIO_CHANNEL_MONO;
    format.set_position(position);
    let pod = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(spa::pod::Object {
            type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
            id: spa::param::ParamType::EnumFormat.as_raw(),
            properties: format.into(),
        }),
    )
    .map_err(|e| anyhow!("describing the audio format: {e:?}"))?
    .0
    .into_inner();
    let mut params = [spa::pod::Pod::from_bytes(&pod).context("describing the audio format")?];

    stream
        .connect(spa::utils::Direction::Input, None, StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS, &mut params)
        .with_context(|| format!("connecting {name}"))?;
    Ok((stream, listener))
}
