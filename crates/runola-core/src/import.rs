//! Recordings made elsewhere, made into meetings: a Zoom or Meet download, a voice memo, the
//! sound of a video. The file is decoded here, in Rust (Opus by the libopus recording already
//! links), mixed down to one track and kept as recordings are, mono 48 kHz Ogg Opus. The
//! original is only read: never changed, moved or kept.
//!
//! The meeting is put together out of sight and moved into the library whole, so a file that
//! can't be read, or an import that is stopped, leaves nothing behind.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result};
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, CODEC_TYPE_OPUS, CodecParameters, DecoderOptions};
use symphonia::core::errors::Error as DecodeError;
use symphonia::core::formats::{FormatOptions, Packet};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::{MetadataOptions, MetadataRevision, StandardTagKey};
use symphonia::core::probe::Hint;

use crate::audio::{self, OggOpusWriter, Resampler, SAMPLE_RATE};
use crate::jobs::Cancel;
use crate::store::{DEFAULT_TITLE, Imported, Library, Meeting, Meta, SYSTEM_TRACK, Status, TrackStats};

/// The extensions of the files Runola can import, for a file dialog's filter and for drops.
pub const EXTENSIONS: &[&str] = &[
    "m4a", "mp4", "mov", "m4v", "m4b", "3gp", "mp3", "wav", "wave", "flac", "ogg", "oga", "opus", "webm", "mkv", "mka",
    "aac", "aif", "aiff", "aifc", "caf",
];

/// What the import knows how to read, said in a sentence.
pub const READS: &str = "M4A, MP3, WAV, FLAC, Ogg, Opus, WebM, MP4 and MOV";

/// How a file holds its sound, judged from its first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Container {
    /// MP4, M4A, MOV and 3GP: the ISO media family.
    Mp4,
    Mp3,
    /// AAC on its own, in ADTS frames.
    Aac,
    Wav,
    Aiff,
    Caf,
    Flac,
    Ogg,
    /// WebM and MKV.
    Matroska,
}

impl Container {
    /// What to tell the probe to expect.
    fn extension(self) -> &'static str {
        match self {
            Container::Mp4 => "mp4",
            Container::Mp3 => "mp3",
            Container::Aac => "aac",
            Container::Wav => "wav",
            Container::Aiff => "aiff",
            Container::Caf => "caf",
            Container::Flac => "flac",
            Container::Ogg => "ogg",
            Container::Matroska => "mkv",
        }
    }
}

/// A file that can't be made into a meeting, said so whoever chose it knows what to do.
#[derive(Debug)]
pub struct Unreadable(pub String);

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unreadable {}

fn unreadable(why: impl Into<String>) -> anyhow::Error {
    Unreadable(why.into()).into()
}

/// What kind of file `head`, its first bytes, begins, or why Runola won't read it.
pub fn detect(head: &[u8]) -> std::result::Result<Container, Unreadable> {
    let at = |offset: usize, magic: &[u8]| head.get(offset..offset + magic.len()) == Some(magic);
    let refuse = |what: &str| Err(Unreadable(format!("Runola can’t read {what}. It reads {READS}.")));
    if at(0, b"RIFF") && at(8, b"WAVE") {
        return Ok(Container::Wav);
    }
    if at(0, b"RF64") || at(0, b"BW64") {
        return refuse("RF64 or BW64 WAV files, the kind made for recordings over 4 GB");
    }
    if at(0, b"RIFF") && at(8, b"AVI ") {
        return refuse("AVI videos");
    }
    if at(0, b"FORM") && (at(8, b"AIFF") || at(8, b"AIFC")) {
        return Ok(Container::Aiff);
    }
    if at(0, b"caff") {
        return Ok(Container::Caf);
    }
    if at(0, b"fLaC") {
        return Ok(Container::Flac);
    }
    if at(0, b"OggS") {
        return Ok(Container::Ogg);
    }
    if at(0, &[0x1A, 0x45, 0xDF, 0xA3]) {
        return Ok(Container::Matroska);
    }
    // MP4 starts with `ftyp`; old QuickTime files go straight to their other boxes.
    if [&b"ftyp"[..], b"moov", b"mdat", b"wide", b"free", b"skip", b"pnot"].iter().any(|kind| at(4, kind)) {
        if at(8, b"heic") || at(8, b"heix") || at(8, b"mif1") || at(8, b"avif") {
            return Err(Unreadable("That’s a picture, not a recording.".into()));
        }
        return Ok(Container::Mp4);
    }
    if at(0, b"ID3") {
        return Ok(Container::Mp3);
    }
    if let [0xFF, second, ..] = head {
        // ADTS frames have layer 0; MPEG audio frames (MP3) have a layer of 1 to 3.
        if second & 0xF6 == 0xF0 {
            return Ok(Container::Aac);
        }
        if second & 0xE0 == 0xE0 && (second >> 1) & 0b11 != 0 {
            return Ok(Container::Mp3);
        }
    }
    if at(0, &[0x30, 0x26, 0xB2, 0x75]) {
        return refuse("WMA or WMV files");
    }
    if at(0, b"#!AMR") {
        return refuse("AMR voice notes");
    }
    if at(0, &[0x00, 0x00, 0x01, 0xBA]) || at(0, &[0x47]) && head.get(188) == Some(&0x47) {
        return refuse("MPEG program or transport streams");
    }
    let picture = at(0, b"\x89PNG") || at(0, &[0xFF, 0xD8, 0xFF]) || at(0, b"GIF8");
    if picture {
        return Err(Unreadable("That’s a picture, not a recording.".into()));
    }
    if at(0, b"%PDF") || at(0, b"PK\x03\x04") {
        return Err(Unreadable("That’s a document, not a recording.".into()));
    }
    if head.is_empty() {
        return Err(Unreadable("The file is empty.".into()));
    }
    refuse("this kind of file")
}

/// What an import is told besides the file.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// The meeting's name, instead of one made from the file's.
    pub title: Option<String>,
    /// The kind of meeting the notes are written for, by template id.
    pub template: Option<String>,
}

/// Makes `file` into a meeting in `library`, with its audio as the meeting's one track,
/// reporting how much of the file has been read (0 to 1) as it goes. The meeting is
/// [`Status::Recorded`]: writing it up is the caller's next step.
///
/// Fails with [`Unreadable`] for a file that isn't a recording Runola can read, and with
/// [`crate::jobs::Cancelled`] once `cancel` is set. Either way the library is as it was.
///
/// A file damaged in a way the decoders don't expect can make them panic. That is caught here
/// and said as a damaged file, so no caller is left waiting on an import that died.
pub fn import(
    library: &Library,
    file: &Path,
    options: &Options,
    on_progress: &mut dyn FnMut(f32),
    cancel: &Cancel,
) -> Result<Meeting> {
    let guarded = std::panic::AssertUnwindSafe(|| import_unguarded(library, file, options, on_progress, cancel));
    match std::panic::catch_unwind(guarded) {
        Ok(outcome) => outcome,
        // What was staged went as the panic unwound.
        Err(_) => {
            log::warn!("decoding {} panicked", file.display());
            Err(damaged(&name_of(file)))
        }
    }
}

fn name_of(file: &Path) -> String {
    file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// What a file that couldn't be read is told.
fn damaged(name: &str) -> anyhow::Error {
    unreadable(format!(
        "{name} couldn’t be read. It may be damaged, or not finished downloading; if it plays elsewhere, try saving it again as M4A or MP3."
    ))
}

fn import_unguarded(
    library: &Library,
    file: &Path,
    options: &Options,
    on_progress: &mut dyn FnMut(f32),
    cancel: &Cancel,
) -> Result<Meeting> {
    let name = name_of(file);
    let info = std::fs::metadata(file).with_context(|| format!("reading {}", file.display()))?;
    if !info.is_file() {
        return Err(unreadable(format!("{name} is a folder, not a recording.")));
    }
    let mut head = [0u8; 256];
    let read = read_head(file, &mut head)?;
    let container = detect(&head[..read])?;

    let staged = library.stage()?;
    let track = staged.dir().join(SYSTEM_TRACK);
    let decoded = decode_into(file, container, &track, on_progress, cancel)?;
    if !decoded.stats.has_audio() {
        return Err(unreadable(format!("{name} is silent all the way through, so there is nothing to transcribe.")));
    }
    let title = options.title.clone().unwrap_or_else(|| title_from(file));
    let started = unique(library, started_at(file, container, &decoded.tags, info.modified().ok()))?;
    let mut meta = Meta::new(title, started);
    meta.duration_ms = decoded.samples * 1000 / SAMPLE_RATE as u64;
    meta.status = Status::Recorded;
    meta.system = decoded.stats;
    meta.problems = decoded.problems;
    meta.template = options.template.clone();
    meta.imported =
        Some(Imported { file: name, format: format_name(file, container), at: Some(jiff::Timestamp::now()) });
    // Stopped just as it finished is stopped still.
    cancel.check()?;
    library.adopt(staged, meta)
}

/// `at`, moved on a nanosecond at a time until no meeting in the library has its id
/// ([`crate::store::uid_for`]): a meeting's id is its start, to the nanosecond, and the same
/// file imported twice starts at the same moment.
fn unique(library: &Library, mut at: ZonedDateTime) -> Result<ZonedDateTime> {
    let taken: std::collections::HashSet<String> = library.meetings()?.iter().map(Meeting::uid).collect();
    while taken.contains(&crate::store::uid_for(&at)) {
        at = at.checked_add(jiff::SignedDuration::from_nanos(1))?;
    }
    Ok(at)
}

fn read_head(file: &Path, head: &mut [u8]) -> Result<usize> {
    let mut f = File::open(file).with_context(|| format!("opening {}", file.display()))?;
    let mut read = 0;
    while read < head.len() {
        match f.read(&mut head[read..]) {
            Ok(0) => break,
            Ok(n) => read += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e).with_context(|| format!("reading {}", file.display())),
        }
    }
    Ok(read)
}

/// What the file was, as people call it: its extension when that agrees with what is in it.
fn format_name(file: &Path, container: Container) -> String {
    let extension = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let fits = match container {
        Container::Mp4 => ["m4a", "mp4", "mov", "m4v", "m4b", "3gp"].contains(&extension.as_str()),
        Container::Matroska => ["webm", "mkv", "mka"].contains(&extension.as_str()),
        Container::Ogg => ["ogg", "oga", "opus"].contains(&extension.as_str()),
        Container::Wav => ["wav", "wave"].contains(&extension.as_str()),
        Container::Aiff => ["aif", "aiff", "aifc"].contains(&extension.as_str()),
        _ => false,
    };
    match (fits, container) {
        (true, _) if extension == "webm" => "WebM".into(),
        (true, Container::Ogg) if extension != "opus" => "Ogg".into(),
        (true, _) => extension.to_uppercase(),
        (false, Container::Matroska) => "Matroska".into(),
        (false, Container::Ogg) => "Ogg".into(),
        (false, other) => other.extension().to_uppercase(),
    }
}

// MARK: Decoding

/// What decoding a file came to.
struct Decoded {
    /// At 48 kHz.
    samples: u64,
    stats: TrackStats,
    /// Said about the audio, for the meeting: it ended sooner than the file said, say.
    problems: Vec<String>,
    /// The file's tags, as key and value, for when it was made.
    tags: Vec<(String, String)>,
}

/// The file, counting how far into it the decoder has read.
struct Counted {
    file: File,
    at: Arc<AtomicU64>,
    len: u64,
    /// Sizes read in place of the file's, at these offsets: a WAV's RIFF and data sizes, made
    /// as large as they go when the recorder that wrote it hadn't filled them in.
    sizes: Vec<(u64, [u8; 4])>,
}

impl Read for Counted {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let from = self.at.load(Ordering::Relaxed);
        let n = self.file.read(buf)?;
        for (offset, size) in &self.sizes {
            for (i, byte) in size.iter().enumerate() {
                if let Some(slot) = (offset + i as u64).checked_sub(from).filter(|at| *at < n as u64) {
                    buf[slot as usize] = *byte;
                }
            }
        }
        self.at.store(from + n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

impl Seek for Counted {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let at = self.file.seek(to)?;
        self.at.store(at, Ordering::Relaxed);
        Ok(at)
    }
}

impl MediaSource for Counted {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.len)
    }
}

/// Decodes the sound of `file` into a new mono Ogg Opus track at `track`.
fn decode_into(
    file: &Path,
    container: Container,
    track: &Path,
    on_progress: &mut dyn FnMut(f32),
    cancel: &Cancel,
) -> Result<Decoded> {
    let what = name_of(file);
    let damaged = || damaged(&what);
    let no_codec = || {
        unreadable(format!(
            "Runola can’t read the sound in {what}. It reads AAC, MP3, Opus, Vorbis, FLAC, ALAC and PCM audio."
        ))
    };
    let at = Arc::new(AtomicU64::new(0));
    let mut len = 0;
    let mut probe = |no_length: bool| -> Result<symphonia::core::probe::ProbeResult> {
        let opened = File::open(file).with_context(|| format!("opening {}", file.display()))?;
        len = opened.metadata().map(|m| m.len()).unwrap_or(0);
        at.store(0, Ordering::Relaxed);
        let sizes = match no_length {
            true => unfilled_wav_sizes(file),
            false => Vec::new(),
        };
        let counted = Counted { file: opened, at: at.clone(), len, sizes };
        let source = MediaSourceStream::new(Box::new(counted), Default::default());
        let mut hint = Hint::new();
        hint.with_extension(container.extension());
        symphonia::default::get_probe()
            .format(&hint, source, &FormatOptions::default(), &MetadataOptions::default())
            .map_err(|e| {
                log::warn!("probing {}: {e}", file.display());
                damaged()
            })
    };
    // A WAV still being recorded says it is shorter than it is, or nothing at all: what is
    // there is read, as a file that ends early is.
    let mut no_length = false;
    let mut probed = match probe(false) {
        Err(_) if container == Container::Wav => {
            no_length = true;
            probe(true)?
        }
        outcome => outcome?,
    };
    let mut tags = Vec::new();
    if let Some(mut outside) = probed.metadata.get()
        && let Some(revision) = outside.skip_to_latest()
    {
        tags.extend(tags_of(revision));
    }
    let mut format = probed.format;
    if let Some(revision) = format.metadata().skip_to_latest() {
        tags.extend(tags_of(revision));
    }
    let Some(chosen) = format.tracks().iter().find(|t| {
        t.codec_params.codec != CODEC_TYPE_NULL
            && (t.codec_params.sample_rate.is_some() || t.codec_params.codec == CODEC_TYPE_OPUS)
    }) else {
        // A picture's track has no sample rate; sound in a codec Runola lacks still has one.
        let has_sound = format.tracks().iter().any(|t| t.codec_params.sample_rate.is_some());
        return Err(match has_sound {
            true => no_codec(),
            false => unreadable(format!("{what} has no sound in it.")),
        });
    };
    let (id, params) = (chosen.id, chosen.codec_params.clone());
    if let Some(rate) = params.sample_rate.filter(|rate| !RATES.contains(rate)) {
        return Err(odd_rate(&what, rate));
    }
    let mut decoder = Decoder::for_track(&params).map_err(|e| {
        log::warn!("no decoder for {}: {e:#}", file.display());
        no_codec()
    })?;

    let out = File::create(track).with_context(|| format!("creating {}", track.display()))?;
    let mut writer = OggOpusWriter::new(std::io::BufWriter::new(out), crate::capture::BITRATE)?;
    let mut mixed: Vec<f32> = Vec::new();
    let mut resampled: Vec<f32> = Vec::new();
    let mut resampler: Option<(u32, Resampler)> = None;
    let mut peak = 0f32;
    let mut said = -1.0f32;
    let mut problem = None;
    let mut bad_packets = 0u32;
    loop {
        cancel.check()?;
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(DecodeError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            // A new stream chained on (a second Ogg stream, say) is past what a meeting holds.
            Err(DecodeError::ResetRequired) => break,
            Err(e) => {
                log::warn!("reading {} stopped: {e}", file.display());
                problem = Some(e.to_string());
                break;
            }
        };
        if packet.track_id() != id {
            continue;
        }
        mixed.clear();
        let rate = match decoder.decode(&packet, &mut mixed) {
            Ok(rate) => rate,
            Err(e) if bad_packets < DAMAGED_PACKETS_SKIPPED => {
                // A damaged frame here and there is skipped, as players do.
                bad_packets += 1;
                log::debug!("skipping a packet of {}: {e:#}", file.display());
                continue;
            }
            Err(e) => {
                problem = Some(format!("{e:#}"));
                break;
            }
        };
        if !RATES.contains(&rate) {
            return Err(odd_rate(&what, rate));
        }
        let to_write: &[f32] = if rate == SAMPLE_RATE {
            &mixed
        } else {
            if resampler.as_ref().is_none_or(|(from, _)| *from != rate) {
                resampler = Some((rate, Resampler::new(rate, SAMPLE_RATE)));
            }
            let (_, r) = resampler.as_mut().expect("just made");
            resampled.clear();
            for &sample in &mixed {
                r.push(sample, &mut resampled);
            }
            &resampled
        };
        peak = to_write.iter().fold(peak, |peak, s| peak.max(s.abs()));
        writer.push(to_write)?;
        if writer.samples() > LONGEST {
            return Err(unreadable(format!(
                "{what} runs longer than a day, which no meeting does. It may be damaged."
            )));
        }
        let done = (at.load(Ordering::Relaxed) as f32 / len.max(1) as f32).min(1.0);
        if done - said >= 0.005 {
            said = done;
            on_progress(done);
        }
    }
    let samples = writer.samples();
    if samples == 0 {
        return Err(damaged());
    }
    let out = writer.finish()?;
    let out = out.into_inner().map_err(|e| e.into_error()).with_context(|| format!("writing {}", track.display()))?;
    out.sync_all().with_context(|| format!("flushing {} to disk", track.display()))?;
    on_progress(1.0);

    let mut problems = Vec::new();
    // A length past a day is a placeholder (a WAV still being written says 4 GB), not one.
    let expected = params
        .n_frames
        .zip(params.sample_rate)
        .map(|(frames, rate)| frames.saturating_mul(1000) / rate.max(1) as u64)
        .filter(|ms| *ms <= LONGEST * 1000 / SAMPLE_RATE as u64);
    let got = samples * 1000 / SAMPLE_RATE as u64;
    let short = expected.is_some_and(|expected| got + 2000 < expected);
    if problem.is_some() || short {
        let read = match expected.filter(|_| short) {
            Some(expected) => format!("only {} of {} could be read", clock(got), clock(expected)),
            None => format!("only the first {} could be read", clock(got)),
        };
        problems.push(format!("The file ended early: {read}. It may be damaged, or not finished downloading."));
    } else if no_length || expected.is_none() && container == Container::Wav {
        problems.push(format!(
            "The file doesn’t say how long it is, as when it is still being recorded: the {} there was read.",
            clock(got)
        ));
    }
    if bad_packets > 0 {
        log::warn!("{bad_packets} damaged packets skipped in {}", file.display());
    }
    Ok(Decoded { samples, stats: TrackStats { peak: peak.min(1.0) }, problems, tags })
}

/// The sample rates real recordings use lie in here: telephone audio at the low end, studio
/// audio at the top. Outside it the file is damaged, and decoding it would make hours of noise.
const RATES: std::ops::RangeInclusive<u32> = 4_000..=384_000;

/// How long a meeting can be, in samples at 48 kHz: a day.
const LONGEST: u64 = 24 * 60 * 60 * SAMPLE_RATE as u64;

/// Damaged packets skipped, as players skip them, before the file counts as ending there.
const DAMAGED_PACKETS_SKIPPED: u32 = 1000;

fn odd_rate(what: &str, rate: u32) -> anyhow::Error {
    unreadable(format!("{what} says its sound has {rate} samples a second, which no recording has. It may be damaged."))
}

/// Where a WAV's sizes are that a recorder still writing it may have left unfilled: the RIFF
/// size always, and the data chunk's when it says nothing is there. Each is made the largest
/// a size can be, so the sound is read to the end of the file.
fn unfilled_wav_sizes(file: &Path) -> Vec<(u64, [u8; 4])> {
    let most = u32::MAX.to_le_bytes();
    let mut sizes = vec![(4, most)];
    let mut head = Vec::new();
    if File::open(file).and_then(|f| f.take(64 * 1024).read_to_end(&mut head)).is_err() {
        return sizes;
    }
    let mut at = 12usize;
    while let Some(chunk) = head.get(at..at + 8) {
        let size = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]) as usize;
        if &chunk[..4] == b"data" {
            if size == 0 {
                sizes.push((at as u64 + 4, most));
            }
            break;
        }
        // Chunks are padded to an even length.
        let Some(next) = at.checked_add(8 + size + (size & 1)) else { break };
        at = next;
    }
    sizes
}

fn clock(ms: u64) -> String {
    let seconds = (ms + 500) / 1000;
    match seconds >= 3600 {
        true => format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60),
        false => format!("{}:{:02}", seconds / 60, seconds % 60),
    }
}

/// Turns a track's packets into mono samples.
enum Decoder {
    Symphonia(Box<dyn symphonia::core::codecs::Decoder>),
    /// Opus, which Symphonia unwraps but doesn't decode. `skip` is what is left of the
    /// encoder's pre-skip, dropped from the front.
    Opus {
        decoder: audio::Decoder,
        frame: Vec<f32>,
        skip: usize,
    },
}

impl Decoder {
    fn for_track(params: &CodecParameters) -> Result<Decoder> {
        if params.codec != CODEC_TYPE_OPUS {
            let decoder = symphonia::default::get_codecs().make(params, &DecoderOptions::default())?;
            return Ok(Decoder::Symphonia(decoder));
        }
        // The `OpusHead` the container carries: version, channels, pre-skip, …
        let head = params.extra_data.as_deref().filter(|head| head.starts_with(b"OpusHead") && head.len() >= 19);
        if head.is_some_and(|head| head[9] > 2) {
            anyhow::bail!("Opus with {} channels", head.map_or(0, |head| head[9]));
        }
        let pre_skip = params.delay.or_else(|| head.map(|head| u16::from_le_bytes([head[10], head[11]]) as u32));
        Ok(Decoder::Opus {
            decoder: audio::Decoder::new()?,
            frame: vec![0.0; audio::MAX_FRAME],
            skip: pre_skip.unwrap_or(0) as usize,
        })
    }

    /// Decodes one packet, appending its sound to `out` as mono samples. Returns their rate.
    fn decode(&mut self, packet: &Packet, out: &mut Vec<f32>) -> Result<u32> {
        match self {
            Decoder::Symphonia(decoder) => {
                let decoded = decoder.decode(packet)?;
                let spec = *decoded.spec();
                let channels = spec.channels.count().max(1);
                let mut samples = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                samples.copy_interleaved_ref(decoded);
                let scale = 1.0 / channels as f32;
                out.extend(samples.samples().chunks_exact(channels).map(|frame| frame.iter().sum::<f32>() * scale));
                Ok(spec.rate)
            }
            Decoder::Opus { decoder, frame, skip } => {
                let n = decoder.decode(packet.buf(), frame)?;
                let dropped = (*skip).min(n);
                *skip -= dropped;
                out.extend_from_slice(&frame[dropped..n]);
                Ok(SAMPLE_RATE)
            }
        }
    }
}

fn tags_of(revision: &MetadataRevision) -> Vec<(String, String)> {
    revision
        .tags()
        .iter()
        .map(|tag| {
            let key = match tag.std_key {
                Some(StandardTagKey::Date) => "date".to_string(),
                Some(StandardTagKey::OriginalDate) => "originaldate".to_string(),
                _ => tag.key.to_lowercase(),
            };
            (key, tag.value.to_string())
        })
        .collect()
}

// MARK: What the meeting is called and when it was

/// When the recording started: the moment the file says it was made, if it says, else when
/// it was last changed (for a download, about when it arrived). In this computer's time zone.
fn started_at(
    file: &Path,
    container: Container,
    tags: &[(String, String)],
    modified: Option<std::time::SystemTime>,
) -> ZonedDateTime {
    let embedded = match container {
        Container::Mp4 => mp4_created(file),
        Container::Matroska => matroska_created(file),
        _ => None,
    };
    let tagged = || {
        const KEYS: &[&str] =
            &["com.apple.quicktime.creationdate", "creation_time", "date", "originaldate", "icrd", "tdrc", "©day"];
        KEYS.iter().find_map(|key| tags.iter().filter(|(k, _)| k == key).find_map(|(_, value)| moment(value)))
    };
    let modified = || modified.and_then(|at| Timestamp::try_from(at).ok()).filter(plausible);
    let when = embedded.filter(plausible).or_else(tagged).or_else(modified).unwrap_or_else(Timestamp::now);
    // A meeting's id is its start to the nanosecond, so two imports of one file mustn't share
    // one. Nobody reads a start closer than the minute, so the nanoseconds are free to tell
    // them apart: they are this moment's, and [`unique`] makes sure.
    let when = Timestamp::new(when.as_second(), Timestamp::now().subsec_nanosecond()).unwrap_or(when);
    when.to_zoned_datetime(TimeZone::system())
}

/// A date a file was made could be: after digital recordings were common, and not ahead of now.
fn plausible(at: &Timestamp) -> bool {
    let earliest = Timestamp::from_second(788_918_400).expect("1995 is a valid time");
    *at >= earliest && *at <= Timestamp::now() + jiff::SignedDuration::from_hours(24)
}

/// A tag's date and time, if it has a time of day: a bare date, or a year, says too little to
/// place a meeting by. Without an offset it is taken as this computer's time.
fn moment(value: &str) -> Option<Timestamp> {
    let value = value.trim();
    if !value.contains(':') {
        return None;
    }
    if let Ok(at) = value.parse::<Timestamp>() {
        return Some(at).filter(plausible);
    }
    // QuickTime writes offsets without a colon: 2026-11-10T14:02:00-0500.
    let colon = match value.len().checked_sub(5).and_then(|at| value.get(at..)) {
        Some(tail) if tail.starts_with(['+', '-']) && tail[1..].bytes().all(|b| b.is_ascii_digit()) => {
            let cut = value.len() - 2;
            format!("{}:{}", &value[..cut], &value[cut..])
        }
        _ => value.replace(' ', "T"),
    };
    if let Ok(at) = colon.parse::<Timestamp>() {
        return Some(at).filter(plausible);
    }
    let civil = colon.parse::<jiff::civil::DateTime>().ok()?;
    civil.to_zoned_datetime(TimeZone::system()).ok().map(|z| z.timestamp()).filter(plausible)
}

/// When an MP4 or MOV says it was made: `moov/mvhd`'s creation time, in seconds since 1904.
fn mp4_created(file: &Path) -> Option<Timestamp> {
    let mut f = std::io::BufReader::new(File::open(file).ok()?);
    let end = f.get_ref().metadata().ok()?.len();
    let moov = find_box(&mut f, 0, end, b"moov")?;
    let (mvhd, _) = find_box(&mut f, moov.0, moov.1, b"mvhd")?;
    f.seek(SeekFrom::Start(mvhd)).ok()?;
    let mut version = [0u8; 4];
    f.read_exact(&mut version).ok()?;
    let seconds = if version[0] == 1 {
        let mut b = [0u8; 8];
        f.read_exact(&mut b).ok()?;
        u64::from_be_bytes(b)
    } else {
        let mut b = [0u8; 4];
        f.read_exact(&mut b).ok()?;
        u32::from_be_bytes(b) as u64
    };
    // Unset, as many tools leave it.
    if seconds == 0 {
        return None;
    }
    const FROM_1904: i64 = 2_082_844_800;
    Timestamp::from_second(i64::try_from(seconds).ok()? - FROM_1904).ok()
}

/// The box `kind` among those from `start` to `end`: where its contents start and end.
fn find_box(f: &mut (impl Read + Seek), start: u64, end: u64, kind: &[u8; 4]) -> Option<(u64, u64)> {
    // Every size is read from the file, so none is trusted to add up.
    let mut at = start;
    while at.checked_add(8)? <= end {
        f.seek(SeekFrom::Start(at)).ok()?;
        let mut header = [0u8; 8];
        f.read_exact(&mut header).ok()?;
        let (size, mut body) = (u32::from_be_bytes(header[..4].try_into().ok()?) as u64, at + 8);
        let size = match size {
            0 => end - at,
            1 => {
                let mut large = [0u8; 8];
                f.read_exact(&mut large).ok()?;
                body += 8;
                u64::from_be_bytes(large)
            }
            size => size,
        };
        if size < body - at {
            return None;
        }
        let next = at.checked_add(size)?;
        if &header[4..] == kind {
            return Some((body, next.min(end)));
        }
        if next > end {
            return None;
        }
        at = next;
    }
    None
}

/// When a WebM or MKV says it was made: the segment's `DateUTC`, in nanoseconds since 2001.
fn matroska_created(file: &Path) -> Option<Timestamp> {
    const SEGMENT: u32 = 0x1853_8067;
    const INFO: u32 = 0x1549_A966;
    const DATE_UTC: u32 = 0x4461;
    const CLUSTER: u32 = 0x1F43_B675;
    // The segment's info comes before its first cluster, near the start.
    let mut head = Vec::new();
    File::open(file).ok()?.take(1 << 20).read_to_end(&mut head).ok()?;
    let mut at = 0;
    while let Some((id, size, body)) = ebml_element(&head, at) {
        match id {
            SEGMENT | INFO => at = body,
            DATE_UTC if size == Some(8) => {
                let ns = i64::from_be_bytes(head.get(body..body + 8)?.try_into().ok()?);
                const FROM_2001: i64 = 978_307_200;
                return Timestamp::from_nanosecond(ns as i128 + FROM_2001 as i128 * 1_000_000_000).ok();
            }
            CLUSTER => return None,
            _ => at = body + size?,
        }
    }
    None
}

/// The element at `at`: its id, its size (`None` when unknown), and where its body starts.
fn ebml_element(data: &[u8], at: usize) -> Option<(u32, Option<usize>, usize)> {
    let first = *data.get(at)?;
    let id_len = first.leading_zeros() as usize + 1;
    if id_len > 4 {
        return None;
    }
    let id = data.get(at..at + id_len)?.iter().fold(0u32, |id, b| id << 8 | *b as u32);
    let size_at = at + id_len;
    let first = *data.get(size_at)?;
    let size_len = first.leading_zeros() as usize + 1;
    if size_len > 8 {
        return None;
    }
    let mut size = (first as u64) & (0xFF >> size_len);
    let mut unknown = size == (0xFF >> size_len) as u64;
    for b in data.get(size_at + 1..size_at + size_len)? {
        size = size << 8 | *b as u64;
        unknown &= *b == 0xFF;
    }
    let size = (!unknown).then(|| usize::try_from(size).ok()).flatten();
    Some((id, size, size_at + size_len))
}

/// A meeting's name from its file's: `Weekly_sync (2026-11-10 14:02 GMT-5).mp4` is "Weekly
/// sync". Names that say nothing (`zoom_0`, `audio1234567890`, `New Recording 3`,
/// `GMT20261110-150322_Recording_1920x1080`) leave the meeting untitled, so the notes name it.
pub fn title_from(file: &Path) -> String {
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if is_meet_code(&stem) {
        return DEFAULT_TITLE.to_string();
    }
    let mut title = stem.replace('_', " ");
    if !title.contains(' ') {
        title = title.replace(['-', '.'], " ");
    }
    // Meet's "(2026-11-10 14:02 GMT-5)" and a browser's "(1)" for a second download.
    loop {
        let trimmed = title.trim_end();
        let cut = trimmed
            .strip_suffix(')')
            .and_then(|inside| inside.rfind('(').map(|open| (open, &inside[open + 1..])))
            .filter(|(_, inside)| inside.chars().any(|c| c.is_ascii_digit()));
        match cut {
            Some((open, _)) => title.truncate(open),
            None => break,
        }
    }
    let words: Vec<&str> = title.split_whitespace().filter(|w| *w != "-").collect();
    let says_nothing = |word: &str| {
        let lower = word.to_lowercase();
        let letters: String = lower.chars().filter(|c| c.is_alphabetic()).collect();
        const EMPTY: &[&str] = &[
            "recording",
            "rec",
            "audio",
            "video",
            "zoom",
            "meet",
            "new",
            "voice",
            "memo",
            "untitled",
            "copy",
            "gmt",
            "x",
        ];
        letters.is_empty() || EMPTY.contains(&letters.as_str()) || is_meet_code(&lower)
    };
    if words.iter().all(|w| says_nothing(w)) {
        return DEFAULT_TITLE.to_string();
    }
    // Dates and times at either end are said by the meeting's own date.
    let dated = |word: &&str| word.chars().all(|c| c.is_ascii_digit() || "-:.".contains(c));
    let start = words.iter().position(|w| !dated(w)).unwrap_or(0);
    let end = words.iter().rposition(|w| !dated(w)).map_or(words.len(), |at| at + 1);
    let mut words = words[start..end].to_vec();
    // "Weekly sync - Recording", "Weekly sync Recording".
    while words.len() > 1 && words.last().is_some_and(|w| w.eq_ignore_ascii_case("recording")) {
        words.pop();
    }
    words.join(" ")
}

/// Meet's room codes: `abc-defg-hij`.
fn is_meet_code(word: &str) -> bool {
    let parts: Vec<&str> = word.split('-').collect();
    parts.len() == 3
        && [3, 4, 3]
            .iter()
            .zip(&parts)
            .all(|(n, part)| part.len() == *n && part.bytes().all(|b| b.is_ascii_lowercase()))
}

#[cfg(test)]
mod tests;
