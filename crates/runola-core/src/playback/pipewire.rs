//! Linux playback through PipeWire: one mono 48 kHz output stream, fed from the mix at the
//! chosen speed on the loop's own thread.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::thread::JoinHandle;

use anyhow::{Context, Result, anyhow};
use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use pw::stream::{StreamFlags, StreamRc};

use super::{Command, Shared, Stretched};
use crate::audio::SAMPLE_RATE;

pub(super) struct Handle {
    commands: pw::channel::Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl Handle {
    pub(super) fn send(&self, command: Command) {
        // If the loop already ended there is nobody left to tell.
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

pub(super) fn start(mixer: Stretched, shared: Arc<Shared>) -> Result<Handle> {
    let (commands, inbox) = pw::channel::channel::<Command>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
    let thread = std::thread::Builder::new()
        .name("runola-playback".into())
        .spawn(move || {
            if let Err(e) = run(mixer, shared, inbox, &ready_tx) {
                let _ = ready_tx.send(Err(e));
            }
        })
        .context("starting the playback thread")?;
    ready_rx.recv().map_err(|_| anyhow!("the playback thread ended before it was ready"))??;
    Ok(Handle { commands, thread: Some(thread) })
}

fn run(
    mixer: Stretched,
    shared: Arc<Shared>,
    inbox: pw::channel::Receiver<Command>,
    ready: &mpsc::Sender<Result<()>>,
) -> Result<()> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None).context("creating a PipeWire loop")?;
    let context = pw::context::ContextRc::new(&mainloop, None).context("creating a PipeWire context")?;
    let core = context.connect_rc(None).context("connecting to PipeWire (is it running?)")?;

    let props = properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Playback",
        *pw::keys::MEDIA_ROLE => "Music",
        *pw::keys::APP_NAME => crate::detect::OWN_APP_NAME,
        *pw::keys::NODE_NAME => "runola-playback",
    };
    let stream = StreamRc::new(core, "runola-playback", props).context("creating the playback stream")?;
    let mixer = Rc::new(RefCell::new(mixer));
    // The seek the mix last made, which what it plays follows.
    let made = Rc::new(Cell::new(0u32));

    let _listener = stream
        .add_local_listener()
        .process({
            let (mixer, shared, made) = (mixer.clone(), shared.clone(), made.clone());
            let mut samples = Vec::new();
            move |stream, _: &mut ()| {
                let Some(mut buffer) = stream.dequeue_buffer() else { return };
                let wanted = buffer.requested() as usize;
                let Some(data) = buffer.datas_mut().first_mut() else { return };
                let Some(bytes) = data.data() else { return };
                // Fill what was asked for, or the whole buffer when nothing was said.
                let room = bytes.len() / 4;
                let frames = if wanted == 0 { room } else { wanted.min(room) };
                samples.resize(frames, 0.0);
                let mut mixer = mixer.borrow_mut();
                let heard = mixer.read(&mut samples, shared.speed());
                for (out, sample) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(&samples) {
                    *out = sample.to_le_bytes();
                }
                let chunk = data.chunk_mut();
                *chunk.offset_mut() = 0;
                *chunk.stride_mut() = 4;
                *chunk.size_mut() = (frames * 4) as u32;
                shared.played_to(mixer.position(), made.get());
                if heard < frames {
                    // The recording is over: stop asking for audio.
                    shared.playing.store(false, Ordering::Relaxed);
                    shared.ended.store(true, Ordering::Relaxed);
                    let _ = stream.set_active(false);
                }
            }
        })
        .register()
        .context("listening to the playback stream")?;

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
    // Connected but not running: it starts paused.
    stream
        .connect(
            spa::utils::Direction::Output,
            None,
            StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS | StreamFlags::INACTIVE,
            &mut params,
        )
        .context("connecting the playback stream")?;

    let _inbox = inbox.attach(mainloop.loop_(), {
        let (mainloop, stream) = (mainloop.clone(), stream.clone());
        move |command| match command {
            Command::Play => {
                shared.playing.store(true, Ordering::Relaxed);
                let _ = stream.set_active(true);
            }
            Command::Pause => {
                shared.playing.store(false, Ordering::Relaxed);
                let _ = stream.set_active(false);
            }
            // A seek with a newer one behind it is skipped: held arrow keys ask for many.
            Command::Seek(sample, seek) if shared.is_latest(seek) => {
                // A track that cannot seek falls silent rather than playing the wrong moment.
                let _ = mixer.borrow_mut().seek(sample);
                made.set(seek);
                // Drop what was queued from the old position.
                let _ = stream.flush(false);
            }
            Command::Seek(..) => {}
            Command::Quit => mainloop.quit(),
        }
    });
    let _ = ready.send(Ok(()));
    mainloop.run();
    Ok(())
}
