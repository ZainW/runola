//! Recording a meeting as two tracks: the microphone, and everything the
//! computer plays. Keeping them apart is what tells you from everyone else.
//!
//! A platform backend delivers mono 48 kHz chunks; this module lines them up
//! against the clock and encodes them.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};

use crate::audio::{OggOpusWriter, SAMPLE_RATE};
use crate::store::{MIC_TRACK, SYSTEM_TRACK, TrackStats};

mod awake;

/// Plenty for speech, about 14 MB an hour per track.
pub(crate) const BITRATE: i32 = 32_000;
/// A track that falls this far behind the clock has a hole in it.
const GAP_SAMPLES: u64 = SAMPLE_RATE as u64 / 10;
/// A recording won't start with less free space than this: two tracks take about 28 MB an
/// hour, and a disk this full is likely to fill up from something else.
const MIN_FREE: u64 = 200_000_000;
/// While recording, free space under this is worth a warning.
const LOW_FREE: u64 = 100_000_000;
/// How often the tracks are synced to disk, so a power cut loses little, and free space is
/// checked.
const SYNC_EVERY: Duration = Duration::from_secs(30);
/// How long the encoder waits for audio before checking on things anyway.
const TICK: Duration = Duration::from_secs(1);
/// A microphone that sends nothing but exact zeros this long is muted, or not really there.
const SILENCE_LIMIT: Duration = Duration::from_secs(60);
pub const NO_MIC_AUDIO: &str =
    "Nothing is coming from your microphone: it has sent only silence for a minute. Check it isn’t muted";
const DROPOUT_LIMIT: Duration = Duration::from_secs(120);
pub const MIC_DROPPED: &str = "Nothing heard from your microphone for 2 minutes";
pub const CALL_DROPPED: &str = "Nothing heard from the call for 2 minutes";
pub const MIC_STREAM_STOPPED: &str = "Your microphone stopped sending audio";
const MIC_CALLBACK_RECENT: Duration = Duration::from_secs(5);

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

/// How many chunks of audio may wait for the encoder: 10 to 20 seconds of both tracks, a few
/// megabytes at most. If saving falls further behind than that (a disk that stalls), new audio
/// is dropped rather than held, and the gap is kept as silence.
const AUDIO_QUEUE: usize = 1024;
/// Spare sample buffers kept per track, so a backend reuses them instead of allocating.
const SPARE_BUFFERS: usize = 64;
pub(crate) const FELL_BEHIND: &str =
    "Saving the audio fell behind, so some of it was missed; the gaps are kept as silence, so the timing stays right";

/// What a backend hands audio and news over with. Clones share one queue. Nothing here waits:
/// a backend's callback never blocks on the encoder.
#[derive(Clone)]
pub(crate) struct Events {
    audio: mpsc::SyncSender<Chunk>,
    notes: mpsc::Sender<Note>,
    shared: Arc<Shared>,
}

/// One track's samples, and the moment the last of them arrived.
pub(crate) struct Chunk {
    track: Track,
    at: Instant,
    samples: Vec<f32>,
}

/// News that isn't audio: rare, so never dropped.
enum Note {
    Problem(String),
    /// A problem sent earlier no longer holds, such as a stream that has come back.
    Fixed(String),
}

#[derive(Default)]
struct Shared {
    /// When present, audio is discarded until a connected capture is attached.
    begin: Option<OnceLock<Instant>>,
    /// Emptied buffers coming back from the encoder, per track.
    spare: [Mutex<Vec<Vec<f32>>>; 2],
    /// Samples dropped because the queue was full, per track, since the encoder last looked.
    dropped: [std::sync::atomic::AtomicU64; 2],
    /// Counts input callbacks even if the samples are zero or the encoder can't keep up.
    mic_callbacks: AtomicU64,
}

fn slot(track: Track) -> usize {
    match track {
        Track::Mic => 0,
        Track::System => 1,
    }
}

/// The encoder's end of [`Events`].
pub(crate) struct Inbox {
    audio: Receiver<Chunk>,
    notes: Receiver<Note>,
    shared: Arc<Shared>,
}

#[cfg(test)]
fn handoff(capacity: usize) -> (Events, Inbox) {
    handoff_with_pause(capacity, false)
}

fn handoff_with_pause(capacity: usize, paused: bool) -> (Events, Inbox) {
    let (audio_tx, audio) = mpsc::sync_channel(capacity);
    let (notes_tx, notes) = mpsc::channel();
    let shared = Arc::new(Shared { begin: paused.then(OnceLock::new), ..Shared::default() });
    (Events { audio: audio_tx, notes: notes_tx, shared: shared.clone() }, Inbox { audio, notes, shared })
}

impl Events {
    /// An empty buffer for a track's samples: one the encoder is done with when there is one,
    /// so steady recording allocates nothing.
    pub(crate) fn buffer(&self, track: Track) -> Vec<f32> {
        let spare = self.shared.spare[slot(track)].try_lock().ok().and_then(|mut spare| spare.pop());
        let mut buffer = spare.unwrap_or_default();
        buffer.clear();
        buffer
    }

    /// Hands samples on. When the encoder is too far behind they are dropped and counted, and
    /// the hole they leave becomes silence when the next audio arrives.
    pub(crate) fn audio(&self, track: Track, at: Instant, samples: Vec<f32>) {
        if self.shared.begin.as_ref().is_some_and(|begin| begin.get().is_none_or(|start| at < *start)) {
            recycle(&self.shared, track, samples);
            return;
        }
        if track == Track::Mic {
            self.shared.mic_callbacks.fetch_add(1, Ordering::Relaxed);
        }
        match self.audio.try_send(Chunk { track, at, samples }) {
            Ok(()) => {}
            Err(mpsc::TrySendError::Full(chunk)) => {
                self.shared.dropped[slot(track)].fetch_add(chunk.samples.len() as u64, Ordering::Relaxed);
                recycle(&self.shared, track, chunk.samples);
            }
            // Recording has stopped.
            Err(mpsc::TrySendError::Disconnected(_)) => {}
        }
    }

    pub(crate) fn problem(&self, problem: String) {
        // The receiver only goes away once recording has stopped.
        let _ = self.notes.send(Note::Problem(problem));
    }

    #[cfg_attr(
        not(any(target_os = "macos", all(target_os = "linux", not(feature = "cpal-backend")))),
        allow(dead_code)
    )]
    pub(crate) fn fixed(&self, problem: String) {
        let _ = self.notes.send(Note::Fixed(problem));
    }
}

fn recycle(shared: &Shared, track: Track, samples: Vec<f32>) {
    if let Ok(mut spare) = shared.spare[slot(track)].try_lock()
        && spare.len() < SPARE_BUFFERS
    {
        spare.push(samples);
    }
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

/// A copy of the audio as it is saved, for something that listens to the call while it is on
/// (the rough transcript some turn on). It is offered and never waited for: a listener that
/// falls behind misses audio, and the recording misses nothing.
#[derive(Clone)]
pub struct Listener {
    audio: mpsc::SyncSender<Heard>,
    gauge: Arc<Gauge>,
}

/// The listening end of a [`Listener`].
pub struct Hearing {
    audio: Receiver<Heard>,
    gauge: Arc<Gauge>,
}

/// Some of one track, as it was saved.
pub struct Heard {
    pub track: Track,
    /// Where in the track the samples end, at 48 kHz. Where audio stopped arriving the encoder
    /// saved silence, so a jump since the last `Heard` of the track is silence, unless `missed`
    /// says the listener missed it.
    pub end: u64,
    pub samples: Vec<f32>,
    /// Samples of this track the listener missed, for want of room, just before these.
    pub missed: u64,
}

/// What is waiting for a listener, and what it has missed.
struct Gauge {
    /// Samples waiting, both tracks together, and how many may.
    queued: AtomicU64,
    room: u64,
    /// Samples missed per track since the last piece handed over.
    missed: [AtomicU64; 2],
    /// Buffers the listener is done with, so steady listening allocates nothing.
    spare: Mutex<Vec<Vec<f32>>>,
}

/// Room for this many pieces, whatever their length: more than the sample budget fills with
/// the shortest chunks a backend sends (about 10 ms).
const LISTENER_SLOTS: usize = 4096;

impl Listener {
    /// A listener with room for `room` of audio (both tracks together) waiting to be heard;
    /// past that, audio is dropped and counted.
    pub fn new(room: Duration) -> (Listener, Hearing) {
        let (tx, rx) = mpsc::sync_channel(LISTENER_SLOTS);
        let gauge = Arc::new(Gauge {
            queued: AtomicU64::new(0),
            room: (room.as_secs_f64() * SAMPLE_RATE as f64) as u64,
            missed: Default::default(),
            spare: Mutex::new(Vec::new()),
        });
        (Listener { audio: tx, gauge: gauge.clone() }, Hearing { audio: rx, gauge })
    }

    pub(crate) fn offer(&self, track: Track, end: u64, samples: &[f32]) {
        let (gauge, n) = (&*self.gauge, samples.len() as u64);
        let missed = &gauge.missed[slot(track)];
        // Full: the copy isn't even made.
        if gauge.queued.load(Ordering::Relaxed) + n > gauge.room {
            missed.fetch_add(n, Ordering::Relaxed);
            return;
        }
        let mut buffer = gauge.spare.try_lock().ok().and_then(|mut spare| spare.pop()).unwrap_or_default();
        buffer.clear();
        buffer.extend_from_slice(samples);
        let heard = Heard { track, end, samples: buffer, missed: missed.swap(0, Ordering::Relaxed) };
        gauge.queued.fetch_add(n, Ordering::Relaxed);
        if let Err(e) = self.audio.try_send(heard) {
            // Out of slots, or no longer listening: either way the recording goes on without it.
            let heard = match e {
                mpsc::TrySendError::Full(heard) | mpsc::TrySendError::Disconnected(heard) => heard,
            };
            gauge.queued.fetch_sub(n, Ordering::Relaxed);
            missed.fetch_add(heard.missed + n, Ordering::Relaxed);
        }
    }
}

impl Hearing {
    /// The next piece, if one is waiting.
    pub fn try_recv(&self) -> Option<Heard> {
        self.audio.try_recv().ok().map(|heard| self.taken(heard))
    }

    /// The next piece, waiting up to `timeout` for one.
    pub fn recv_timeout(&self, timeout: Duration) -> std::result::Result<Heard, RecvTimeoutError> {
        self.audio.recv_timeout(timeout).map(|heard| self.taken(heard))
    }

    fn taken(&self, heard: Heard) -> Heard {
        self.gauge.queued.fetch_sub(heard.samples.len() as u64, Ordering::Relaxed);
        heard
    }

    /// Gives a piece's buffer back once it has been heard.
    pub fn recycle(&self, samples: Vec<f32>) {
        if let Ok(mut spare) = self.gauge.spare.try_lock()
            && spare.len() < SPARE_BUFFERS
        {
            spare.push(samples);
        }
    }
}

/// What the encoder thread tells the rest of the app while it runs.
#[derive(Default)]
struct Status {
    meters: Meters,
    /// Who else hears the audio as it is saved, if anyone.
    listener: Option<Listener>,
    /// What has gone wrong so far without ending the recording.
    problems: Mutex<Vec<String>>,
    /// How far in the audio stopped being saved, if it did.
    failed_at: Mutex<Option<Duration>>,
}

impl Status {
    fn problems(&self) -> std::sync::MutexGuard<'_, Vec<String>> {
        self.problems.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn say(&self, problem: &str) {
        // A stream that cannot connect keeps retrying and reporting the same thing.
        let mut known = self.problems();
        if !known.iter().any(|said| said == problem) {
            known.push(problem.to_owned());
        }
    }

    fn unsay(&self, problem: &str) {
        self.problems().retain(|said| said != problem);
    }

    fn failed_at(&self) -> Option<Duration> {
        *self.failed_at.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

pub struct Capture {
    backend: Box<dyn Backend>,
    writer: JoinHandle<Result<Recording>>,
    status: Arc<Status>,
    started: Instant,
    shared: Arc<Shared>,
    /// Keeps the computer from sleeping while this lives.
    _awake: Option<awake::Awake>,
}

impl Capture {
    /// Starts recording `mic.ogg` and `system.ogg` into `dir`, from the microphone with id
    /// `microphone`, or from the system's default one. A chosen microphone that is not
    /// connected falls back to the default, and says so in the recording's problems.
    pub fn start(dir: &Path, microphone: Option<&str>) -> Result<Self> {
        Self::start_heard_by(dir, microphone, None)
    }

    /// The same, also offering the audio to `listener` as it is saved.
    pub fn start_heard_by(dir: &Path, microphone: Option<&str>, listener: Option<Listener>) -> Result<Self> {
        Self::connect(dir, microphone, listener, false)
    }

    /// Connects the devices without saving any samples until the window accepts the capture.
    pub fn connect_paused(dir: &Path, microphone: Option<&str>, listener: Option<Listener>) -> Result<Self> {
        Self::connect(dir, microphone, listener, true)
    }

    fn connect(dir: &Path, microphone: Option<&str>, listener: Option<Listener>, paused: bool) -> Result<Self> {
        ensure_room(dir, free_space)?;
        let open = |name: &str| -> Result<TrackWriter<BufWriter<File>>> {
            let path = dir.join(name);
            let file = File::create(&path).with_context(|| format!("creating {}", path.display()))?;
            TrackWriter::new(BufWriter::new(file))
        };
        let (mic, system) = (open(MIC_TRACK)?, open(SYSTEM_TRACK)?);
        let (events, inbox) = handoff_with_pause(AUDIO_QUEUE, paused);
        let shared = inbox.shared.clone();
        let started = Instant::now();
        let backend = platform::start(events, microphone)?;
        let status = Arc::new(Status { listener, ..Status::default() });
        let writer = {
            let status = status.clone();
            let dir = dir.to_path_buf();
            let room = move || free_space(&dir).ok();
            std::thread::Builder::new()
                .name("runola-encoder".into())
                .spawn(move || write_tracks(inbox, mic, system, started, &status, &room))
                .context("starting the encoder thread")?
        };
        Ok(Self { backend, writer, status, started, shared, _awake: awake::Awake::hold("Recording a meeting") })
    }

    pub fn begin(&self) {
        if let Some(begin) = &self.shared.begin {
            let _ = begin.set(Instant::now());
        }
    }

    /// How long it has been recording. Stops counting if the audio could no longer be saved.
    pub fn elapsed(&self) -> Duration {
        self.status.failed_at().unwrap_or_else(|| {
            let started = self.shared.begin.as_ref().map_or(Some(&self.started), OnceLock::get);
            started.map_or(Duration::ZERO, Instant::elapsed)
        })
    }

    /// The audio can no longer be saved, the disk being full for one, so the recording has
    /// stopped by itself. [`Capture::stop`] still has to be called to finish the files with
    /// what was saved; the reason is among the [`problems`](Capture::problems).
    pub fn failed(&self) -> bool {
        self.status.failed_at().is_some()
    }

    /// What has gone wrong so far without ending the recording, such as a microphone that
    /// isn't there. Worth showing while there is still time to do something about it.
    pub fn problems(&self) -> Vec<String> {
        self.status.problems().clone()
    }

    pub fn levels(&self) -> Levels {
        let read = |meter: &AtomicU32| f32::from_bits(meter.load(Ordering::Relaxed));
        Levels { mic: read(&self.status.meters.mic), system: read(&self.status.meters.system) }
    }

    /// Stops capturing and finishes both files.
    pub fn stop(self) -> Result<Recording> {
        self.backend.stop();
        self.writer.join().map_err(|_| anyhow!("the encoder thread panicked"))?
    }
}

/// Refuses to start a recording on a disk that is nearly full. A disk whose free space can't
/// be read is given the benefit of the doubt.
fn ensure_room(dir: &Path, free: impl Fn(&Path) -> std::io::Result<u64>) -> Result<()> {
    match free(dir) {
        Ok(free) if free < MIN_FREE => bail!(
            "only {} MB of disk space is left, too little to record into; free up some space first",
            free / 1_000_000
        ),
        Ok(_) => Ok(()),
        Err(e) => {
            log::warn!("couldn't read the free space on {}: {e}", dir.display());
            Ok(())
        }
    }
}

/// Free space on the disk holding `dir`, in bytes, as an ordinary user may use it.
#[cfg(unix)]
pub fn free_space(dir: &Path) -> std::io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes())?;
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    if unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let stats = unsafe { stats.assume_init() };
    #[allow(clippy::unnecessary_cast, reason = "narrower than u64 on macOS")]
    Ok(stats.f_bavail as u64 * stats.f_frsize as u64)
}

#[cfg(not(unix))]
pub fn free_space(_dir: &Path) -> std::io::Result<u64> {
    Err(std::io::Error::other("free space is only known on Unix"))
}

/// Where a track goes: written as it arrives, and synced to disk now and then.
pub(crate) trait Sink: Write {
    /// Makes everything written so far survive a power cut.
    fn sync(&mut self) -> std::io::Result<()>;
}

impl Sink for BufWriter<File> {
    fn sync(&mut self) -> std::io::Result<()> {
        self.flush()?;
        self.get_ref().sync_data()
    }
}

impl Sink for File {
    fn sync(&mut self) -> std::io::Result<()> {
        self.sync_data()
    }
}

/// Works out what an interrupted recording holds, from the audio files themselves.
///
/// A crash or power cut leaves the tracks on disk (a page is written every second, and synced
/// every 30) but nothing recorded about them. Each track is read as far as it is whole: a
/// damaged page ends it there, and a missing or unreadable track counts as silent. Either is
/// among the returned problems.
pub fn recover(dir: &Path) -> Result<Recording> {
    let mut problems = Vec::new();
    // Streamed: an hour of audio is hundreds of megabytes once decoded.
    let mut measure = |name: &str, what: &str| {
        let mut peak = 0.0f32;
        let measured = crate::audio::read_ogg_opus_chunks(&dir.join(name), |chunk| {
            peak = chunk.iter().fold(peak, |max, s| max.max(s.abs()));
        });
        match measured {
            Ok(decoded) => {
                if let Some(damage) = decoded.damage {
                    let at = clock(decoded.samples);
                    problems.push(format!("{what} is damaged from {at} on, so it ends there: {damage}"));
                }
                (decoded.samples, TrackStats { peak: peak.min(1.0) })
            }
            Err(e) => {
                problems.push(format!("{what} could not be read: {e:#}"));
                (0, TrackStats::default())
            }
        }
    };
    let (mic_len, mic) = measure(MIC_TRACK, "The microphone track");
    let (system_len, system) = measure(SYSTEM_TRACK, "The system audio track");
    for problem in &problems {
        log::warn!("recovering {}: {problem}", dir.display());
    }
    let duration = Duration::from_secs_f64(mic_len.max(system_len) as f64 / SAMPLE_RATE as f64);
    Ok(Recording { duration, mic, system, problems })
}

/// `1:02:03` or `2:03`, for a sample count.
fn clock(samples: u64) -> String {
    let seconds = samples / SAMPLE_RATE as u64;
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// What to say when a track can't be written any more.
fn stopped_saving(e: &anyhow::Error) -> String {
    let full = e.chain().any(|cause| {
        cause.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::StorageFull)
    });
    if full {
        "Recording stopped: the disk is full. Everything recorded until then is kept".into()
    } else {
        format!("Recording stopped: the audio couldn’t be saved ({e:#}). Everything recorded until then is kept")
    }
}

/// The card can report a quiet microphone, but a microphone fault requires missing callbacks.
/// The call can drop silent even while the microphone is delivering muted samples.
fn stream_problems(
    now: Duration,
    mic_callback: Option<Duration>,
    heard: [Option<Duration>; 2],
) -> [(bool, &'static str); 3] {
    let quiet = |at: Duration| now.saturating_sub(at) >= DROPOUT_LIMIT;
    let [mic, call] = heard;
    let mic_silent = mic.is_some_and(quiet) && call.is_some_and(|at| !quiet(at));
    let mic_stopped = mic_callback.is_some_and(quiet);
    let mic_sending = mic_callback.is_some_and(|at| now.saturating_sub(at) < MIC_CALLBACK_RECENT);
    [
        (mic_silent, MIC_DROPPED),
        (mic_stopped, MIC_STREAM_STOPPED),
        (mic_sending && call.is_some_and(quiet), CALL_DROPPED),
    ]
}

fn write_tracks<W: Sink>(
    inbox: Inbox,
    mut mic: TrackWriter<W>,
    mut system: TrackWriter<W>,
    started: Instant,
    status: &Status,
    room: &dyn Fn() -> Option<u64>,
) -> Result<Recording> {
    let began = || inbox.shared.begin.as_ref().map_or(Some(&started), OnceLock::get);
    let mut failed = None;
    let mut synced = Instant::now();
    let mut heard = [None; 2];
    let mut dropouts = [false; 3];
    let (mut callbacks, mut mic_callback) = (0, None);
    let mut disk_warning: Option<String> = None;
    let mut ended = false;
    while !ended {
        // Ends when the backend stops and drops its senders.
        let chunk = match inbox.audio.recv_timeout(TICK) {
            Ok(chunk) => Some(chunk),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                ended = true;
                None
            }
        };
        for note in inbox.notes.try_iter() {
            match note {
                Note::Problem(problem) => status.say(&problem),
                Note::Fixed(problem) => status.unsay(&problem),
            }
        }
        let Some(started) = began().copied() else { continue };
        for track in [Track::Mic, Track::System] {
            let dropped = inbox.shared.dropped[slot(track)].swap(0, Ordering::Relaxed);
            if dropped > 0 {
                log::warn!("saving fell behind: {:?} lost {} ms of audio", track, dropped * 1000 / SAMPLE_RATE as u64);
                status.say(FELL_BEHIND);
            }
        }
        match chunk {
            // Once saving has failed, audio is let go until the recording is stopped.
            Some(chunk) if failed.is_some() => recycle(&inbox.shared, chunk.track, chunk.samples),
            Some(Chunk { track, at, samples }) => {
                let at = at.saturating_duration_since(started);
                let (writer, meter) = match track {
                    Track::Mic => (&mut mic, &status.meters.mic),
                    Track::System => (&mut system, &status.meters.system),
                };
                match writer.write(at, &samples) {
                    Ok(level) => {
                        meter.store(level.to_bits(), Ordering::Relaxed);
                        if samples.iter().any(|&s| s != 0.0) {
                            let last = &mut heard[slot(track)];
                            if last.is_none() && track == Track::Mic {
                                status.unsay(NO_MIC_AUDIO);
                            }
                            *last = Some(at);
                        }
                        if let Some(listener) = &status.listener {
                            listener.offer(track, writer.ogg.samples(), &samples);
                        }
                    }
                    Err(e) => failed = Some((at, e)),
                }
                recycle(&inbox.shared, track, samples);
            }
            None => {}
        }
        if ended {
            break;
        }
        if failed.is_none() && synced.elapsed() >= SYNC_EVERY {
            synced = Instant::now();
            if let Err(e) = mic.sync().and_then(|()| system.sync()) {
                failed = Some((started.elapsed(), anyhow::Error::new(e).context("syncing the tracks to disk")));
            }
            if let Some(free) = room() {
                let mut problems = status.problems();
                if let Some(previous) = disk_warning.take() {
                    problems.retain(|problem| problem != &previous);
                }
                if free < LOW_FREE {
                    let warning = format!(
                        "Disk space is running low: {} MB left. Recording stops if the disk fills up",
                        free / 1_000_000
                    );
                    problems.push(warning.clone());
                    disk_warning = Some(warning);
                }
            }
        }
        let now = started.elapsed();
        let mic_callbacks = inbox.shared.mic_callbacks.load(Ordering::Relaxed);
        if mic_callbacks != callbacks {
            (callbacks, mic_callback) = (mic_callbacks, Some(now));
        }
        let mic_lost = status.problems().iter().any(|said| said.starts_with("The microphone is not being recorded"));
        if failed.is_none() && !mic_lost && heard[slot(Track::Mic)].is_none() && now >= SILENCE_LIMIT {
            status.say(NO_MIC_AUDIO);
        }
        if failed.is_none() {
            for (was, (silent, problem)) in dropouts.iter_mut().zip(stream_problems(now, mic_callback, heard)) {
                if silent != *was {
                    if silent {
                        status.say(problem);
                    } else {
                        status.unsay(problem);
                    }
                    *was = silent;
                }
            }
        }
        if let Some((at, e)) = &failed
            && status.failed_at().is_none()
        {
            log::error!("recording stopped saving: {e:#}");
            status.say(&stopped_saving(e));
            *status.failed_at.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(*at);
        }
    }
    let duration = status.failed_at().unwrap_or_else(|| began().map_or(Duration::ZERO, Instant::elapsed));
    // A device clock can run a little ahead of ours; the longest track wins. After a failure
    // the tracks only need to match each other.
    let longest = mic.ogg.samples().max(system.ogg.samples());
    let end = if failed.is_some() { longest } else { position(duration).max(longest) };
    let (mic_stats, system_stats) = (mic.stats(), system.stats());
    for (track, what) in [(mic, "The microphone track"), (system, "The system audio track")] {
        if let Err(e) = track.finish(end) {
            // What was written before it stands, and is read back up to its last whole page.
            status.say(&format!("{what} couldn’t be finished, so its last second may be missing: {e:#}"));
        }
    }
    let mut problems = status.problems().clone();
    // Why it stopped early matters most, and only the first problem may be shown.
    problems.sort_by_key(|problem| !problem.starts_with("Recording stopped"));
    Ok(Recording { duration, mic: mic_stats, system: system_stats, problems })
}

/// Encodes one track, keeping its timeline locked to the wall clock.
///
/// Audio does not arrive continuously: a monitor stream can go quiet while
/// nothing plays, and devices come and go. Whenever a chunk arrives later
/// than the audio written so far accounts for, the hole is filled with
/// silence, so a timestamp means the same moment on both tracks.
struct TrackWriter<W: Sink> {
    ogg: OggOpusWriter<W>,
    peak: f32,
    level: f32,
}

impl<W: Sink> TrackWriter<W> {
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

    fn stats(&self) -> TrackStats {
        TrackStats { peak: self.peak }
    }

    fn sync(&mut self) -> std::io::Result<()> {
        self.ogg.sink().sync()
    }

    /// Pads the track with silence up to sample `end`, closes the file and syncs it to disk.
    fn finish(mut self, end: u64) -> Result<TrackStats> {
        let stats = self.stats();
        if end > self.ogg.samples() {
            self.ogg.push_silence(end - self.ogg.samples())?;
        }
        self.ogg.finish()?.sync()?;
        Ok(stats)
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

    impl Sink for Shared {
        fn sync(&mut self) -> std::io::Result<()> {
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
        let (tx, rx) = handoff(AUDIO_QUEUE);
        let started = Instant::now() - secs(1.0);
        tx.audio(Track::Mic, started + secs(0.5), loud(SECOND / 2));
        tx.problem("system audio is unavailable".into());
        drop(tx);

        let status = Status::default();
        let mic = TrackWriter::new(mic_out.clone()).unwrap();
        let system = TrackWriter::new(system_out.clone()).unwrap();
        let recording = write_tracks(rx, mic, system, started, &status, &|| None).unwrap();

        assert_eq!(mic_out.decode().len(), system_out.decode().len());
        assert!(recording.mic.has_audio());
        assert!(!recording.system.has_audio());
        assert_eq!(recording.problems, ["system audio is unavailable"]);
        assert!(f32::from_bits(status.meters.mic.load(Ordering::Relaxed)) > 0.4);
    }

    #[test]
    fn a_listener_hears_what_is_saved_and_is_told_what_it_missed() {
        let (tx, rx) = handoff(AUDIO_QUEUE);
        let started = Instant::now() - secs(10.0);
        tx.audio(Track::Mic, started + secs(1.0), loud(SECOND));
        // Two seconds later than the first chunk accounts for: the hole is saved as silence.
        tx.audio(Track::Mic, started + secs(4.0), loud(SECOND));
        // There is room for 2.5 s waiting: this second doesn't fit, and isn't copied.
        tx.audio(Track::System, started + secs(1.0), loud(SECOND));
        for _ in 0..3 {
            tx.audio(Track::System, started + secs(1.0), loud(SECOND / 10));
        }
        drop(tx);
        let (listener, hearing) = Listener::new(secs(2.5));
        let status = Status { listener: Some(listener), ..Status::default() };
        let (mic, system) =
            (TrackWriter::new(Shared::default()).unwrap(), TrackWriter::new(Shared::default()).unwrap());
        let recording = write_tracks(rx, mic, system, started, &status, &|| None).unwrap();
        assert!(recording.problems.is_empty(), "missing what it can't take is no problem: {:?}", recording.problems);
        let mut heard = Vec::new();
        while let Some(piece) = hearing.try_recv() {
            heard.push((piece.track, piece.end, piece.samples.len(), piece.missed));
            hearing.recycle(piece.samples);
        }
        let (s, tenth) = (SECOND as u64, SECOND as u64 / 10);
        assert_eq!(
            heard,
            [
                (Track::Mic, s, SECOND, 0),
                (Track::Mic, 4 * s, SECOND, 0),
                (Track::System, s + tenth, SECOND / 10, s),
                (Track::System, s + 2 * tenth, SECOND / 10, 0),
                (Track::System, s + 3 * tenth, SECOND / 10, 0),
            ],
            "where each piece ends in its track, silence included, and the second it missed"
        );
        assert_eq!(status.listener.as_ref().unwrap().gauge.queued.load(Ordering::Relaxed), 0, "all taken");
        assert_eq!(hearing.gauge.spare.lock().unwrap().len(), 5, "and the buffers are kept for reuse");
    }

    /// A disk that fills up after `room` bytes.
    struct Filling {
        out: Shared,
        room: usize,
    }

    impl Write for Filling {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.room < buf.len() {
                return Err(std::io::ErrorKind::StorageFull.into());
            }
            self.room -= buf.len();
            self.out.write(buf)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Sink for Filling {
        fn sync(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_full_disk_stops_the_recording_and_keeps_what_was_saved() {
        let send = |tx: &Events, started: Instant, seconds: std::ops::RangeInclusive<u32>| {
            for second in seconds {
                tx.audio(Track::Mic, started + secs(second as f64), loud(SECOND));
            }
        };
        // How much three seconds take, so the disk can fill up right after them.
        let measured = Shared::default();
        let mut track = TrackWriter::new(measured.clone()).unwrap();
        for second in 1..=3 {
            track.write(secs(second as f64), &loud(SECOND)).unwrap();
        }
        let room = measured.0.lock().unwrap().len();

        let (mic_out, system_out) = (Shared::default(), Shared::default());
        let mic = TrackWriter::new(Filling { out: mic_out.clone(), room }).unwrap();
        let system = TrackWriter::new(Filling { out: system_out.clone(), room: usize::MAX }).unwrap();
        let (tx, rx) = handoff(AUDIO_QUEUE);
        let started = Instant::now() - secs(10.0);
        let status = Arc::new(Status::default());
        let encoder = std::thread::spawn({
            let status = status.clone();
            move || write_tracks(rx, mic, system, started, &status, &|| None)
        });
        // Audio keeps coming after the disk fills up.
        send(&tx, started, 1..=8);
        let begun = Instant::now();
        while status.failed_at().is_none() && begun.elapsed() < secs(5.0) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let failed_at = status.failed_at().expect("the failure is known while still recording");
        assert_eq!(failed_at, secs(4.0));
        assert!(
            status.problems().iter().any(|p| p.starts_with("Recording stopped: the disk is full")),
            "{:?}",
            status.problems()
        );
        drop(tx);

        let recording = encoder.join().unwrap().expect("the recording still finishes");
        assert_eq!(recording.duration, failed_at);
        assert!(recording.problems[0].starts_with("Recording stopped"), "{:?}", recording.problems);
        assert!(recording.mic.has_audio());
        // The microphone track couldn't be finished, but all that reached the disk reads back.
        assert_eq!(mic_out.0.lock().unwrap().len(), room);
        let kept = mic_out.decode().len();
        assert!((SECOND * 3 / 2..3 * SECOND).contains(&kept), "{kept}");
        // The other track is finished as long as what the microphone had taken in.
        assert!(system_out.decode().len() >= kept);
    }

    #[test]
    fn a_microphone_sending_only_zeros_is_reported_until_it_sends_sound() {
        let run = |events: Vec<(f64, Vec<f32>)>| {
            let (tx, rx) = handoff(AUDIO_QUEUE);
            let started = Instant::now() - secs(65.0);
            for (at, samples) in events {
                tx.audio(Track::Mic, started + secs(at), samples);
            }
            drop(tx);
            let mic = TrackWriter::new(Shared::default()).unwrap();
            let system = TrackWriter::new(Shared::default()).unwrap();
            write_tracks(rx, mic, system, started, &Status::default(), &|| None).unwrap().problems
        };
        let zeros = |at: f64| (at, vec![0.0; SECOND / 10]);
        assert_eq!(run((1..=640).map(|i| zeros(i as f64 / 10.0)).collect()), [NO_MIC_AUDIO]);
        // Sound now and then is enough, however quiet.
        let mut quiet: Vec<_> = (1..=640).map(|i| zeros(i as f64 / 10.0)).collect();
        quiet[400].1[7] = 1e-6;
        assert!(run(quiet).is_empty());
    }

    #[test]
    fn the_call_can_drop_out_while_muted_microphone_callbacks_are_still_arriving() {
        let problems = |now, mic: Option<f64>, heard_at: Option<f64>| {
            stream_problems(secs(now), mic.map(secs), [None, heard_at.map(secs)])
                .into_iter()
                .filter_map(|(active, problem)| active.then_some(problem))
                .collect::<Vec<_>>()
        };
        assert!(problems(120.99, Some(120.0), Some(1.0)).is_empty());
        assert!(problems(121.0, Some(120.0), None).is_empty(), "the call was never heard");
        assert_eq!(problems(121.0, Some(120.0), Some(1.0)), [CALL_DROPPED]);
        assert_eq!(problems(121.0, Some(1.0), Some(1.0)), [MIC_STREAM_STOPPED]);
        assert!(problems(121.0, Some(120.0), Some(120.0)).is_empty());

        let (events, inbox) = handoff(0);
        events.audio(Track::Mic, Instant::now(), vec![0.0; 48]);
        assert_eq!(inbox.shared.mic_callbacks.load(Ordering::Relaxed), 1, "zeros count even if the queue is full");
    }

    #[test]
    fn a_pending_capture_does_not_save_samples_before_it_attaches() {
        let (events, inbox) = handoff_with_pause(2, true);
        let before = Instant::now();
        events.audio(Track::Mic, before, vec![0.5]);
        assert!(inbox.audio.try_recv().is_err());
        let attached = before + Duration::from_millis(1);
        inbox.shared.begin.as_ref().unwrap().set(attached).unwrap();
        events.audio(Track::System, before, vec![0.5]);
        events.audio(Track::Mic, attached, vec![0.25]);
        let chunk = inbox.audio.try_recv().unwrap();
        assert_eq!(chunk.track, Track::Mic);
        assert_eq!(chunk.samples, [0.25]);
        assert!(inbox.audio.try_recv().is_err());
    }

    /// Records real devices for three seconds while something plays. `scripts/real-test.sh`
    /// plays a tone into a silent sink and points `PIPEWIRE_NODE` at it.
    #[test]
    #[ignore = "needs a tone playing into PIPEWIRE_NODE; run scripts/real-test.sh"]
    fn a_real_recording_hears_what_plays() {
        let dir = tempfile::tempdir().unwrap();
        let capture = Capture::start(dir.path(), None).unwrap();
        std::thread::sleep(secs(3.0));
        assert!(!capture.failed());
        let recording = capture.stop().unwrap();
        println!("problems: {:?}", recording.problems);
        assert!(recording.mic.has_audio() || recording.system.has_audio(), "{recording:?}");
        assert!(recording.duration >= secs(2.9), "{:?}", recording.duration);
        let mic = crate::audio::read_ogg_opus(&dir.path().join(MIC_TRACK)).unwrap();
        let system = crate::audio::read_ogg_opus(&dir.path().join(SYSTEM_TRACK)).unwrap();
        assert_eq!(mic.len(), system.len(), "both tracks span the recording");
    }

    /// Records from the source named in `RUNOLA_TEST_MIC` for six seconds, during which
    /// `scripts/real-test.sh` removes it.
    #[test]
    #[ignore = "needs a source that goes away part-way; run scripts/real-test.sh"]
    fn a_chosen_microphone_that_goes_away_is_swapped_for_the_default() {
        let Ok(chosen) = std::env::var("RUNOLA_TEST_MIC") else { return eprintln!("RUNOLA_TEST_MIC isn't set") };
        let dir = tempfile::tempdir().unwrap();
        let capture = Capture::start(dir.path(), Some(&chosen)).unwrap();
        let mut said = Vec::new();
        for _ in 0..60 {
            std::thread::sleep(secs(0.1));
            for problem in capture.problems() {
                if !said.contains(&problem) {
                    println!("{:.1}s: {problem}", capture.elapsed().as_secs_f32());
                    said.push(problem);
                }
            }
        }
        let recording = capture.stop().unwrap();
        assert!(said.iter().any(|p| p.contains("was disconnected")), "{said:?}");
        let mic = crate::audio::read_ogg_opus(&dir.path().join(MIC_TRACK)).unwrap();
        assert!(rms(&mic[SECOND / 2..SECOND * 3 / 2]) > 0.05, "the chosen microphone was heard before it went");
        assert!(recording.duration >= secs(5.9));
        assert_eq!(mic.len(), crate::audio::read_ogg_opus(&dir.path().join(SYSTEM_TRACK)).unwrap().len());
    }

    #[test]
    fn a_nearly_full_disk_is_refused_before_recording() {
        let dir = Path::new("/somewhere");
        let refused = ensure_room(dir, |_| Ok(150_000_000)).unwrap_err();
        assert!(format!("{refused:#}").contains("only 150 MB of disk space is left"), "{refused:#}");
        assert!(ensure_room(dir, |_| Ok(5_000_000_000)).is_ok());
        assert!(ensure_room(dir, |_| Err(std::io::ErrorKind::Unsupported.into())).is_ok(), "unknown is not refused");
        assert!(free_space(&std::env::temp_dir()).unwrap() > 0);
    }

    #[test]
    fn recovery_keeps_a_track_up_to_where_it_is_damaged() {
        let dir = tempfile::tempdir().unwrap();
        for (name, seconds) in [(MIC_TRACK, 6), (SYSTEM_TRACK, 2)] {
            let mut track = TrackWriter::new(File::create(dir.path().join(name)).unwrap()).unwrap();
            track.write(secs(seconds as f64), &loud(seconds * SECOND)).unwrap();
            track.finish(0).unwrap();
        }
        let path = dir.path().join(MIC_TRACK);
        let mut bytes = std::fs::read(&path).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 0xff;
        std::fs::write(&path, bytes).unwrap();

        let recording = recover(dir.path()).unwrap();
        assert!(recording.mic.has_audio() && recording.system.has_audio());
        assert!((secs(2.0)..secs(4.0)).contains(&recording.duration), "{:?}", recording.duration);
        assert_eq!(recording.problems.len(), 1, "{:?}", recording.problems);
        assert!(
            recording.problems[0].starts_with("The microphone track is damaged from 0:0"),
            "{:?}",
            recording.problems
        );
    }

    /// A sink held on its first write after arming, until the test releases it.
    struct Stalling {
        armed: Arc<std::sync::atomic::AtomicBool>,
        pause: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
        out: Shared,
    }

    impl Write for Stalling {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.armed.load(Ordering::SeqCst)
                && let Some((entered, resume)) = self.pause.take()
            {
                let _ = entered.send(());
                // Dropping the test's sender also releases the writer if an assertion fails.
                let _ = resume.recv();
            }
            self.out.write(buf)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Sink for Stalling {
        fn sync(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_stalled_disk_holds_back_a_bounded_queue_and_the_gap_becomes_silence() {
        let (tx, rx) = handoff(64);
        let started = Instant::now();
        let status = Arc::new(Status::default());
        let out = Shared::default();
        let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (entered_tx, entered_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let system =
            TrackWriter::new(Stalling { armed: armed.clone(), pause: Some((entered_tx, resume_rx)), out: out.clone() })
                .unwrap();
        let mic = TrackWriter::new(Stalling { armed: armed.clone(), pause: None, out: Shared::default() }).unwrap();
        // The headers are written; hold the first audio page, independently of OS scheduling.
        armed.store(true, Ordering::SeqCst);
        let encoder = {
            let status = status.clone();
            std::thread::spawn(move || write_tracks(rx, mic, system, started, &status, &|| None))
        };
        tx.audio(Track::System, started + secs(2.0), loud(2 * SECOND));
        entered_rx.recv_timeout(Duration::from_secs(10)).expect("the encoder reached the stalled sink");

        // The encoder cannot drain the queue: exactly 64 of these 1,000 chunks fit.
        for i in 1..=1000u64 {
            let mut samples = tx.buffer(Track::System);
            samples.extend(loud(480));
            tx.audio(Track::System, started + Duration::from_millis(2000 + i * 10), samples);
        }
        assert_eq!(tx.shared.dropped[1].load(Ordering::Relaxed), (1000 - 64) * 480);
        resume_tx.send(()).unwrap();
        // Wait for room to represent audio arriving after saving recovers. This last chunk
        // makes the gap visible without relying on wall-clock time or a trailing pad.
        tx.audio.send(Chunk { track: Track::System, at: started + secs(13.0), samples: loud(SECOND) }).unwrap();
        drop(tx);
        let recording = encoder.join().unwrap().unwrap();
        assert!(recording.problems.iter().any(|p| p == FELL_BEHIND), "{:?}", recording.problems);
        let audio = out.decode();
        assert!(audio.len() >= 13 * SECOND, "{} samples", audio.len());
        assert!(rms(&audio[SECOND / 2..SECOND]) > 0.2, "audio before the stall is kept");
        assert!(rms(&audio[3 * SECOND..11 * SECOND]) < 0.01, "the dropped audio is silence");
        assert!(rms(&audio[12 * SECOND + SECOND / 2..13 * SECOND]) > 0.2, "audio resumes at the right time");
    }
}

/// The slow-sink benchmark of `docs/benchmarks/README.md`: the same scenario as the baseline's
/// measurement patch, against the bounded handoff.
#[cfg(test)]
mod bench_slow_sink {
    use super::*;

    struct Stalling(Instant, Duration);
    impl Write for Stalling {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            // Every write between half a second in and the end of the stall waits for its end.
            let e = self.0.elapsed();
            if e >= Duration::from_millis(500) && e < self.1 {
                std::thread::sleep(self.1 - e);
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Sink for Stalling {
        fn sync(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn rss_kb() -> usize {
        let s = std::fs::read_to_string("/proc/self/status").unwrap();
        s.lines().find_map(|l| l.strip_prefix("VmRSS:")).unwrap().trim().trim_end_matches(" kB").parse().unwrap()
    }

    #[test]
    #[ignore = "a benchmark; run with --ignored --nocapture"]
    fn slow_sink_memory() {
        let seconds = 120usize;
        let stall = Duration::from_millis(3500);
        let (tx, rx) = handoff(AUDIO_QUEUE);
        let shared = tx.shared.clone();
        let started = Instant::now();
        let mic = TrackWriter::new(Stalling(started, stall)).unwrap();
        let system = TrackWriter::new(Stalling(started, stall)).unwrap();
        let status = Arc::new(Status::default());
        let before = rss_kb();
        let peak = Arc::new(std::sync::atomic::AtomicUsize::new(before));
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let sampler = {
            let (peak, done) = (peak.clone(), done.clone());
            std::thread::spawn(move || {
                while !done.load(Ordering::Relaxed) {
                    peak.fetch_max(rss_kb(), Ordering::Relaxed);
                    std::thread::sleep(Duration::from_millis(1));
                }
            })
        };
        let encoder = {
            let status = status.clone();
            std::thread::spawn(move || write_tracks(rx, mic, system, started, &status, &|| None))
        };
        let dropped = std::sync::atomic::AtomicU64::new(0);
        // 10 ms chunks on both tracks, at 50 times real time, stamped on the recording's own clock.
        for i in 1..=seconds * 100 {
            let at = started + Duration::from_millis(i as u64 * 10);
            for track in [Track::Mic, Track::System] {
                let mut samples = tx.buffer(track);
                samples.extend((0..480).map(|n| ((i * 480 + n) as f32 * 0.05).sin() * 0.3));
                let before = shared.dropped[slot(track)].load(Ordering::Relaxed);
                tx.audio(track, at, samples);
                if shared.dropped[slot(track)].load(Ordering::Relaxed) > before {
                    dropped.fetch_add(1, Ordering::Relaxed);
                }
            }
            std::thread::sleep(Duration::from_micros(200));
        }
        drop(tx);
        let recording = encoder.join().unwrap().unwrap();
        done.store(true, Ordering::Relaxed);
        sampler.join().unwrap();
        println!(
            "{{\"scenario\": \"audio\", \"name\": \"slow sink, {seconds} s of two tracks at 50x real time, 3 s stall\", \"peak_rss_over_start_mb\": {:.1}, \"dropped_chunks\": {}, \"duration_s\": {:.2}, \"problems\": {:?}}}",
            (peak.load(Ordering::Relaxed) - before) as f64 / 1024.0,
            dropped.load(Ordering::Relaxed),
            recording.duration.as_secs_f64(),
            recording.problems
        );
    }
}
