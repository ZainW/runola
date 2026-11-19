//! A rough transcript while the call is still on, for those who turn it on in Settings.
//!
//! Parakeet hears each track in short overlapping windows on a thread of its own, at the lowest
//! priority there is, and the windows are stitched where they overlap. There is no telling voices
//! apart: what the microphone heard is "you", and the rest is everyone else.
//!
//! What it hears is only shown. It is held in memory while the call is on and let go when it
//! ends: it is never saved, never sent anywhere, and the notes are never written from it. Once
//! the call ends the meeting is transcribed in full, with speakers, exactly as it is without
//! this, and that transcript is the one kept.
//!
//! The recording always comes first. The audio reaches this through a [`Listener`] that drops
//! what doesn't fit rather than wait, and when the windows can't keep up with the call the
//! oldest audio not yet heard is skipped, so the text stays near the present.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use transcribe_cpp::{CancelToken, Model, RunOptions, Session, SessionOptions};

use super::{Downsampler, FRAME, Word, models, quiet_the_library};
use crate::audio::SPEECH_RATE;
use crate::capture::{Heard, Listener, Track};

/// How the audio is cut into windows, in samples at 16 kHz.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Windows {
    /// How far each window moves the transcript on.
    pub hop: usize,
    /// How much of each window is shared with the next. Words are taken from the window where
    /// they are furthest from an edge, so a word cut in two by one window is whole in the other.
    pub overlap: usize,
    /// Audio waiting to be heard beyond this is skipped.
    pub backlog: usize,
}

impl Windows {
    /// Windows of 8 s, every 5 s: text appears 6 to 11 seconds after it is said, and each second
    /// of the call is heard 1.6 times over. On five minutes of speech (`real_speech_heard_live`)
    /// that came to about a fifth of one core, with 1% of the words different from the same
    /// speech transcribed whole. Windows end to end, without overlap, cost a little less and
    /// made up words at the seams; 4 s windows lost a fifth of the words; 12 s windows were as
    /// good, but slower to show anything.
    pub const DEFAULT: Windows = Windows {
        hop: 5 * SPEECH_RATE as usize,
        overlap: 3 * SPEECH_RATE as usize,
        backlog: 20 * SPEECH_RATE as usize,
    };

    fn length(&self) -> usize {
        self.hop + self.overlap
    }
}

/// How the rough transcript is getting on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// The models aren't here yet and are being downloaded: how far, in percent, once known.
    GettingModels(Option<u8>),
    /// Loading the model.
    Starting,
    Listening,
    /// It stopped; the recording goes on.
    Failed(String),
}

/// A run of speech from one side of the call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// Said into your microphone, rather than heard from the computer.
    pub you: bool,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// The rough transcript so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub state: State,
    /// In the order they were said.
    pub lines: Vec<Line>,
    /// Some of the call was skipped to keep up.
    pub skipped: bool,
    /// Goes up whenever anything above changes.
    pub revision: u64,
}

struct Shared {
    now: Mutex<Snapshot>,
    stopped: AtomicBool,
    /// Ends a window being heard when the call ends.
    cancel: CancelToken,
}

impl Shared {
    fn change(&self, change: impl FnOnce(&mut Snapshot)) {
        let mut now = self.now.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        change(&mut now);
        now.revision += 1;
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Relaxed)
    }
}

/// A rough transcript being made. Dropping it stops it, as [`LiveTranscript::stop`] does.
pub struct LiveTranscript {
    shared: Arc<Shared>,
    listener: Listener,
}

/// Pieces of audio that may wait for the transcriber: about 20 seconds of both tracks.
const QUEUE: usize = 1024;

impl LiveTranscript {
    /// Starts listening, with Parakeet from the models in `dir`, downloading them first if they
    /// aren't there. Recording doesn't wait for any of it: give the recording [`Self::listener`].
    pub fn start(dir: PathBuf) -> Result<LiveTranscript> {
        let (listener, heard) = Listener::new(QUEUE);
        let shared = Arc::new(Shared {
            now: Mutex::new(Snapshot { state: State::Starting, lines: Vec::new(), skipped: false, revision: 0 }),
            stopped: AtomicBool::new(false),
            cancel: CancelToken::new(),
        });
        let worker = shared.clone();
        std::thread::Builder::new()
            .name("runola-live".into())
            .spawn(move || {
                lowest_priority();
                if let Err(e) = listen(&dir, heard, &worker)
                    && !worker.stopped()
                {
                    log::warn!("the rough transcript stopped: {e:#}");
                    worker.change(|now| now.state = State::Failed(format!("{e:#}")));
                }
            })
            .context("starting the rough transcript")?;
        Ok(LiveTranscript { shared, listener })
    }

    /// What the recording offers its audio to.
    pub fn listener(&self) -> Listener {
        self.listener.clone()
    }

    /// The rough transcript, if anything has changed since `revision`.
    pub fn snapshot(&self, revision: Option<u64>) -> Option<Snapshot> {
        let now = self.shared.now.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (Some(now.revision) != revision).then(|| now.clone())
    }

    /// Stops listening, without waiting: a window being heard is abandoned, the model goes once
    /// it is, and what was heard goes with it. A download under way carries on to the end, since
    /// the full transcript wants the same models.
    pub fn stop(self) {}
}

impl Drop for LiveTranscript {
    fn drop(&mut self) {
        self.shared.stopped.store(true, Ordering::Relaxed);
        self.shared.cancel.cancel();
    }
}

/// Makes the calling thread, and the threads it starts from now on, give way to everything
/// else, the recording and the window included.
fn lowest_priority() {
    #[cfg(target_os = "linux")]
    {
        let tid = unsafe { libc::gettid() };
        if unsafe { libc::setpriority(libc::PRIO_PROCESS, tid as libc::id_t, 19) } != 0 {
            log::warn!("couldn't lower the rough transcript's priority: {}", std::io::Error::last_os_error());
        }
    }
    #[cfg(target_os = "macos")]
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
}

/// Fetches the models if need be, loads Parakeet, and hears the call until it ends.
fn listen(dir: &Path, heard: Receiver<Heard>, shared: &Shared) -> Result<()> {
    if !models::present(dir, &models::PARAKEET) {
        shared.change(|now| now.state = State::GettingModels(None));
    }
    let mut shown = None;
    let paths = models::ensure(dir, &models::PARAKEET, &mut |got, of| {
        let percent = (got * 100 / of.max(1)).min(100) as u8;
        if shown != Some(percent) {
            shown = Some(percent);
            shared.change(|now| now.state = State::GettingModels(Some(percent)));
        }
    })?;
    if shared.stopped() {
        return Ok(());
    }
    shared.change(|now| now.state = State::Starting);
    quiet_the_library();
    let model = Model::load(&paths.recogniser).context("loading Parakeet")?;
    let mut parakeet = Parakeet::new(&model, &shared.cancel)?;
    // What was said while the models came is too old to be worth hearing now.
    while heard.try_recv().is_ok() {}
    shared.change(|now| now.state = State::Listening);
    run(heard, &mut parakeet, Windows::DEFAULT, shared)
}

/// Something that hears a window: the words in it, timed from its start.
trait Hear {
    fn hear(&mut self, pcm: &[f32]) -> Result<Vec<Word>>;
}

struct Parakeet {
    session: Session,
    options: RunOptions,
}

impl Parakeet {
    fn new(model: &Model, cancel: &CancelToken) -> Result<Parakeet> {
        // A few threads, not every core: the full transcript later wants them all, but now the
        // call, and whatever else you are doing, comes first.
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 4).clamp(2, 4);
        let mut session =
            model.session_with(&SessionOptions { n_threads: threads as i32, ..SessionOptions::default() })?;
        session.set_cancel_token(cancel);
        Ok(Parakeet { session, options: RunOptions::default() })
    }
}

impl Hear for Parakeet {
    fn hear(&mut self, pcm: &[f32]) -> Result<Vec<Word>> {
        let heard = self.session.run(pcm, &self.options)?;
        Ok(heard
            .words
            .iter()
            .map(|w| Word {
                text: w.text.trim().to_owned(),
                start_ms: w.t0_ms.max(0) as u64,
                end_ms: w.t1_ms.max(0) as u64,
            })
            .filter(|w| !w.text.is_empty())
            .collect())
    }
}

/// Hears both tracks as their audio arrives, until the recording stops sending it.
fn run(heard: Receiver<Heard>, ears: &mut dyn Hear, windows: Windows, shared: &Shared) -> Result<()> {
    let mut tracks = [Side::new(true), Side::new(false)];
    let side = |track: Track| match track {
        Track::Mic => 0,
        Track::System => 1,
    };
    let mut open = true;
    while open && !shared.stopped() {
        // Waits only when there is nothing to hear.
        let ready = tracks.iter().any(|t| t.next(&windows).is_some());
        let first = if ready {
            heard.try_recv().ok()
        } else {
            match heard.recv_timeout(Duration::from_millis(250)) {
                Ok(piece) => Some(piece),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => {
                    open = false;
                    None
                }
            }
        };
        for piece in first.into_iter().chain(heard.try_iter()) {
            tracks[side(piece.track)].push(piece.end, &piece.samples);
        }
        let mut skipped = false;
        for track in &mut tracks {
            skipped |= track.catch_up(&windows);
        }
        if skipped {
            shared.change(|now| now.skipped = true);
        }
        // The side furthest behind goes first, so the two stay in step.
        let Some(i) = (0..2).filter(|&i| tracks[i].next(&windows).is_some()).min_by_key(|&i| tracks[i].done) else {
            continue;
        };
        let track = &mut tracks[i];
        let window = track.next(&windows).expect("chosen for being ready");
        let pcm = track.pcm(&window);
        let words = if !has_speech(pcm) {
            Vec::new()
        } else {
            match ears.hear(pcm) {
                Ok(words) => words,
                Err(_) if shared.stopped() => return Ok(()),
                Err(e) => return Err(e).context("hearing the call"),
            }
        };
        let kept = track.stitch.keep(words, &window);
        track.finish(&window, &windows);
        if !kept.is_empty() {
            let you = track.you;
            shared.change(|now| add(&mut now.lines, you, kept));
        }
    }
    Ok(())
}

/// Whether anyone may be speaking in a window: a fifth of a second, all told, louder than a quiet
/// room (-40 dBFS). Most windows of a call are one side listening, and silence costs as much to
/// hear as words.
fn has_speech(pcm: &[f32]) -> bool {
    const LOUD: f32 = 0.01;
    let loud =
        pcm.chunks(FRAME).filter(|frame| frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32 > LOUD * LOUD);
    loud.count() >= 7
}

/// The span a window covers, and the part of it whose words it keeps, in samples at 16 kHz
/// from the start of the track.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Window {
    start: usize,
    end: usize,
    /// Words that fall between these are this window's; those before were the last one's.
    keep_from: usize,
    keep_to: usize,
}

/// One side of the call: its audio at 16 kHz since the last window, and how far it is heard.
struct Side {
    you: bool,
    /// Where the next audio should start in the track, at 48 kHz.
    next_48k: u64,
    down: Downsampler,
    /// Audio from `origin` on.
    pcm: Vec<f32>,
    origin: usize,
    /// Everything before this has been heard (or skipped).
    done: usize,
    stitch: Stitch,
}

/// A hole in the audio longer than this (a minute) isn't filled with silence to be heard: the
/// side starts again after it.
const LONGEST_HOLE: u64 = 60 * crate::audio::SAMPLE_RATE as u64;

impl Side {
    fn new(you: bool) -> Side {
        Side {
            you,
            next_48k: 0,
            down: Downsampler::default(),
            pcm: Vec::new(),
            origin: 0,
            done: 0,
            stitch: Stitch::default(),
        }
    }

    /// Audio that ends `end` samples into the track, at 48 kHz.
    fn push(&mut self, end: u64, samples: &[f32]) {
        let start = end.saturating_sub(samples.len() as u64);
        if start > self.next_48k + LONGEST_HOLE {
            // Begins afresh where this audio does.
            let at = (start / 3) as usize;
            (self.down, self.pcm, self.origin, self.done) = (Downsampler::default(), Vec::new(), at, at);
        } else if start > self.next_48k {
            // Silence was saved here; it is heard as silence.
            let mut hole = start - self.next_48k;
            let quiet = [0.0f32; 4800];
            while hole > 0 {
                let n = hole.min(quiet.len() as u64) as usize;
                self.down.push(&quiet[..n], &mut self.pcm);
                hole -= n as u64;
            }
        }
        // Audio from before where this side has got to (there is none, but a clock is a clock).
        let skip = self.next_48k.saturating_sub(start).min(samples.len() as u64) as usize;
        self.down.push(&samples[skip..], &mut self.pcm);
        self.next_48k = self.next_48k.max(end);
    }

    fn heard_to(&self) -> usize {
        self.origin + self.pcm.len()
    }

    /// The next window, once all of it has arrived.
    fn next(&self, windows: &Windows) -> Option<Window> {
        let half = windows.overlap / 2;
        let end = self.done + windows.hop + half;
        (self.heard_to() >= end).then(|| Window {
            start: end.saturating_sub(windows.length()).max(self.origin),
            end,
            keep_from: self.done,
            keep_to: self.done + windows.hop,
        })
    }

    fn pcm(&self, window: &Window) -> &[f32] {
        &self.pcm[window.start - self.origin..window.end - self.origin]
    }

    /// Moves past a window, and lets go of the audio no later window needs.
    fn finish(&mut self, window: &Window, windows: &Windows) {
        self.done = window.keep_to;
        let keep = self.done.saturating_sub(windows.overlap / 2).max(self.origin);
        self.pcm.drain(..keep - self.origin);
        self.origin = keep;
    }

    /// Skips audio not yet heard when there is more of it than the backlog allows, keeping the
    /// latest. Says whether it skipped any.
    fn catch_up(&mut self, windows: &Windows) -> bool {
        let waiting = self.heard_to().saturating_sub(self.done);
        if waiting <= windows.backlog {
            return false;
        }
        // Leaves one window's worth, so the next window is ready at once.
        let to = self.heard_to() - windows.hop - windows.overlap / 2;
        log::warn!("the rough transcript fell behind: skipping {} s", (to - self.done) / SPEECH_RATE as usize);
        self.done = to;
        self.stitch.restart();
        let keep = to.saturating_sub(windows.overlap / 2).max(self.origin);
        self.pcm.drain(..keep - self.origin);
        self.origin = keep;
        true
    }
}

/// Puts the words of overlapping windows together, each once.
#[derive(Default)]
struct Stitch {
    /// The last word kept.
    last: Option<Word>,
    /// What the last window heard past its share, which the next window should hear again.
    tail: Vec<Word>,
}

impl Stitch {
    /// The words of `window` (timed from its start) that are its to keep, timed from the start
    /// of the track. A window keeps the words whose middle falls before the end of its share,
    /// so a word the window's end cuts short is left to the next one, which hears it whole.
    /// It starts after the last word kept, rather than at the start of its share, so a word
    /// the two windows time either side of the seam isn't lost; it reaches no further back than
    /// half its overlap, where the window's own start may have cut a word short.
    ///
    /// Parakeet sometimes hears nothing of the first seconds of a window that starts in the
    /// middle of a sentence. What the window before heard there fills the hole, up to where
    /// this one picks up. Should both windows hear a word across the seam, it is kept once.
    fn keep(&mut self, words: Vec<Word>, window: &Window) -> Vec<Word> {
        let ms = |samples: usize| super::samples_to_ms(samples);
        let (offset, share, to) = (ms(window.start), ms(window.keep_from), ms(window.keep_to));
        let reach = share.saturating_sub((share - offset) / 2);
        let from = self.last.as_ref().map_or(share, |last| last.end_ms.clamp(reach, share));
        let middle = |w: &Word| (w.start_ms + w.end_ms) / 2;
        let (mine, tail): (Vec<Word>, Vec<Word>) = words
            .into_iter()
            .map(|w| Word { text: w.text, start_ms: offset + w.start_ms, end_ms: offset + w.end_ms })
            .filter(|w| middle(w) >= from)
            .partition(|w| middle(w) < to);
        let mut before = std::mem::replace(&mut self.tail, tail);
        before.truncate(missed(&before, &mine));
        let mut kept: Vec<Word> = before.into_iter().filter(|w| middle(w) < to).chain(mine).collect();
        if let (Some(last), Some(first)) = (&self.last, kept.first())
            && same_word(&last.text, &first.text)
            && first.start_ms < last.end_ms + 300
        {
            kept.remove(0);
        }
        if let Some(word) = kept.last() {
            self.last = Some(Word { text: word.text.clone(), start_ms: word.start_ms, end_ms: word.end_ms });
        }
        kept
    }

    /// Forgets where it had got to, after audio is skipped.
    fn restart(&mut self) {
        (self.last, self.tail) = (None, Vec::new());
    }
}

/// How many of the words the last window heard past its share this one missed: those before
/// the first word it heard. If it heard one of them, it picked up there; if it heard none,
/// those that end before its first word.
fn missed(tail: &[Word], heard: &[Word]) -> usize {
    let Some(first) = heard.first() else { return tail.len() };
    match tail.iter().position(|w| same_word(&w.text, &first.text) && w.start_ms.abs_diff(first.start_ms) < 1000) {
        Some(at) => at,
        None => tail.iter().take_while(|w| w.end_ms <= first.start_ms + 100).count(),
    }
}

fn same_word(a: &str, b: &str) -> bool {
    let bare = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    bare(a) == bare(b)
}

/// A pause longer than this (1.5 s) starts a new line.
const PAUSE_MS: u64 = 1500;
/// A line this long ends at the end of its next sentence.
const LONG_LINE: usize = 280;

/// Adds one side's words to the lines, which stay in the order things were said. A word joins
/// that side's last line unless there was a pause, the other side spoke in between, or the line
/// has run long; else it starts a line of its own.
fn add(lines: &mut Vec<Line>, you: bool, words: Vec<Word>) {
    for word in words {
        let last = lines.iter().rposition(|line| line.you == you);
        let joins = last.is_some_and(|i| {
            let line = &lines[i];
            let finished = line.text.ends_with(['.', '?', '!']) && line.text.len() > LONG_LINE;
            word.start_ms.saturating_sub(line.end_ms) < PAUSE_MS
                && !finished
                && !lines[i + 1..].iter().any(|other| other.start_ms <= word.start_ms)
        });
        match last.filter(|_| joins) {
            Some(i) => {
                let line = &mut lines[i];
                line.text.push(' ');
                line.text.push_str(&word.text);
                line.end_ms = line.end_ms.max(word.end_ms);
            }
            None => {
                let at = lines.partition_point(|line| line.start_ms <= word.start_ms);
                lines.insert(at, Line { you, start_ms: word.start_ms, end_ms: word.end_ms, text: word.text });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    const SECOND: usize = SPEECH_RATE as usize;

    fn word(text: &str, start_ms: u64, end_ms: u64) -> Word {
        Word { text: text.into(), start_ms, end_ms }
    }

    fn texts(words: &[Word]) -> Vec<&str> {
        words.iter().map(|w| w.text.as_str()).collect()
    }

    /// Small windows, so the arithmetic is easy to follow: 3 s each, every 2 s.
    const SMALL: Windows = Windows { hop: 2 * SECOND, overlap: SECOND, backlog: 10 * SECOND };

    #[test]
    fn windows_overlap_and_their_shares_cover_the_track_once() {
        let mut side = Side::new(true);
        side.push(3 * 10 * SECOND as u64, &vec![0.0; 3 * 10 * SECOND]);
        let mut shares = Vec::new();
        let mut spans = Vec::new();
        while let Some(window) = side.next(&SMALL) {
            assert_eq!(side.pcm(&window).len(), window.end - window.start);
            shares.push(window.keep_from..window.keep_to);
            spans.push(window.start..window.end);
            side.finish(&window, &SMALL);
        }
        let s = |at: f32| (at * SECOND as f32) as usize;
        assert_eq!(
            spans[..3],
            [0..s(2.5), s(1.5)..s(4.5), s(3.5)..s(6.5)],
            "half a second past each share, both sides"
        );
        assert_eq!(shares[..3], [0..s(2.0), s(2.0)..s(4.0), s(4.0)..s(6.0)]);
        assert!(shares.windows(2).all(|pair| pair[0].end == pair[1].start), "no gaps between shares, no overlap");
        assert_eq!(side.done, s(8.0), "the last 2 s wait until the window past them has arrived");
        assert!(side.pcm.len() <= s(2.5), "audio already heard is let go: {}", side.pcm.len());
    }

    #[test]
    fn a_word_cut_by_one_window_is_taken_whole_from_the_next() {
        let mut stitch = Stitch::default();
        let first = Window { start: 0, end: 5 * SECOND / 2, keep_from: 0, keep_to: 2 * SECOND };
        // "seam" runs 1.8 s to 2.6 s: this window ends at 2.5 s, so it hears only "sea".
        let heard = vec![word("hello", 200, 600), word("there", 700, 1500), word("sea", 1800, 2500)];
        assert_eq!(texts(&stitch.keep(heard, &first)), ["hello", "there"], "the fragment's middle is past the share");
        let second = Window { start: 3 * SECOND / 2, end: 9 * SECOND / 2, keep_from: 2 * SECOND, keep_to: 4 * SECOND };
        // Timed from 1.5 s: the end of "there" is a fragment here, past the window's left edge.
        let heard = vec![word("ere", 0, 100), word("seam", 300, 1100), word("again", 1300, 2000)];
        let kept = stitch.keep(heard, &second);
        assert_eq!(texts(&kept), ["seam", "again"]);
        assert_eq!((kept[0].start_ms, kept[0].end_ms), (1800, 2600), "timed from the start of the track");
    }

    #[test]
    fn a_word_timed_either_side_of_the_seam_is_kept_by_one_window() {
        let mut stitch = Stitch::default();
        let first = Window { start: 0, end: 5 * SECOND / 2, keep_from: 0, keep_to: 2 * SECOND };
        // Its middle is just past this window's share...
        assert_eq!(texts(&stitch.keep(vec![word("there", 700, 1500), word("edge", 1900, 2200)], &first)), ["there"]);
        let second = Window { start: 3 * SECOND / 2, end: 9 * SECOND / 2, keep_from: 2 * SECOND, keep_to: 4 * SECOND };
        // ...and just before this one's, as the next window times it.
        assert_eq!(
            texts(&stitch.keep(vec![word("edge", 200, 600), word("case", 700, 1100)], &second)),
            ["edge", "case"]
        );
    }

    #[test]
    fn words_a_window_misses_at_its_start_come_from_the_one_before() {
        let mut stitch = Stitch::default();
        let first = Window { start: 0, end: 5 * SECOND / 2, keep_from: 0, keep_to: 2 * SECOND };
        let heard =
            vec![word("to", 1200, 1400), word("learn", 1500, 1900), word("how", 2000, 2150), word("to", 2150, 2300)];
        assert_eq!(texts(&stitch.keep(heard, &first)), ["to", "learn"]);
        let second = Window { start: 3 * SECOND / 2, end: 9 * SECOND / 2, keep_from: 2 * SECOND, keep_to: 4 * SECOND };
        // Hears nothing until 2.6 s: "how to" comes from the first window.
        let kept = stitch.keep(vec![word("do", 1100, 1300), word("this.", 1300, 1700)], &second);
        assert_eq!(texts(&kept), ["how", "to", "do", "this."]);
        // One that does hear them keeps its own.
        let mut stitch = Stitch::default();
        let heard = vec![word("learn", 1500, 1900), word("how", 2000, 2150), word("to", 2150, 2300)];
        stitch.keep(heard, &first);
        let kept = stitch.keep(vec![word("how", 550, 700), word("to", 700, 850), word("do", 900, 1100)], &second);
        assert_eq!(texts(&kept), ["how", "to", "do"]);
        assert_eq!(kept[0].start_ms, 2050, "as this window timed it");
        assert_eq!(missed(&[], &[]), 0);
    }

    #[test]
    fn a_word_both_windows_claim_is_kept_once() {
        let mut stitch = Stitch::default();
        let first = Window { start: 0, end: 5 * SECOND / 2, keep_from: 0, keep_to: 2 * SECOND };
        assert_eq!(texts(&stitch.keep(vec![word("ship", 1500, 1980)], &first)), ["ship"]);
        let second = Window { start: 3 * SECOND / 2, end: 9 * SECOND / 2, keep_from: 2 * SECOND, keep_to: 4 * SECOND };
        // Timed a little later this time, so its middle falls in this window's share too.
        let kept = stitch.keep(vec![word("Ship,", 480, 560), word("Friday", 600, 1000)], &second);
        assert_eq!(texts(&kept), ["Friday"]);
    }

    #[test]
    fn a_hole_is_heard_as_silence_and_a_long_one_starts_afresh() {
        let mut side = Side::new(false);
        side.push(48_000, &vec![0.5; 48_000]);
        side.push(4 * 48_000, &vec![0.5; 48_000]);
        assert!((side.heard_to() as i64 - 4 * SECOND as i64).abs() < 40, "{}", side.heard_to());
        assert!(side.pcm[2 * SECOND] == 0.0 && side.pcm[SECOND / 2] != 0.0);
        // Two minutes with nothing: not two minutes of silence to transcribe.
        side.push(124 * 48_000, &vec![0.5; 48_000]);
        assert_eq!(side.origin, 123 * SECOND);
        assert_eq!(side.done, 123 * SECOND);
        assert!(side.pcm.len() < 2 * SECOND);
    }

    #[test]
    fn falling_too_far_behind_skips_to_the_latest() {
        let mut side = Side::new(true);
        side.push(3 * 30 * SECOND as u64, &vec![0.1; 3 * 30 * SECOND]);
        assert!(side.catch_up(&SMALL), "30 s waiting, 10 allowed");
        let window = side.next(&SMALL).expect("ready at once");
        assert!(side.heard_to() - window.end < 40, "the window ends at the latest audio");
        assert!(!side.catch_up(&SMALL));
        assert!(side.pcm.len() < 4 * SECOND, "what was skipped is let go");
    }

    #[test]
    fn lines_follow_who_spoke_when() {
        let mut lines = Vec::new();
        add(&mut lines, true, vec![word("Shall", 0, 300), word("we", 350, 500), word("start?", 550, 900)]);
        add(&mut lines, false, vec![word("Yes.", 1200, 1500)]);
        add(&mut lines, true, vec![word("Good.", 1600, 1800)]);
        add(&mut lines, false, vec![word("Pricing", 1700, 2100), word("first.", 2200, 2600)]);
        add(&mut lines, true, vec![word("Next", 6000, 6300)]);
        // Their side heard after yours, though they spoke first.
        add(&mut lines, false, vec![word("Agreed.", 5000, 5400)]);
        let shown: Vec<(bool, &str)> = lines.iter().map(|l| (l.you, l.text.as_str())).collect();
        assert_eq!(
            shown,
            [
                (true, "Shall we start?"),
                (false, "Yes."),
                (true, "Good."),
                (false, "Pricing first."),
                (false, "Agreed."),
                (true, "Next")
            ],
            "{lines:?}"
        );
        assert!(lines.windows(2).all(|pair| pair[0].start_ms <= pair[1].start_ms), "in the order said");
    }

    /// Hears what it is told to, a window at a time, and remembers how much it was given.
    struct Scripted {
        replies: VecDeque<Vec<Word>>,
        heard: Vec<usize>,
    }

    impl Hear for Scripted {
        fn hear(&mut self, pcm: &[f32]) -> Result<Vec<Word>> {
            self.heard.push(pcm.len());
            Ok(self.replies.pop_front().unwrap_or_default())
        }
    }

    fn shared() -> Shared {
        Shared {
            now: Mutex::new(Snapshot { state: State::Listening, lines: Vec::new(), skipped: false, revision: 0 }),
            stopped: AtomicBool::new(false),
            cancel: CancelToken::new(),
        }
    }

    #[test]
    fn both_sides_are_heard_and_silence_costs_nothing() {
        let (listener, heard) = Listener::new(64);
        let talk: Vec<f32> =
            (0..48_000).map(|i| (i as f32 * 0.3).sin() * 0.3 * (0.6 + 0.4 * (i as f32 * 0.002).sin())).collect();
        let hush = vec![0.0f32; 48_000];
        for second in 1..=9u64 {
            listener.offer(Track::Mic, second * 48_000, &hush);
            listener.offer(Track::System, second * 48_000, &talk);
        }
        drop(listener);
        let mut ears = Scripted {
            replies: VecDeque::from([
                vec![word("Hello", 100, 400), word("everyone.", 500, 1000)],
                vec![word("Welcome.", 1500, 2000)],
            ]),
            heard: Vec::new(),
        };
        let shared = shared();
        run(heard, &mut ears, Windows::DEFAULT, &shared).unwrap();
        assert_eq!(ears.heard, [6 * SECOND + SECOND / 2], "one window of theirs; your silent one was never heard");
        let now = shared.now.lock().unwrap();
        assert_eq!(now.lines, [Line { you: false, start_ms: 100, end_ms: 1000, text: "Hello everyone.".into() }]);
        assert!(!now.skipped);
    }

    /// Processor time this process has used so far, in seconds, on all its threads.
    fn cpu_seconds() -> f64 {
        let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
        unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) };
        let usage = unsafe { usage.assume_init() };
        let seconds = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
        seconds(usage.ru_utime) + seconds(usage.ru_stime)
    }

    /// Words lowercased and without punctuation, for comparing transcripts.
    fn bare_words(text: &str) -> Vec<String> {
        text.split_whitespace()
            .map(|w| w.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>())
            .filter(|w| !w.is_empty())
            .collect()
    }

    /// Word error rate of `heard` against `reference`: substitutions, insertions and deletions
    /// over the reference's length.
    fn word_error_rate(reference: &[String], heard: &[String]) -> f64 {
        let mut row: Vec<usize> = (0..=heard.len()).collect();
        for (i, r) in reference.iter().enumerate() {
            let mut diagonal = row[0];
            row[0] = i + 1;
            for (j, h) in heard.iter().enumerate() {
                let next = (diagonal + usize::from(r != h)).min(row[j] + 1).min(row[j + 1] + 1);
                diagonal = row[j + 1];
                row[j + 1] = next;
            }
        }
        row[heard.len()] as f64 / reference.len().max(1) as f64
    }

    #[test]
    fn word_error_rate_counts_each_kind_of_mistake() {
        let words = |s: &str| bare_words(s);
        assert_eq!(word_error_rate(&words("a b c d"), &words("A, b c d.")), 0.0);
        assert_eq!(word_error_rate(&words("a b c d"), &words("a x c d")), 0.25);
        assert_eq!(word_error_rate(&words("a b c d"), &words("a b b c d")), 0.25);
        assert_eq!(word_error_rate(&words("a b c d"), &words("a c d")), 0.25);
    }

    /// Five minutes of real speech heard in windows, as during a call, against the same speech
    /// transcribed whole, as after it: what it costs, and what the window edges lose. Run by
    /// `scripts/real-test.sh`, one test at a time (the processor time is the whole process's).
    #[test]
    #[ignore = "needs the models and sample audio; run scripts/real-test.sh"]
    fn real_speech_heard_live() {
        let models = PathBuf::from(std::env::var("RUNOLA_MODELS").expect("RUNOLA_MODELS points at the models"));
        let samples =
            PathBuf::from(std::env::var("RUNOLA_SAMPLES").expect("RUNOLA_SAMPLES points at the sample audio"));
        let clip = samples.join("dots-full.ogg");
        let audio = crate::audio::read_ogg_opus(&clip).unwrap();
        let seconds = audio.len() as f64 / crate::audio::SAMPLE_RATE as f64;

        let paths = models::ensure(&models, &models::PARAKEET, &mut |_, _| {}).unwrap();
        let whole = crate::stt::local::Local::new(
            &models::PARAKEET,
            models::ensure(&models, &models::PARAKEET, &mut |_, _| {}).unwrap(),
            None,
        );
        let whole = crate::stt::Engine::transcribe_track(&whole, &clip, false).unwrap();
        let reference = bare_words(&whole.iter().map(|u| u.text.as_str()).collect::<Vec<_>>().join(" "));

        quiet_the_library();
        let model = Model::load(&paths.recogniser).unwrap();
        let cancel = CancelToken::new();
        let configs = [
            ("8 s windows every 5 s (the default)", Windows::DEFAULT),
            ("8 s windows end to end, no overlap", Windows { hop: 8 * SECOND, overlap: 0, backlog: usize::MAX }),
            ("4 s windows every 3 s", Windows { hop: 3 * SECOND, overlap: SECOND, backlog: usize::MAX }),
            ("12 s windows every 9 s", Windows { hop: 9 * SECOND, overlap: 3 * SECOND, backlog: usize::MAX }),
        ];
        println!("{seconds:.0} s of speech, {} words transcribed whole", reference.len());
        for (name, windows) in configs {
            lowest_priority();
            let mut parakeet = Parakeet::new(&model, &cancel).unwrap();
            let mut side = Side::new(false);
            for (i, piece) in audio.chunks(4800).enumerate() {
                side.push(((i * 4800) + piece.len()) as u64, piece);
            }
            let (cpu, wall) = (cpu_seconds(), std::time::Instant::now());
            let mut lines = Vec::new();
            let mut slowest = 0f64;
            while let Some(window) = side.next(&windows) {
                let started = std::time::Instant::now();
                let pcm = side.pcm(&window);
                let words = if has_speech(pcm) { parakeet.hear(pcm).unwrap() } else { Vec::new() };
                slowest = slowest.max(started.elapsed().as_secs_f64());
                let kept = side.stitch.keep(words, &window);
                side.finish(&window, &windows);
                add(&mut lines, false, kept);
            }
            // During a call the last few seconds are left to the full transcript, since no
            // window past them arrives. Here they are heard, so the two can be compared whole.
            let end = side.heard_to();
            let last = Window {
                start: end.saturating_sub(windows.length()).max(side.origin),
                end,
                keep_from: side.done,
                keep_to: end + 1,
            };
            let words = parakeet.hear(side.pcm(&last)).unwrap();
            add(&mut lines, false, side.stitch.keep(words, &last));
            let (cpu, wall) = (cpu_seconds() - cpu, wall.elapsed().as_secs_f64());
            let heard = bare_words(&lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" "));
            let wer = word_error_rate(&reference, &heard);
            println!(
                "{name}: {:.1}% of a core at real time ({:.1} s of processor, {:.1} s on the clock), slowest window {:.2} s, {} words, {:.1}% different from the whole",
                cpu / seconds * 100.0,
                cpu,
                wall,
                slowest,
                heard.len(),
                wer * 100.0
            );
            if windows == Windows::DEFAULT {
                assert!(cpu < seconds / 2.0, "uses well under a core at real time");
                assert!(slowest < 5.0, "a window is heard before the next is due");
                assert!(wer < 0.15, "close to the full transcript: {:.1}%", wer * 100.0);
            }
        }
    }

    /// A real recording with the rough transcript on, while speech plays into the system audio:
    /// the words appear while it records, and what it costs the whole process. Run by
    /// `scripts/real-test.sh`, which plays the speech into a null sink and makes a stand-in
    /// microphone of it (`RUNOLA_TEST_MIC`), so both sides talk all the time: the most it costs.
    #[test]
    #[ignore = "needs PipeWire, the models, and speech playing; run scripts/real-test.sh"]
    fn a_call_is_heard_live_while_it_records() {
        let models = PathBuf::from(std::env::var("RUNOLA_MODELS").expect("RUNOLA_MODELS points at the models"));
        let seconds: u64 = std::env::var("RUNOLA_LIVE_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(40);
        let dir = tempfile::tempdir().unwrap();
        let live = LiveTranscript::start(models).unwrap();
        let (cpu, wall) = (cpu_seconds(), std::time::Instant::now());
        let microphone = std::env::var("RUNOLA_TEST_MIC").ok();
        let capture =
            crate::capture::Capture::start_heard_by(dir.path(), microphone.as_deref(), Some(live.listener())).unwrap();
        let mut first_words = None;
        while wall.elapsed() < Duration::from_secs(seconds) {
            std::thread::sleep(Duration::from_millis(250));
            let now = live.snapshot(None).unwrap();
            if first_words.is_none() && !now.lines.is_empty() {
                first_words = Some(wall.elapsed().as_secs_f64());
            }
        }
        let recording = capture.stop().unwrap();
        let (cpu, wall) = (cpu_seconds() - cpu, wall.elapsed().as_secs_f64());
        let now = live.snapshot(None).unwrap();
        live.stop();
        for line in &now.lines {
            println!("  [{:>6}] {}: {}", line.start_ms, if line.you { "You" } else { "Others" }, line.text);
        }
        println!(
            "recorded {:.0} s with the rough transcript on: {:.1}% of a core for the whole process, first words after {:.1} s, {:?}, skipped: {}",
            wall,
            cpu / wall * 100.0,
            first_words.unwrap_or(f64::NAN),
            now.state,
            now.skipped
        );
        assert!(recording.problems.is_empty(), "{:?}", recording.problems);
        assert_eq!(now.state, State::Listening);
        assert!(!now.skipped, "kept up");
        for you in [true, false] {
            let words: usize =
                now.lines.iter().filter(|l| l.you == you).map(|l| l.text.split_whitespace().count()).sum();
            assert!(words > 40, "both sides heard: {:?}", now.lines);
        }
    }
}
