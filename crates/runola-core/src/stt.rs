//! Speech to text. An engine turns one audio track into speaker-labelled
//! segments; this module decides which tracks to send and merges the results.

#[cfg(feature = "local")]
pub mod local;
pub mod soniox;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::audio::{OggOpusWriter, SAMPLE_RATE, TrackReader};
use crate::store::{MIC_TRACK, SYSTEM_TRACK};

/// Speaker id for everything said into the microphone during a call.
pub const YOU: &str = "you";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    /// `you`, or `s1`, `s2`, … in order of first appearance.
    pub speaker: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    /// What produced it, for example `soniox:stt-async-v6`.
    pub engine: String,
    pub segments: Vec<Segment>,
}

impl Transcript {
    /// Everyone who speaks, in the order they first do.
    pub fn speaker_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        for segment in &self.segments {
            if !ids.contains(&segment.speaker) {
                ids.push(segment.speaker.clone());
            }
        }
        ids
    }
}

/// One run of speech from a single track, labelled by the engine's own
/// speaker ids, which mean nothing outside that track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Utterance {
    pub speaker: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// How far a transcription has got, as far as its engine can tell: for one track as the engine
/// reports it, or for the whole meeting once the tracks are put together.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Progress {
    /// Under way, with nothing more known yet.
    Started,
    /// On this machine: the share of the work done, from 0 to 1.
    Done(f32),
    /// Sending the audio to a service: the share of it sent so far, from 0 to 1.
    Uploading(f32),
    /// The service has the audio and is transcribing it, which it doesn't say how far along.
    AtService,
    /// The transcript is on its way back.
    Fetching,
}

/// Where an engine says how far it has got with the track it was given.
pub type Report<'a> = &'a (dyn Fn(Progress) + Sync);

pub trait Engine: Sync {
    /// The engine as a transcript records it.
    fn name(&self) -> String;

    /// Everything about the engine that changes what it hears in the same audio, for telling
    /// apart transcripts kept for a retry: the model, how it is asked (language hints, say),
    /// where it runs. Never a key. By default, its name.
    fn identity(&self) -> String {
        self.name()
    }

    /// Whether both tracks of a call can be transcribed at once. A cloud engine can; one
    /// running on this machine would only fight itself for memory and cores.
    fn parallel(&self) -> bool {
        true
    }

    /// The longest track the engine takes in one go. Longer ones are cut into parts.
    fn longest_track(&self) -> Option<Duration> {
        None
    }

    /// How much work a track of `seconds` is next to another, for weighing each track's share of
    /// the progress. By default, its length.
    fn effort(&self, seconds: f64, _diarize: bool) -> f64 {
        seconds
    }

    /// Transcribes one mono track, separating speakers when `diarize` is set, and says how far
    /// it has got through `report` as it goes.
    fn transcribe_track(&self, audio: &Path, diarize: bool, report: Report<'_>) -> Result<Vec<Utterance>>;

    /// The transcript of `audio` is kept now (or couldn't be, and that was reported): let go
    /// of whatever the engine still holds for it, such as the upload at a cloud service. That
    /// may take a while, which is why it waits until the transcript is safe.
    fn release(&self, _audio: &Path) {}
}

/// One of a meeting's two tracks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Track {
    Mic,
    System,
}

impl Track {
    pub fn file(self) -> &'static str {
        match self {
            Track::Mic => MIC_TRACK,
            Track::System => SYSTEM_TRACK,
        }
    }

    fn named(self) -> &'static str {
        match self {
            Track::Mic => "the microphone track",
            Track::System => "the system audio track",
        }
    }
}

/// Where each track's transcript is kept the moment it is done, so a failure on one track
/// doesn't throw away the other, and a retry only does what is left.
pub trait Partials: Sync {
    /// A track transcribed earlier by `engine`, the same way, from the same audio (`audio` is
    /// its [`fingerprint`]).
    fn load(&self, track: Track, engine: &str, diarize: bool, audio: &str) -> Option<Vec<Utterance>>;
    fn save(&self, track: Track, engine: &str, diarize: bool, audio: &str, utterances: &[Utterance]) -> Result<()>;

    /// One part of a track too long to send whole, as its engine gave it, kept under `key`:
    /// the engine, the way it was asked, the audio, and how the track was cut. Nothing kept by
    /// default.
    fn load_part(&self, _track: Track, _part: usize, _key: &str) -> Option<Vec<Utterance>> {
        None
    }

    fn save_part(&self, _track: Track, _part: usize, _key: &str, _utterances: &[Utterance]) -> Result<()> {
        Ok(())
    }
}

/// Keeps nothing: every track is transcribed afresh.
pub struct NoPartials;

impl Partials for NoPartials {
    fn load(&self, _: Track, _: &str, _: bool, _: &str) -> Option<Vec<Utterance>> {
        None
    }

    fn save(&self, _: Track, _: &str, _: bool, _: &str, _: &[Utterance]) -> Result<()> {
        Ok(())
    }
}

/// What a track's audio is: its length and the SHA-256 of every byte, so any change to it,
/// anywhere, is a different fingerprint. Recordings are Ogg Opus, about 15 MB an hour, so this
/// reads little.
pub fn fingerprint(audio: &Path) -> Result<String> {
    let size = std::fs::metadata(audio).with_context(|| format!("reading {}", audio.display()))?.len();
    Ok(format!("{size}:{}", crate::fsx::digest_file(audio)?))
}

/// The tracks of one meeting. A silent track is passed as `None`.
pub struct Tracks<'a> {
    pub mic: Option<&'a Path>,
    pub system: Option<&'a Path>,
}

/// Transcribes a meeting's tracks and merges them into one transcript.
///
/// With both tracks live it was a call: the microphone is you and the system
/// track is diarized into the other participants, both sent at once. With only
/// one track it was a room (or a recording played back), so that track is
/// diarized on its own. Each track is kept in `partials` as soon as it is done, and
/// one found there already is not transcribed again.
///
/// How far the whole meeting has got is said through `report`, on the calling thread, each
/// time it changes enough to show.
pub fn transcribe(
    engine: &dyn Engine,
    tracks: &Tracks<'_>,
    partials: &dyn Partials,
    report: &mut dyn FnMut(Progress),
) -> Result<Transcript> {
    let name = engine.name();
    let identity = engine.identity();
    let one = |track: Track, audio: &Path, diarize: bool, report: Report<'_>| -> Result<Vec<Utterance>> {
        // A track whose audio can't be read whole can't be matched to anything kept: it is
        // transcribed afresh, if the engine can read it, and nothing is kept or reused.
        let print = match fingerprint(audio) {
            Ok(print) => print,
            Err(e) => {
                log::warn!("{} can't be fingerprinted, so nothing is kept for a retry: {e:#}", track.named());
                let kept = Kept { partials: &NoPartials, track, name: &identity, audio: "" };
                let heard = in_parts(engine, audio, diarize, &kept, report);
                engine.release(audio);
                return heard;
            }
        };
        if let Some(done) = partials.load(track, &identity, diarize, &print) {
            return Ok(done);
        }
        let kept = Kept { partials, track, name: &identity, audio: &print };
        let heard = in_parts(engine, audio, diarize, &kept, report)?;
        if let Err(e) = partials.save(track, &identity, diarize, &print, &heard) {
            log::warn!("{} was transcribed but couldn't be kept for a retry: {e:#}", track.named());
        }
        engine.release(audio);
        Ok(heard)
    };
    // The system audio goes first when the tracks take turns: it holds most of what was said.
    let jobs: Vec<(Track, &Path, bool)> = match (tracks.mic, tracks.system) {
        (None, None) => bail!("both tracks are silent, so there is nothing to transcribe"),
        (Some(room), None) => vec![(Track::Mic, room, true)],
        (None, Some(room)) => vec![(Track::System, room, true)],
        (Some(mic), Some(system)) => vec![(Track::System, system, true), (Track::Mic, mic, false)],
    };
    let mut tally = Tally::new(engine, &jobs);
    // The tracks are transcribed on threads of their own, which send word of how they are
    // doing here, where `report` can be called.
    let (tx, rx) = std::sync::mpsc::channel::<(usize, News)>();
    let run = |i: usize, tx: std::sync::mpsc::Sender<(usize, News)>| {
        let (track, audio, diarize) = jobs[i];
        let heard = one(track, audio, diarize, &|progress| {
            let _ = tx.send((i, News::Progress(progress)));
        });
        let _ = tx.send((i, if heard.is_ok() { News::Transcribed } else { News::Failed }));
        heard
    };
    let mut heard: Vec<Result<Vec<Utterance>>> = std::thread::scope(|scope| {
        let run = &run;
        let workers: Vec<_> = if engine.parallel() {
            (0..jobs.len())
                .map(|i| {
                    let tx = tx.clone();
                    scope.spawn(move || vec![run(i, tx)])
                })
                .collect()
        } else {
            let (tx, count) = (tx.clone(), jobs.len());
            vec![scope.spawn(move || (0..count).map(|i| run(i, tx.clone())).collect())]
        };
        drop(tx);
        for (i, news) in rx {
            if let Some(overall) = tally.heard(i, news) {
                report(overall);
            }
        }
        workers.into_iter().flat_map(|w| w.join().expect("transcription thread panicked")).collect()
    });
    let failed = |track: Track| format!("{} couldn't be transcribed", capitalised(track.named()));
    let segments = match jobs.as_slice() {
        // One track is the whole recording: an imported one is kept as the system track, and
        // calling it that would only confuse.
        [_] => number_speakers(heard.remove(0).context(ALONE_FAILED)?),
        _ => {
            let (you, others) = (heard.remove(1), heard.remove(0));
            let kept = |done: Track| format!("({} was, and is kept for the next try)", done.named());
            match (you, others) {
                (Ok(you), Ok(others)) => merge_call(you, others),
                (Err(e), Ok(_)) => return Err(e.context(format!("{} {}", failed(Track::Mic), kept(Track::System)))),
                (Ok(_), Err(e)) => return Err(e.context(format!("{} {}", failed(Track::System), kept(Track::Mic)))),
                (Err(mic), Err(system)) => {
                    return Err(system.context(format!(
                        "Neither track could be transcribed. The microphone track: {mic:#}. The system audio track"
                    )));
                }
            }
        }
    };
    Ok(Transcript { engine: name, segments })
}

/// Why a recording of one track has no transcript.
const ALONE_FAILED: &str = "The recording couldn't be transcribed";

/// What a track's thread says of it.
enum News {
    Progress(Progress),
    Transcribed,
    Failed,
}

/// One track's part in the meeting's progress.
struct Share {
    /// How much of the meeting's work the track is.
    weight: f64,
    /// What it last said of its progress, `None` until it says anything.
    progress: Option<Progress>,
    /// It was transcribed (or found kept from before).
    transcribed: bool,
    /// It failed: it stays at what it last said, and the meeting no longer waits on it.
    failed: bool,
}

impl Share {
    fn going(&self) -> bool {
        !self.transcribed && !self.failed
    }

    /// How much of it is done, by `of` its progress.
    fn done(&self, of: fn(Option<Progress>) -> f64) -> f64 {
        if self.transcribed { 1.0 } else { of(self.progress) }
    }
}

/// What each track has said of its progress, put together into the meeting's.
struct Tally {
    tracks: Vec<Share>,
    /// What was last passed on.
    said: Option<Progress>,
}

impl Tally {
    fn new(engine: &dyn Engine, jobs: &[(Track, &Path, bool)]) -> Self {
        let tracks = jobs
            .iter()
            .map(|(_, audio, diarize)| {
                // A track whose length can't be read counts as a second: it still gets its share.
                let seconds = track_samples(audio).map_or(0.0, |n| n as f64 / SAMPLE_RATE as f64).max(1.0);
                let weight = engine.effort(seconds, *diarize).max(f64::MIN_POSITIVE);
                Share { weight, progress: None, transcribed: false, failed: false }
            })
            .collect();
        Self { tracks, said: None }
    }

    /// Takes in what track `i` said, and returns the meeting's progress when that has changed
    /// enough to be worth saying.
    fn heard(&mut self, i: usize, news: News) -> Option<Progress> {
        let track = &mut self.tracks[i];
        match news {
            News::Progress(progress) => track.progress = Some(progress),
            News::Transcribed => track.transcribed = true,
            News::Failed => track.failed = true,
        }
        let now = self.overall()?;
        if self.said.is_some_and(|said| same_to_the_eye(said, now)) {
            return None;
        }
        self.said = Some(now);
        Some(now)
    }

    /// An engine working here says how much it has done, and the tracks' shares add up. One at a
    /// service says only which stage each track is at: the meeting is at the earliest of them.
    /// Once no track is going there is nothing more to say: the transcript is put together next.
    fn overall(&self) -> Option<Progress> {
        let total: f64 = self.tracks.iter().map(|t| t.weight).sum();
        let share = |of: fn(Option<Progress>) -> f64| -> f32 {
            let done: f64 = self.tracks.iter().map(|t| t.weight * t.done(of)).sum();
            (done / total).clamp(0.0, 1.0) as f32
        };
        let stage = |p: Option<Progress>| match p {
            None | Some(Progress::Started | Progress::Done(_)) => 0,
            Some(Progress::Uploading(_)) => 1,
            Some(Progress::AtService) => 2,
            Some(Progress::Fetching) => 3,
        };
        let earliest = self.tracks.iter().filter(|t| t.going()).map(|t| stage(t.progress)).min()?;
        if self.tracks.iter().any(|t| matches!(t.progress, Some(Progress::Done(_)))) {
            return Some(Progress::Done(share(|p| match p {
                Some(Progress::Done(done)) => f64::from(done),
                _ => 0.0,
            })));
        }
        Some(match earliest {
            0 => Progress::Started,
            1 => Progress::Uploading(share(|p| match p {
                Some(Progress::Uploading(sent)) => f64::from(sent),
                Some(Progress::AtService | Progress::Fetching) => 1.0,
                _ => 0.0,
            })),
            2 => Progress::AtService,
            _ => Progress::Fetching,
        })
    }
}

/// Whether two reports would look the same: the same stage, and a share within half a percent.
fn same_to_the_eye(a: Progress, b: Progress) -> bool {
    let step = |share: f32| (share * 200.0).floor() as i32;
    match (a, b) {
        (Progress::Done(a), Progress::Done(b)) | (Progress::Uploading(a), Progress::Uploading(b)) => step(a) == step(b),
        (a, b) => a == b,
    }
}

/// `text` with its first letter made a capital.
pub fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// Where the parts of one track are kept as they are done.
struct Kept<'a> {
    partials: &'a dyn Partials,
    track: Track,
    name: &'a str,
    audio: &'a str,
}

/// Transcribes a track, in parts if it is longer than the engine takes, with each part's
/// times moved to where it falls in the track. Each part is kept as it is done, so a failure
/// part-way through a five-hour track costs only the parts not yet done.
///
/// Speakers can't be matched between parts, so in a diarized track each part's voices are
/// counted as new ones: a five-hour meeting may list the same person twice, but never puts one
/// person's words in another's mouth.
fn in_parts(
    engine: &dyn Engine,
    audio: &Path,
    diarize: bool,
    kept: &Kept<'_>,
    report: Report<'_>,
) -> Result<Vec<Utterance>> {
    let Some(longest) = engine.longest_track() else { return engine.transcribe_track(audio, diarize, report) };
    let longest = (longest.as_millis() as u64 * SAMPLE_RATE as u64 / 1000).max(1);
    let length = track_samples(audio)?;
    if length <= longest {
        return engine.transcribe_track(audio, diarize, report);
    }
    let count = length.div_ceil(longest);
    // Everything that decides what a part holds and how it was transcribed.
    let key = |i: usize| {
        crate::fsx::digest(
            "runola stt part v2",
            &[
                kept.name.as_bytes(),
                &[u8::from(diarize)],
                kept.audio.as_bytes(),
                &count.to_le_bytes(),
                &longest.to_le_bytes(),
                &(i as u64 + 1).to_le_bytes(),
            ],
        )
    };
    let parts = split(audio, length, longest)?;
    let mut out = Vec::new();
    let mut outcome = Ok(());
    for (i, part) in parts.iter().enumerate() {
        // A part's share of the work is a share of the track's.
        let of_track = |progress| {
            let whole = |share: f32| (i as f32 + share) / parts.len() as f32;
            report(match progress {
                Progress::Done(done) => Progress::Done(whole(done)),
                Progress::Uploading(sent) => Progress::Uploading(whole(sent)),
                // The track isn't all at the service until its last part is sent.
                Progress::AtService | Progress::Fetching if i + 1 < parts.len() => Progress::Uploading(whole(1.0)),
                other => other,
            })
        };
        let heard = match kept.partials.load_part(kept.track, i + 1, &key(i)) {
            Some(done) => Ok(done),
            None => engine.transcribe_track(&part.path, diarize, &of_track).inspect(|heard| {
                if let Err(e) = kept.partials.save_part(kept.track, i + 1, &key(i), heard) {
                    log::warn!("part {} was transcribed but couldn't be kept for a retry: {e:#}", i + 1);
                }
                engine.release(&part.path);
            }),
        };
        match heard {
            Ok(heard) => out.extend(heard.into_iter().map(|u| Utterance {
                speaker: if diarize { format!("{}-{}", i + 1, u.speaker) } else { u.speaker },
                start_ms: u.start_ms + part.offset_ms,
                end_ms: u.end_ms + part.offset_ms,
                text: u.text,
            })),
            Err(e) => {
                outcome = Err(e.context(format!("part {} of {}", i + 1, parts.len())));
                break;
            }
        }
    }
    for part in &parts {
        if let Err(e) = std::fs::remove_file(&part.path) {
            log::warn!("couldn't remove {}: {e}", part.path.display());
        }
    }
    outcome.map(|()| out)
}

struct Part {
    path: PathBuf,
    offset_ms: u64,
}

/// Cuts a track into parts of equal length, none longer than `longest` samples, as Ogg Opus
/// files beside it. They are encoded again, as recorded, so each is a track of its own.
fn split(audio: &Path, length: u64, longest: u64) -> Result<Vec<Part>> {
    let count = length.div_ceil(longest);
    let each = length.div_ceil(count);
    let mut reader = TrackReader::open(audio)?;
    let stem = audio.file_stem().unwrap_or_default().to_string_lossy();
    let mut parts = Vec::new();
    let mut block = vec![0f32; SAMPLE_RATE as usize];
    for i in 0..count {
        // Hidden and beside the track, so it is as private as the recording itself.
        let path = audio.with_file_name(format!(".{stem}.part{}.ogg", i + 1));
        let offset_ms = reader.position() * 1000 / SAMPLE_RATE as u64;
        let file = std::fs::File::create(&path).with_context(|| format!("creating {}", path.display()))?;
        parts.push(Part { path, offset_ms });
        let mut writer = OggOpusWriter::new(std::io::BufWriter::new(file), RECORDED_BITRATE)?;
        let mut left = each;
        while left > 0 {
            let want = (left as usize).min(block.len());
            let got = reader.read(&mut block[..want])?;
            if got == 0 {
                break;
            }
            writer.push(&block[..got])?;
            left -= got as u64;
        }
        writer.finish()?.into_inner().map_err(|e| e.into_error()).context("writing a part of a long track")?;
    }
    Ok(parts)
}

/// The bitrate tracks are recorded at, so parts cut from them lose nothing more.
const RECORDED_BITRATE: i32 = 32_000;

/// How many samples an Ogg Opus track holds, from its headers, without decoding it: the
/// last page says how far in it ends.
fn track_samples(audio: &Path) -> Result<u64> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(audio).with_context(|| format!("opening {}", audio.display()))?;
    let mut head = [0u8; 512];
    let n = file.read(&mut head)?;
    let head = &head[..n];
    let opus = memchr::memmem::find(head, b"OpusHead").context("not an Ogg Opus track")?;
    let pre_skip = head.get(opus + 10..opus + 12).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]) as u64);
    // A page is at most about 64 KiB, so the last whole page header is in the last 128 KiB.
    let size = file.metadata()?.len();
    let from = size.saturating_sub(128 * 1024);
    file.seek(SeekFrom::Start(from))?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail)?;
    let granule = memchr::memmem::rfind_iter(&tail, b"OggS")
        .filter_map(|at| tail.get(at + 6..at + 14))
        .map(|b| u64::from_le_bytes(b.try_into().expect("eight bytes")))
        // A page where no packet ends says -1; the headers say 0.
        .find(|granule| *granule != u64::MAX && *granule != 0)
        .unwrap_or(0);
    Ok(granule.saturating_sub(pre_skip))
}

/// A word, or a piece of one, as an engine reports it. `text` carries its own leading space,
/// so pieces concatenate into text.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Piece {
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub speaker: String,
}

/// A pause this long starts a new utterance even if the speaker is the same.
const PAUSE_MS: u64 = 1200;
/// Past this length an utterance ends at the next sentence boundary.
const LONG_UTTERANCE_CHARS: usize = 320;

/// Joins pieces into utterances: a new one whenever the speaker changes, after a long pause,
/// or at the end of a sentence once the utterance has run long.
pub(crate) fn group(pieces: impl IntoIterator<Item = Piece>) -> Vec<Utterance> {
    let mut out: Vec<Utterance> = Vec::new();
    for piece in pieces {
        let continues = out.last().is_some_and(|current| {
            let sentence_done = current.text.trim_end().ends_with(['.', '?', '!']);
            current.speaker == piece.speaker
                && piece.start_ms.saturating_sub(current.end_ms) < PAUSE_MS
                && !(sentence_done && current.text.len() > LONG_UTTERANCE_CHARS)
        });
        if continues {
            let current = out.last_mut().expect("checked above");
            current.text.push_str(&piece.text);
            current.end_ms = piece.end_ms;
        } else {
            out.push(Utterance {
                speaker: piece.speaker,
                start_ms: piece.start_ms,
                end_ms: piece.end_ms,
                text: piece.text,
            });
        }
    }
    for utterance in &mut out {
        utterance.text = utterance.text.trim().to_owned();
    }
    out.retain(|u| !u.text.is_empty());
    out
}

/// Renames an engine's speaker labels to `s1`, `s2`, … by first appearance.
fn number_speakers(mut utterances: Vec<Utterance>) -> Vec<Segment> {
    utterances.sort_by_key(|u| u.start_ms);
    let mut ids: BTreeMap<String, String> = BTreeMap::new();
    utterances
        .into_iter()
        .map(|u| {
            let next = format!("s{}", ids.len() + 1);
            let speaker = ids.entry(u.speaker).or_insert(next).clone();
            Segment { speaker, start_ms: u.start_ms, end_ms: u.end_ms, text: u.text }
        })
        .collect()
}

fn merge_call(mic: Vec<Utterance>, system: Vec<Utterance>) -> Vec<Segment> {
    let others = number_speakers(system);
    let mut segments: Vec<Segment> = mic
        .into_iter()
        .filter(|u| !is_echo(u, &others))
        .map(|u| Segment { speaker: YOU.to_owned(), start_ms: u.start_ms, end_ms: u.end_ms, text: u.text })
        .collect();
    segments.extend(others);
    segments.sort_by_key(|s| s.start_ms);
    segments
}

/// How far apart the same words can land on the two tracks.
const ECHO_SLOP_MS: u64 = 1500;

/// Without headphones the microphone hears the call too, and those words come
/// back as if you had said them. A microphone utterance is an echo when most
/// of its words were spoken on the system track at about the same time.
fn is_echo(mic: &Utterance, system: &[Segment]) -> bool {
    let mic_words = words(&mic.text);
    if mic_words.is_empty() {
        return true;
    }
    let mut nearby: BTreeMap<String, usize> = BTreeMap::new();
    for segment in system {
        let overlaps = segment.start_ms <= mic.end_ms + ECHO_SLOP_MS && mic.start_ms <= segment.end_ms + ECHO_SLOP_MS;
        if overlaps {
            for word in words(&segment.text) {
                *nearby.entry(word).or_default() += 1;
            }
        }
    }
    let mut matched = 0;
    for word in &mic_words {
        if let Some(left) = nearby.get_mut(word).filter(|n| **n > 0) {
            *left -= 1;
            matched += 1;
        }
    }
    // Short replies ("yeah", "okay") collide by chance, so they need a full match.
    let needed = if mic_words.len() <= 3 { mic_words.len() } else { mic_words.len() * 7 / 10 };
    matched >= needed && mic_words.len() > 1
}

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn said(speaker: &str, start_ms: u64, end_ms: u64, text: &str) -> Utterance {
        Utterance { speaker: speaker.into(), start_ms, end_ms, text: text.into() }
    }

    struct Scripted {
        mic: Vec<Utterance>,
        system: Vec<Utterance>,
        calls: Mutex<Vec<(String, bool)>>,
    }

    impl Engine for Scripted {
        fn name(&self) -> String {
            "scripted".into()
        }

        fn transcribe_track(&self, audio: &Path, diarize: bool, _: Report<'_>) -> Result<Vec<Utterance>> {
            let name = audio.to_string_lossy().into_owned();
            self.calls.lock().unwrap().push((name.clone(), diarize));
            Ok(if name == "mic" { self.mic.clone() } else { self.system.clone() })
        }
    }

    fn run(engine: &Scripted, mic: bool, system: bool) -> Vec<(String, String)> {
        let tracks = Tracks { mic: mic.then_some(Path::new("mic")), system: system.then_some(Path::new("system")) };
        let transcript = transcribe(engine, &tracks, &NoPartials, &mut |_| {}).unwrap();
        transcript.segments.into_iter().map(|s| (s.speaker, s.text)).collect()
    }

    fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
        expected.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn a_call_interleaves_you_with_numbered_speakers() {
        let engine = Scripted {
            mic: vec![said("1", 2000, 3000, "Sounds good to me.")],
            system: vec![
                said("7", 0, 1800, "Shall we start with the roadmap?"),
                said("3", 3200, 5000, "I have a question first."),
                said("7", 5200, 6000, "Go ahead."),
            ],
            calls: Mutex::default(),
        };
        assert_eq!(
            run(&engine, true, true),
            pairs(&[
                ("s1", "Shall we start with the roadmap?"),
                ("you", "Sounds good to me."),
                ("s2", "I have a question first."),
                ("s1", "Go ahead."),
            ])
        );
        // Only the far side of a call needs its speakers told apart.
        let mut calls = engine.calls.lock().unwrap().clone();
        calls.sort();
        assert_eq!(calls, [("mic".to_owned(), false), ("system".to_owned(), true)]);
    }

    #[test]
    fn a_room_recording_diarizes_the_microphone() {
        let engine = Scripted {
            mic: vec![said("2", 0, 900, "Morning."), said("1", 1000, 1900, "Morning, all.")],
            system: vec![],
            calls: Mutex::default(),
        };
        assert_eq!(run(&engine, true, false), pairs(&[("s1", "Morning."), ("s2", "Morning, all.")]));
        assert_eq!(*engine.calls.lock().unwrap(), [("mic".to_owned(), true)]);
    }

    #[test]
    fn speaker_bleed_into_the_microphone_is_dropped() {
        let engine = Scripted {
            mic: vec![
                said("1", 400, 2300, "shall we start with the road map"),
                said("1", 2600, 3400, "Yes, let's do that."),
            ],
            system: vec![said("1", 0, 1800, "Shall we start with the roadmap?")],
            calls: Mutex::default(),
        };
        // "road map" vs "roadmap" still leaves most words matching.
        assert_eq!(
            run(&engine, true, true),
            pairs(&[("s1", "Shall we start with the roadmap?"), ("you", "Yes, let's do that.")])
        );
    }

    #[test]
    fn repeating_their_words_later_is_not_an_echo() {
        let engine = Scripted {
            mic: vec![said("1", 9000, 10_500, "Ship it on Friday then.")],
            system: vec![said("1", 0, 1500, "Ship it on Friday then.")],
            calls: Mutex::default(),
        };
        assert_eq!(run(&engine, true, true).len(), 2);
    }

    #[test]
    fn a_one_word_reply_survives_even_if_they_said_it_too() {
        let engine = Scripted {
            mic: vec![said("1", 500, 800, "Yeah.")],
            system: vec![said("1", 0, 1500, "Yeah, I think that works.")],
            calls: Mutex::default(),
        };
        assert_eq!(run(&engine, true, true).len(), 2);
    }

    #[test]
    fn progress_on_this_machine_adds_up_by_how_much_work_each_track_is() {
        let mut tally = two_tracks_of(30.0, 10.0);
        assert_eq!(tally.heard(0, News::Progress(Progress::Done(0.5))), Some(Progress::Done(0.375)));
        assert_eq!(tally.heard(0, News::Progress(Progress::Done(0.501))), None, "too little to show");
        assert_eq!(tally.heard(0, News::Transcribed), Some(Progress::Done(0.75)), "the first track is done");
        assert_eq!(tally.heard(1, News::Progress(Progress::Done(0.5))), Some(Progress::Done(0.875)));
        assert_eq!(tally.heard(1, News::Transcribed), None, "all done: the transcript comes next");
    }

    fn two_tracks_of(first: f64, second: f64) -> Tally {
        let share = |weight| Share { weight, progress: None, transcribed: false, failed: false };
        Tally { tracks: vec![share(first), share(second)], said: None }
    }

    #[test]
    fn a_failed_track_stays_where_it_was_and_isnt_waited_on() {
        let mut tally = two_tracks_of(30.0, 10.0);
        tally.heard(0, News::Progress(Progress::Done(0.5)));
        assert_eq!(tally.heard(0, News::Failed), None, "it doesn't count as done");
        assert_eq!(tally.heard(1, News::Progress(Progress::Done(1.0))), Some(Progress::Done(0.625)));

        let mut tally = two_tracks_of(30.0, 10.0);
        tally.heard(0, News::Progress(Progress::AtService));
        tally.heard(1, News::Progress(Progress::Uploading(0.2)));
        assert_eq!(tally.heard(1, News::Failed), Some(Progress::AtService), "the other track is what's left");
    }

    #[test]
    fn tracks_kept_from_before_say_nothing_of_soniox() {
        let mut tally = two_tracks_of(30.0, 10.0);
        assert_eq!(tally.heard(0, News::Transcribed), Some(Progress::Started));
        assert_eq!(tally.heard(1, News::Transcribed), None, "not fetching: nothing was sent anywhere");
    }

    #[test]
    fn a_meeting_at_a_service_is_at_its_slowest_tracks_stage() {
        let mut tally = two_tracks_of(30.0, 10.0);
        let mut said = |i, p| tally.heard(i, News::Progress(p));
        assert_eq!(said(0, Progress::Uploading(0.5)), Some(Progress::Started), "one track hasn't begun");
        assert_eq!(said(1, Progress::Uploading(1.0)), Some(Progress::Uploading(0.625)));
        assert_eq!(said(1, Progress::AtService), None, "sent is sent");
        assert_eq!(said(0, Progress::AtService), Some(Progress::AtService));
        assert_eq!(said(0, Progress::Fetching), None, "the other is still at Soniox");
        assert_eq!(tally.heard(1, News::Transcribed), Some(Progress::Fetching));
    }

    /// Says it is halfway, then done, for each track.
    struct Halfway;

    impl Engine for Halfway {
        fn name(&self) -> String {
            "halfway".into()
        }

        fn parallel(&self) -> bool {
            false
        }

        fn transcribe_track(&self, _: &Path, _: bool, report: Report<'_>) -> Result<Vec<Utterance>> {
            report(Progress::Done(0.5));
            report(Progress::Done(1.0));
            Ok(vec![said("1", 0, 10, "Hello.")])
        }
    }

    #[test]
    fn a_track_kept_from_before_counts_as_done_from_the_start() {
        let kept = Kept::default();
        let (_dir, mic, system) = two_tracks();
        kept.save(Track::System, "halfway", true, "", &[said("1", 0, 10, "Kept.")]).unwrap();
        let tracks = Tracks { mic: Some(&mic), system: Some(&system) };
        let mut heard = Vec::new();
        transcribe(&Halfway, &tracks, &kept, &mut |p| heard.push(p)).unwrap();
        // Neither track's length can be read here, so each counts the same: the kept one is half
        // the meeting, there before the engine first says how far it has got.
        assert_eq!(heard, [Progress::Started, Progress::Done(0.75), Progress::Done(1.0)]);
    }

    #[test]
    fn two_silent_tracks_are_an_error() {
        let engine = Scripted { mic: vec![], system: vec![], calls: Mutex::default() };
        let tracks = Tracks { mic: None, system: None };
        assert!(transcribe(&engine, &tracks, &NoPartials, &mut |_| {}).is_err());
    }

    /// Keeps partials in memory, as the meeting folder would.
    #[derive(Default)]
    struct Kept(Mutex<BTreeMap<String, Vec<Utterance>>>);

    impl Partials for Kept {
        fn load(&self, track: Track, engine: &str, diarize: bool, _: &str) -> Option<Vec<Utterance>> {
            self.0.lock().unwrap().get(&format!("{track:?} {engine} {diarize}")).cloned()
        }

        fn save(&self, track: Track, engine: &str, diarize: bool, _: &str, utterances: &[Utterance]) -> Result<()> {
            self.0.lock().unwrap().insert(format!("{track:?} {engine} {diarize}"), utterances.to_vec());
            Ok(())
        }
    }

    /// Fails the tracks it is told to, and transcribes the rest.
    struct Flaky {
        failing: Mutex<Vec<&'static str>>,
        calls: Mutex<Vec<String>>,
        parallel: bool,
    }

    impl Engine for Flaky {
        fn name(&self) -> String {
            "flaky".into()
        }

        fn parallel(&self) -> bool {
            self.parallel
        }

        fn transcribe_track(&self, audio: &Path, _: bool, _: Report<'_>) -> Result<Vec<Utterance>> {
            let name = audio.file_name().unwrap().to_string_lossy().into_owned();
            self.calls.lock().unwrap().push(name.clone());
            if self.failing.lock().unwrap().contains(&name.as_str()) {
                bail!("HTTP 500 for {name}");
            }
            Ok(vec![said("1", if name == "mic" { 0 } else { 5000 }, 6000, &format!("Hello from {name}."))])
        }
    }

    #[test]
    fn a_track_that_failed_does_not_cost_the_other_and_a_retry_does_only_what_is_left() {
        for parallel in [true, false] {
            let engine = Flaky { failing: Mutex::new(vec!["system"]), calls: Mutex::default(), parallel };
            let kept = Kept::default();
            let (_dir, mic, system) = two_tracks();
            let tracks = Tracks { mic: Some(&mic), system: Some(&system) };

            let error = format!("{:#}", transcribe(&engine, &tracks, &kept, &mut |_| {}).unwrap_err());
            assert!(
                error.starts_with("The system audio track couldn't be transcribed (the microphone track was"),
                "says which track failed: {error}"
            );
            assert!(error.contains("HTTP 500 for system"), "{error}");
            assert!(kept.load(Track::Mic, "flaky", false, "").is_some(), "the microphone track was kept");

            engine.failing.lock().unwrap().clear();
            engine.calls.lock().unwrap().clear();
            let transcript = transcribe(&engine, &tracks, &kept, &mut |_| {}).unwrap();
            assert_eq!(*engine.calls.lock().unwrap(), ["system"], "only the track that failed is done again");
            let speakers: Vec<&str> = transcript.segments.iter().map(|s| s.speaker.as_str()).collect();
            assert_eq!(speakers, [YOU, "s1"]);
        }
    }

    #[test]
    fn when_both_tracks_fail_both_reasons_are_given() {
        let engine = Flaky { failing: Mutex::new(vec!["mic", "system"]), calls: Mutex::default(), parallel: true };
        let tracks = Tracks { mic: Some(Path::new("mic")), system: Some(Path::new("system")) };
        let error = format!("{:#}", transcribe(&engine, &tracks, &NoPartials, &mut |_| {}).unwrap_err());
        assert!(error.starts_with("Neither track could be transcribed"), "{error}");
        assert!(error.contains("HTTP 500 for mic") && error.contains("HTTP 500 for system"), "{error}");
    }

    /// Two small files standing in for a meeting's tracks.
    fn two_tracks() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let (mic, system) = (dir.path().join("mic"), dir.path().join("system"));
        std::fs::write(&mic, b"mic audio").unwrap();
        std::fs::write(&system, b"system audio").unwrap();
        (dir, mic, system)
    }

    #[test]
    fn a_partial_from_another_engine_or_for_another_use_is_not_reused() {
        let kept = Kept::default();
        kept.save(Track::Mic, "other", true, "", &[said("1", 0, 10, "Old.")]).unwrap();
        let engine = Flaky { failing: Mutex::default(), calls: Mutex::default(), parallel: true };
        let (_dir, mic, _) = two_tracks();
        let tracks = Tracks { mic: Some(&mic), system: None };
        transcribe(&engine, &tracks, &kept, &mut |_| {}).unwrap();
        assert_eq!(*engine.calls.lock().unwrap(), ["mic"]);
    }

    #[test]
    fn audio_that_cant_be_read_to_check_it_never_reuses_or_keeps_anything() {
        let kept = Kept::default();
        kept.save(Track::Mic, "flaky", true, "", &[said("1", 0, 10, "Kept for other audio.")]).unwrap();
        let engine = Flaky { failing: Mutex::default(), calls: Mutex::default(), parallel: true };
        // The engine here reads nothing, so a track that can't be opened still transcribes.
        let gone = Path::new("/nonexistent/runola/mic");
        let transcript = transcribe(&engine, &Tracks { mic: Some(gone), system: None }, &kept, &mut |_| {}).unwrap();
        assert_eq!(*engine.calls.lock().unwrap(), ["mic"], "transcribed, not taken from what was kept");
        assert_eq!(transcript.segments[0].text, "Hello from mic.");
        let left = kept.0.lock().unwrap();
        assert_eq!(left.len(), 1, "and nothing kept under an empty fingerprint: {left:?}");
    }

    #[test]
    fn a_change_anywhere_in_the_audio_changes_its_fingerprint() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mic.ogg");
        let mut audio: Vec<u8> = (0..3u32 << 20).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, &audio).unwrap();
        let before = fingerprint(&path).unwrap();
        // The same size, one byte changed in the middle, far from either end.
        audio[3 << 19] ^= 1;
        std::fs::write(&path, &audio).unwrap();
        assert_ne!(fingerprint(&path).unwrap(), before);
    }

    /// An engine whose name stays the same while how it is asked changes, as Soniox's does with
    /// language hints.
    struct Hinted {
        hints: Mutex<&'static str>,
        calls: Mutex<usize>,
    }

    impl Engine for Hinted {
        fn name(&self) -> String {
            "hinted".into()
        }

        fn identity(&self) -> String {
            format!("hinted hints={}", self.hints.lock().unwrap())
        }

        fn transcribe_track(&self, _: &Path, _: bool, _: Report<'_>) -> Result<Vec<Utterance>> {
            *self.calls.lock().unwrap() += 1;
            Ok(vec![said("1", 0, 10, &format!("Heard with {}.", self.hints.lock().unwrap()))])
        }
    }

    #[test]
    fn a_track_kept_from_an_engine_asked_another_way_is_transcribed_again() {
        let tmp = tempfile::tempdir().unwrap();
        let library = crate::store::Library::open(tmp.path()).unwrap();
        let meeting = library.create("Hints", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
        std::fs::write(meeting.mic_track(), b"audio").unwrap();
        let mic = meeting.mic_track();
        let tracks = Tracks { mic: Some(&mic), system: None };
        let engine = Hinted { hints: Mutex::new("en"), calls: Mutex::default() };
        transcribe(&engine, &tracks, &meeting, &mut |_| {}).unwrap();
        transcribe(&engine, &tracks, &meeting, &mut |_| {}).unwrap();
        assert_eq!(*engine.calls.lock().unwrap(), 1, "asked the same way, the kept track is reused");
        *engine.hints.lock().unwrap() = "fr";
        let transcript = transcribe(&engine, &tracks, &meeting, &mut |_| {}).unwrap();
        assert_eq!(*engine.calls.lock().unwrap(), 2, "with other hints, it isn't");
        assert_eq!(transcript.segments[0].text, "Heard with fr.");
        assert_eq!(transcript.engine, "hinted", "the transcript still names the engine plainly");
    }

    /// Takes a second of audio at a time, and says how long each part it was given is.
    struct Short {
        parts: Mutex<Vec<(String, usize)>>,
    }

    impl Engine for Short {
        fn name(&self) -> String {
            "short".into()
        }

        fn longest_track(&self) -> Option<Duration> {
            Some(Duration::from_secs(1))
        }

        fn transcribe_track(&self, audio: &Path, _: bool, _: Report<'_>) -> Result<Vec<Utterance>> {
            let samples = crate::audio::read_ogg_opus(audio)?.len();
            let name = audio.file_name().unwrap().to_string_lossy().into_owned();
            self.parts.lock().unwrap().push((name, samples));
            Ok(vec![said("1", 100, 300, "Part.")])
        }
    }

    #[test]
    fn a_track_too_long_for_the_engine_goes_in_parts_put_back_in_place() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(MIC_TRACK);
        let length = SAMPLE_RATE as usize * 5 / 2;
        let mut writer = OggOpusWriter::new(std::fs::File::create(&path).unwrap(), RECORDED_BITRATE).unwrap();
        writer.push(&(0..length).map(|i| (i as f32 * 0.05).sin() * 0.3).collect::<Vec<_>>()).unwrap();
        writer.finish().unwrap();
        assert_eq!(track_samples(&path).unwrap(), length as u64, "read from the headers alone");

        let engine = Short { parts: Mutex::default() };
        let tracks = Tracks { mic: Some(&path), system: None };
        let transcript = transcribe(&engine, &tracks, &NoPartials, &mut |_| {}).unwrap();

        let parts = engine.parts.lock().unwrap().clone();
        assert_eq!(
            parts.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(),
            [".mic.part1.ogg", ".mic.part2.ogg", ".mic.part3.ogg"]
        );
        assert!(parts.iter().all(|(_, n)| *n == length / 3), "three equal parts of under a second: {parts:?}");
        let starts: Vec<u64> = transcript.segments.iter().map(|s| s.start_ms).collect();
        assert_eq!(starts, [100, 933, 1766], "each part's times moved to where it falls");
        let speakers: Vec<&str> = transcript.segments.iter().map(|s| s.speaker.as_str()).collect();
        assert_eq!(speakers, ["s1", "s2", "s3"], "voices in different parts are not taken to be the same");
        let left: Vec<_> = std::fs::read_dir(tmp.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, [MIC_TRACK], "the parts are removed");
    }

    /// [`Short`], saying the stages a service goes through for each part.
    struct ShortStaged;

    impl Engine for ShortStaged {
        fn name(&self) -> String {
            "staged".into()
        }

        fn longest_track(&self) -> Option<Duration> {
            Some(Duration::from_secs(1))
        }

        fn transcribe_track(&self, _: &Path, _: bool, report: Report<'_>) -> Result<Vec<Utterance>> {
            for progress in
                [Progress::Uploading(0.0), Progress::Uploading(1.0), Progress::AtService, Progress::Fetching]
            {
                report(progress);
            }
            Ok(vec![said("1", 100, 300, "Part.")])
        }
    }

    #[test]
    fn a_track_sent_in_parts_is_uploading_until_its_last_part_is_sent() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(MIC_TRACK);
        let mut writer = OggOpusWriter::new(std::fs::File::create(&path).unwrap(), RECORDED_BITRATE).unwrap();
        writer
            .push(&(0..SAMPLE_RATE as usize * 5 / 2).map(|i| (i as f32 * 0.05).sin() * 0.3).collect::<Vec<_>>())
            .unwrap();
        writer.finish().unwrap();
        let mut heard = Vec::new();
        transcribe(&ShortStaged, &Tracks { mic: Some(&path), system: None }, &NoPartials, &mut |p| heard.push(p))
            .unwrap();
        let third = 1.0 / 3.0;
        assert_eq!(
            heard,
            [
                Progress::Uploading(0.0),
                Progress::Uploading(third),
                Progress::Uploading(2.0 * third),
                Progress::Uploading(1.0),
                Progress::AtService,
                Progress::Fetching
            ],
            "the share sent only goes up, and Soniox has it all only after the last part"
        );
    }

    /// [`Short`], failing the parts named in `failing`.
    struct ShortFlaky {
        failing: Mutex<Vec<&'static str>>,
        done: Mutex<Vec<String>>,
    }

    impl Engine for ShortFlaky {
        fn name(&self) -> String {
            "short".into()
        }

        fn longest_track(&self) -> Option<Duration> {
            Some(Duration::from_secs(1))
        }

        fn transcribe_track(&self, audio: &Path, _: bool, _: Report<'_>) -> Result<Vec<Utterance>> {
            let name = audio.file_name().unwrap().to_string_lossy().into_owned();
            if self.failing.lock().unwrap().iter().any(|f| name.contains(f)) {
                bail!("HTTP 500 for {name}");
            }
            self.done.lock().unwrap().push(name.clone());
            Ok(vec![said("1", 100, 300, &format!("From {name}."))])
        }
    }

    #[test]
    fn the_parts_of_a_long_track_done_before_a_failure_are_kept_for_the_retry() {
        let tmp = tempfile::tempdir().unwrap();
        let library = crate::store::Library::open(tmp.path()).unwrap();
        let meeting = library.create("Long", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
        let path = meeting.mic_track();
        let length = SAMPLE_RATE as usize * 5 / 2;
        let mut writer = OggOpusWriter::new(std::fs::File::create(&path).unwrap(), RECORDED_BITRATE).unwrap();
        writer.push(&(0..length).map(|i| (i as f32 * 0.05).sin() * 0.3).collect::<Vec<_>>()).unwrap();
        writer.finish().unwrap();

        let engine = ShortFlaky { failing: Mutex::new(vec!["part3"]), done: Mutex::default() };
        let tracks = Tracks { mic: Some(&path), system: None };
        let error = format!("{:#}", transcribe(&engine, &tracks, &meeting, &mut |_| {}).unwrap_err());
        assert!(error.contains("part 3 of 3"), "{error}");
        assert_eq!(*engine.done.lock().unwrap(), [".mic.part1.ogg", ".mic.part2.ogg"]);
        assert!(meeting.dir().join("mic.part2.partial.json").is_file());

        engine.failing.lock().unwrap().clear();
        engine.done.lock().unwrap().clear();
        let transcript = transcribe(&engine, &tracks, &meeting, &mut |_| {}).unwrap();
        assert_eq!(*engine.done.lock().unwrap(), [".mic.part3.ogg"], "only the part that failed is done again");
        let texts: Vec<&str> = transcript.segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, ["From .mic.part1.ogg.", "From .mic.part2.ogg.", "From .mic.part3.ogg."]);
        let left: Vec<String> = std::fs::read_dir(meeting.dir())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains("part"))
            .collect();
        assert_eq!(left, ["mic.partial.json"], "the whole track is kept, and its parts are gone");

        // Other audio (the same length, changed) doesn't reuse what was kept for the old.
        let mut writer = OggOpusWriter::new(std::fs::File::create(&path).unwrap(), RECORDED_BITRATE).unwrap();
        writer.push(&(0..length).map(|i| (i as f32 * 0.07).sin() * 0.3).collect::<Vec<_>>()).unwrap();
        writer.finish().unwrap();
        engine.done.lock().unwrap().clear();
        transcribe(&engine, &tracks, &meeting, &mut |_| {}).unwrap();
        assert_eq!(engine.done.lock().unwrap().len(), 3, "all three parts again");
    }
}
