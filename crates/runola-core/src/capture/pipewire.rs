//! Linux capture through PipeWire: one stream on the default microphone and
//! one on the default output's monitor, both asked for as mono 48 kHz so
//! PipeWire does the mixing and resampling.
//!
//! The streams are looked after once a second. One that errors or is disconnected is opened
//! again, a chosen microphone that goes away is swapped for the default one, and if PipeWire
//! itself restarts everything is reconnected. Audio carries the moment it arrived, so whatever
//! was missed in between is filled with silence of the right length.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use pw::stream::{StreamFlags, StreamListener, StreamRc, StreamState};

use super::{Backend, Event, Microphone, Track};
use crate::audio::SAMPLE_RATE;

/// How long PipeWire has to list its devices.
const ANSWER_WITHIN: Duration = Duration::from_secs(3);
/// How long starting a recording may take before it is given up on. Starting runs on the
/// window's thread, so this is how long the window can freeze.
const STARTED_WITHIN: Duration = Duration::from_secs(5);
/// How often the streams are checked on.
const WATCH_EVERY: Duration = Duration::from_secs(1);
/// The longest wait between attempts to open a stream that keeps failing.
const RETRY_AT_MOST: Duration = Duration::from_secs(10);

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

pub(super) fn start(events: Sender<Event>, microphone: Option<&str>) -> Result<Box<dyn Backend>> {
    let microphone = microphone.map(str::to_owned);
    let (quit, quit_rx) = pw::channel::channel::<()>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
    let thread = std::thread::Builder::new()
        .name("runola-pipewire".into())
        .spawn(move || {
            if let Err(e) = run(events, microphone, quit_rx, &ready_tx) {
                let _ = ready_tx.send(Err(e));
            }
        })
        .context("starting the PipeWire thread")?;
    match ready_rx.recv_timeout(STARTED_WITHIN) {
        Ok(ready) => ready?,
        Err(RecvTimeoutError::Timeout) => {
            // The thread is left to end by itself: it quits as soon as its loop runs.
            let _ = quit.send(());
            bail!("PipeWire didn't answer within {} seconds; is it running?", STARTED_WITHIN.as_secs());
        }
        Err(RecvTimeoutError::Disconnected) => bail!("the PipeWire thread ended before it was ready"),
    }
    Ok(Box::new(PipeWire { quit, thread }))
}

fn run(
    events: Sender<Event>,
    microphone: Option<String>,
    quit: pw::channel::Receiver<()>,
    ready: &Sender<Result<()>>,
) -> Result<()> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None).context("creating a PipeWire loop")?;
    let context = pw::context::ContextRc::new(&mainloop, None).context("creating a PipeWire context")?;
    let _quit = quit.attach(mainloop.loop_(), {
        let mainloop = mainloop.clone();
        move |()| mainloop.quit()
    });

    let mut connection = Connection::new(&context)?;
    connection.wait(&mainloop)?;
    let target = match microphone {
        // A microphone that has been unplugged would leave its stream waiting for ever.
        Some(wanted) if !connection.has_source(&wanted) => {
            let _ = events
                .send(Event::Problem("The chosen microphone isn't connected, so the default one is being used".into()));
            None
        }
        chosen => chosen,
    };
    let session = Rc::new(Session {
        events,
        context,
        target: RefCell::new(target),
        connection: RefCell::new(None),
        mic: Rc::new(Health::default()),
        system: Rc::new(Health::default()),
    });
    connection.mic = Some(session.open(&connection.core, Track::Mic)?);
    connection.system = Some(session.open(&connection.core, Track::System)?);
    *session.connection.borrow_mut() = Some(connection);

    let watch = mainloop.loop_().add_timer({
        let session = session.clone();
        move |_| session.watch()
    });
    let _ = watch.update_timer(Some(WATCH_EVERY), Some(WATCH_EVERY));
    let _ = ready.send(Ok(()));
    mainloop.run();
    // The streams go before the loop they run on.
    session.connection.borrow_mut().take();
    Ok(())
}

/// What the capture thread keeps between checks on its streams.
struct Session {
    events: Sender<Event>,
    context: pw::context::ContextRc,
    /// The microphone asked for, until it goes away.
    target: RefCell<Option<String>>,
    /// `None` while PipeWire can't be reached.
    connection: RefCell<Option<Connection>>,
    mic: Rc<Health>,
    system: Rc<Health>,
}

/// How one track's stream is doing, kept across the streams opened for it.
struct Health {
    /// The stream errored or was disconnected, and should be opened again.
    broken: Cell<bool>,
    /// The problem last reported for it, taken back once it streams again.
    said: RefCell<Option<String>>,
    /// When it may next be opened, and how long to wait after that if it fails again.
    retry: Cell<(Instant, Duration)>,
}

impl Default for Health {
    fn default() -> Self {
        Self { broken: Cell::default(), said: RefCell::default(), retry: Cell::new((Instant::now(), WATCH_EVERY)) }
    }
}

impl Session {
    fn health(&self, track: Track) -> &Rc<Health> {
        match track {
            Track::Mic => &self.mic,
            Track::System => &self.system,
        }
    }

    fn say(&self, problem: String) {
        // The receiver only goes away once recording has stopped.
        let _ = self.events.send(Event::Problem(problem));
    }

    /// Reconnects to PipeWire if it went away, and opens again any stream that broke.
    fn watch(&self) {
        let mut slot = self.connection.borrow_mut();
        if slot.as_ref().is_some_and(|connection| connection.lost.get()) {
            log::warn!("lost the connection to PipeWire; reconnecting");
            *slot = None;
        }
        if slot.is_none() {
            match Connection::new(&self.context) {
                Ok(connection) => *slot = Some(connection),
                Err(e) => {
                    for (track, health) in [(Track::Mic, &self.mic), (Track::System, &self.system)] {
                        let problem = format!("{} is not being recorded: {e:#}", what(track));
                        self.say(problem.clone());
                        *health.said.borrow_mut() = Some(problem);
                    }
                    return;
                }
            }
        }
        let Some(connection) = slot.as_mut() else { return };
        // Pinned to a node that is gone, the stream would wait for it for ever.
        let gone = connection.synced.get()
            && self.target.borrow().as_deref().is_some_and(|wanted| !connection.has_source(wanted));
        if gone {
            self.target.borrow_mut().take();
            self.say("The chosen microphone was disconnected, so the default one is being used".into());
            connection.mic = None;
        }
        for track in [Track::Mic, Track::System] {
            let health = self.health(track);
            let stream = match track {
                Track::Mic => &mut connection.mic,
                Track::System => &mut connection.system,
            };
            let (next, wait) = health.retry.get();
            if (stream.is_some() && !health.broken.get()) || Instant::now() < next {
                continue;
            }
            *stream = None;
            health.broken.set(false);
            health.retry.set((Instant::now() + wait, (wait * 2).min(RETRY_AT_MOST)));
            match self.open(&connection.core, track) {
                Ok(opened) => *stream = Some(opened),
                Err(e) => self.say(format!("{} is not being recorded: {e:#}", what(track))),
            }
        }
    }

    fn open(&self, core: &pw::core::CoreRc, track: Track) -> Result<Opened> {
        let target = match track {
            Track::Mic => self.target.borrow().clone(),
            Track::System => None,
        };
        open(core, track, target.as_deref(), self.events.clone(), self.health(track).clone())
    }
}

fn what(track: Track) -> &'static str {
    match track {
        Track::Mic => "The microphone",
        Track::System => "System audio",
    }
}

/// A connection to PipeWire, and what it says about the audio sources.
struct Connection {
    // Dropped in this order: the streams before the core they belong to.
    mic: Option<Opened>,
    system: Option<Opened>,
    _core_listener: pw::core::Listener,
    _registry_listener: pw::registry::Listener,
    _registry: pw::registry::RegistryRc,
    core: pw::core::CoreRc,
    /// PipeWire went away, as it does when it restarts.
    lost: Rc<Cell<bool>>,
    /// The first list of sources has all arrived.
    synced: Rc<Cell<bool>>,
    /// Audio sources by node id: real and virtual inputs, but not the monitors of outputs.
    sources: Rc<RefCell<HashMap<u32, Microphone>>>,
}

impl Connection {
    fn new(context: &pw::context::ContextRc) -> Result<Self> {
        let core = context.connect_rc(None).context("connecting to PipeWire (is it running?)")?;
        let sources: Rc<RefCell<HashMap<u32, Microphone>>> = Rc::default();
        let registry = core.get_registry_rc().context("reading the PipeWire registry")?;
        let registry_listener = registry
            .add_listener_local()
            .global({
                let sources = sources.clone();
                move |object| {
                    let Some(props) = object.props else { return };
                    if !props.get(*pw::keys::MEDIA_CLASS).is_some_and(|class| class.starts_with("Audio/Source")) {
                        return;
                    }
                    let Some(id) = props.get(*pw::keys::NODE_NAME) else { return };
                    let name = props
                        .get(*pw::keys::NODE_DESCRIPTION)
                        .or_else(|| props.get(*pw::keys::NODE_NICK))
                        .unwrap_or(id);
                    sources.borrow_mut().insert(object.id, Microphone { id: id.to_owned(), name: name.to_owned() });
                }
            })
            .global_remove({
                let sources = sources.clone();
                move |id| {
                    sources.borrow_mut().remove(&id);
                }
            })
            .register();
        // The server answers a sync only after it has sent everything that came before it.
        let pending = core.sync(0).context("asking PipeWire for its devices")?;
        let (lost, synced) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
        let core_listener = core
            .add_listener_local()
            .done({
                let synced = synced.clone();
                move |id, seq| {
                    if id == pw::core::PW_ID_CORE && seq == pending {
                        synced.set(true);
                    }
                }
            })
            .error({
                let lost = lost.clone();
                move |id, _, res, message| {
                    if id == pw::core::PW_ID_CORE && res == -libc::EPIPE {
                        log::warn!("PipeWire went away: {message}");
                        lost.set(true);
                    }
                }
            })
            .register();
        Ok(Self {
            mic: None,
            system: None,
            _core_listener: core_listener,
            _registry_listener: registry_listener,
            _registry: registry,
            core,
            lost,
            synced,
            sources,
        })
    }

    /// Runs the loop until the first list of sources has arrived, or for `ANSWER_WITHIN`.
    fn wait(&self, mainloop: &pw::main_loop::MainLoopRc) -> Result<()> {
        let deadline = Instant::now() + ANSWER_WITHIN;
        let check = mainloop.loop_().add_timer({
            let (mainloop, synced, lost) = (mainloop.clone(), self.synced.clone(), self.lost.clone());
            move |_| {
                if synced.get() || lost.get() || Instant::now() >= deadline {
                    mainloop.quit();
                }
            }
        });
        let _ = check.update_timer(Some(Duration::from_millis(1)), Some(Duration::from_millis(10)));
        mainloop.run();
        ensure!(!self.lost.get(), "PipeWire closed the connection");
        ensure!(self.synced.get(), "PipeWire didn't list its devices within {} seconds", ANSWER_WITHIN.as_secs());
        Ok(())
    }

    fn has_source(&self, id: &str) -> bool {
        self.sources.borrow().values().any(|source| source.id == id)
    }
}

/// A stream and what listens to it. The listener goes first, so a stream being torn down
/// doesn't report itself broken.
struct Opened {
    _listener: StreamListener<()>,
    _stream: StreamRc,
}

fn open(
    core: &pw::core::CoreRc,
    track: Track,
    target: Option<&str>,
    events: Sender<Event>,
    health: Rc<Health>,
) -> Result<Opened> {
    let name = match track {
        Track::Mic => "runola-mic",
        Track::System => "runola-system",
    };
    let what = what(track);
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
    if let Some(node) = target {
        props.insert(*pw::keys::TARGET_OBJECT, node);
    }
    let stream = StreamRc::new(core.clone(), name, props).with_context(|| format!("creating a stream for {name}"))?;

    let on_state = events.clone();
    let listener = stream
        .add_local_listener()
        .state_changed(move |_, _, _, new| match new {
            StreamState::Error(reason) => {
                let problem = format!("{what} is not being recorded: {reason}");
                let _ = on_state.send(Event::Problem(problem.clone()));
                *health.said.borrow_mut() = Some(problem);
                health.broken.set(true);
            }
            StreamState::Unconnected => health.broken.set(true),
            StreamState::Streaming => {
                if let Some(problem) = health.said.borrow_mut().take() {
                    let _ = on_state.send(Event::Fixed(problem));
                }
                health.retry.set((Instant::now(), WATCH_EVERY));
            }
            _ => {}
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
    Ok(Opened { _listener: listener, _stream: stream })
}

pub(super) fn microphones() -> Result<Vec<Microphone>> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None).context("creating a PipeWire loop")?;
    let context = pw::context::ContextRc::new(&mainloop, None).context("creating a PipeWire context")?;
    let connection = Connection::new(&context)?;
    connection.wait(&mainloop)?;
    let mut found: Vec<Microphone> = connection.sources.borrow().values().cloned().collect();
    found.sort_by_key(|microphone| microphone.name.to_lowercase());
    Ok(found)
}
