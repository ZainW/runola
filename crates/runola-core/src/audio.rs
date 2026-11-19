//! Mono 48 kHz Ogg Opus, the format every track is stored in.

use std::ffi::{CStr, c_int};
use std::io::{Read, Seek, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context, Result, bail, ensure};
use ogg::{PacketReader, PacketWriteEndInfo, PacketWriter};
use opusic_sys as sys;

pub const SAMPLE_RATE: u32 = 48_000;
/// 20 ms, the frame size Opus is tuned for.
const FRAME: usize = 960;
/// Largest frame an Opus packet can decode to (120 ms).
pub(crate) const MAX_FRAME: usize = 5760;
/// Flush a page every second so a crash loses at most that much audio.
const PACKETS_PER_PAGE: u32 = 50;

fn check(code: c_int, what: &str) -> Result<()> {
    if code >= 0 {
        return Ok(());
    }
    let reason = unsafe { CStr::from_ptr(sys::opus_strerror(code)) }.to_string_lossy();
    bail!("{what}: {reason}");
}

struct Encoder(*mut sys::OpusEncoder);

// The encoder is only ever used from the thread that owns the writer.
unsafe impl Send for Encoder {}

impl Encoder {
    fn voice(bitrate: i32) -> Result<Self> {
        let mut err = 0;
        let ptr = unsafe { sys::opus_encoder_create(SAMPLE_RATE as i32, 1, sys::OPUS_APPLICATION_VOIP, &mut err) };
        check(err, "creating Opus encoder")?;
        let enc = Encoder(ptr);
        unsafe {
            check(
                sys::opus_encoder_ctl(enc.0, sys::OPUS_SET_BITRATE_REQUEST, bitrate as c_int),
                "setting Opus bitrate",
            )?;
            check(
                sys::opus_encoder_ctl(enc.0, sys::OPUS_SET_SIGNAL_REQUEST, sys::OPUS_SIGNAL_VOICE),
                "setting Opus signal type",
            )?;
        }
        Ok(enc)
    }

    fn lookahead(&self) -> Result<u16> {
        let mut samples: c_int = 0;
        let code =
            unsafe { sys::opus_encoder_ctl(self.0, sys::OPUS_GET_LOOKAHEAD_REQUEST, &mut samples as *mut c_int) };
        check(code, "reading Opus lookahead")?;
        Ok(samples as u16)
    }

    fn encode(&mut self, frame: &[f32], out: &mut [u8]) -> Result<usize> {
        debug_assert_eq!(frame.len(), FRAME);
        let n = unsafe {
            sys::opus_encode_float(self.0, frame.as_ptr(), FRAME as c_int, out.as_mut_ptr(), out.len() as i32)
        };
        check(n, "encoding Opus frame")?;
        Ok(n as usize)
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe { sys::opus_encoder_destroy(self.0) }
    }
}

/// Streams mono f32 samples into an Ogg Opus file.
pub struct OggOpusWriter<W: Write> {
    ogg: PacketWriter<'static, W>,
    encoder: Encoder,
    serial: u32,
    pre_skip: u64,
    /// Samples pushed by the caller.
    pushed: u64,
    /// Samples handed to the encoder, which lags `pushed` by less than a frame.
    encoded: u64,
    buffer: Vec<f32>,
    /// The last packet is held back so `finish` can mark it end-of-stream.
    held: Option<(Vec<u8>, u64)>,
    packets_on_page: u32,
}

impl<W: Write> OggOpusWriter<W> {
    pub fn new(out: W, bitrate: i32) -> Result<Self> {
        let encoder = Encoder::voice(bitrate)?;
        let pre_skip = encoder.lookahead()?;
        static OPENED: AtomicU32 = AtomicU32::new(0);
        let serial = std::process::id().wrapping_mul(0x9E37_79B1) ^ OPENED.fetch_add(1, Ordering::Relaxed);
        let mut ogg = PacketWriter::new(out);

        let mut head = Vec::with_capacity(19);
        head.extend_from_slice(b"OpusHead");
        head.push(1); // version
        head.push(1); // channels
        head.extend_from_slice(&pre_skip.to_le_bytes());
        head.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
        head.extend_from_slice(&0i16.to_le_bytes()); // output gain
        head.push(0); // channel mapping family: mono/stereo
        ogg.write_packet(head, serial, PacketWriteEndInfo::EndPage, 0)?;

        let vendor = concat!("runola ", env!("CARGO_PKG_VERSION"));
        let mut tags = Vec::new();
        tags.extend_from_slice(b"OpusTags");
        tags.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
        tags.extend_from_slice(vendor.as_bytes());
        tags.extend_from_slice(&0u32.to_le_bytes()); // no user comments
        ogg.write_packet(tags, serial, PacketWriteEndInfo::EndPage, 0)?;
        ogg.inner_mut().flush()?;

        Ok(Self {
            ogg,
            encoder,
            serial,
            pre_skip: pre_skip as u64,
            pushed: 0,
            encoded: 0,
            buffer: Vec::with_capacity(FRAME * 4),
            held: None,
            packets_on_page: 0,
        })
    }

    /// Samples written so far, which is also the track's length at 48 kHz.
    pub fn samples(&self) -> u64 {
        self.pushed
    }

    /// Where the stream is going, to sync it to disk say. Writing to it directly would corrupt it.
    pub fn sink(&mut self) -> &mut W {
        self.ogg.inner_mut()
    }

    pub fn push(&mut self, samples: &[f32]) -> Result<()> {
        self.pushed += samples.len() as u64;
        self.buffer.extend_from_slice(samples);
        let mut at = 0;
        while self.buffer.len() - at >= FRAME {
            let frame: [f32; FRAME] = self.buffer[at..at + FRAME].try_into().unwrap();
            self.encode_frame(&frame)?;
            at += FRAME;
        }
        self.buffer.drain(..at);
        Ok(())
    }

    pub fn push_silence(&mut self, mut samples: u64) -> Result<()> {
        let zeros = [0.0f32; FRAME];
        while samples > 0 {
            let n = samples.min(FRAME as u64) as usize;
            self.push(&zeros[..n])?;
            samples -= n as u64;
        }
        Ok(())
    }

    fn encode_frame(&mut self, frame: &[f32; FRAME]) -> Result<()> {
        let mut packet = vec![0u8; 1500];
        let len = self.encoder.encode(frame, &mut packet)?;
        packet.truncate(len);
        self.encoded += FRAME as u64;
        if let Some((prev, granule)) = self.held.replace((packet, self.encoded)) {
            self.packets_on_page += 1;
            let page_done = self.packets_on_page >= PACKETS_PER_PAGE;
            let end = if page_done { PacketWriteEndInfo::EndPage } else { PacketWriteEndInfo::NormalPacket };
            self.ogg.write_packet(prev, self.serial, end, granule)?;
            if page_done {
                self.packets_on_page = 0;
                // A buffered sink would otherwise hold the page back, and cut one in half on a crash.
                self.ogg.inner_mut().flush()?;
            }
        }
        Ok(())
    }

    /// Flushes the encoder and closes the stream, returning the sink.
    pub fn finish(mut self) -> Result<W> {
        // The decoder drops `pre_skip` samples from the front, so the encoder
        // has to be fed that many extra before the caller's audio is all out.
        let target = self.pushed + self.pre_skip;
        let mut tail = std::mem::take(&mut self.buffer);
        while self.encoded < target || self.held.is_none() {
            tail.resize(FRAME, 0.0);
            let frame: [f32; FRAME] = tail[..FRAME].try_into().unwrap();
            self.encode_frame(&frame)?;
            tail.clear();
        }
        let (last, _) = self.held.take().expect("a packet is always held after encoding");
        // A final granule short of the encoded total tells decoders where to trim.
        self.ogg.write_packet(last, self.serial, PacketWriteEndInfo::EndStream, target)?;
        let mut out = self.ogg.into_inner();
        out.flush()?;
        Ok(out)
    }
}

/// An Opus decoder at 48 kHz, mono: a stereo stream is mixed down as it is decoded.
pub(crate) struct Decoder(*mut sys::OpusDecoder);

impl Decoder {
    pub(crate) fn new() -> Result<Self> {
        let mut err = 0;
        let ptr = unsafe { sys::opus_decoder_create(SAMPLE_RATE as i32, 1, &mut err) };
        check(err, "creating Opus decoder")?;
        Ok(Decoder(ptr))
    }

    /// Decodes one packet into `out`, which takes [`MAX_FRAME`] samples, returning how many.
    pub(crate) fn decode(&mut self, packet: &[u8], out: &mut [f32]) -> Result<usize> {
        let n = unsafe {
            sys::opus_decode_float(
                self.0,
                packet.as_ptr(),
                packet.len() as i32,
                out.as_mut_ptr(),
                (out.len()) as c_int,
                0,
            )
        };
        check(n, "decoding Opus packet")?;
        Ok(n as usize)
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { sys::opus_decoder_destroy(self.0) }
    }
}

/// The next packet, or `None` at the end of the stream. A recording cut off by a crash can end
/// part-way through a page; every page before it is whole, so that counts as the end too.
fn next_packet<R: Read + Seek>(reader: &mut PacketReader<R>) -> Result<Option<ogg::Packet>> {
    match reader.read_packet() {
        Err(ogg::OggReadError::ReadError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
        other => Ok(other?),
    }
}

/// Reads the two header packets, returning the pre-skip.
fn read_headers<R: Read + Seek>(reader: &mut PacketReader<R>) -> Result<u64> {
    let head = reader.read_packet()?.context("empty Ogg stream")?;
    ensure!(head.data.starts_with(b"OpusHead") && head.data.len() >= 19, "not an Ogg Opus stream");
    ensure!(head.data[9] == 1, "expected a mono track, found {} channels", head.data[9]);
    reader.read_packet()?.context("missing OpusTags packet")?;
    Ok(u16::from_le_bytes([head.data[10], head.data[11]]) as u64)
}

/// How a streaming decode went.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Decoded {
    /// Samples handed out.
    pub samples: u64,
    /// Why decoding stopped before the end of the stream, if it did. Everything before the
    /// damage was still handed out.
    pub damage: Option<String>,
}

/// Samples handed to the callback at a time, about a second.
const CHUNK: usize = 48_000;

/// Decodes a mono Ogg Opus stream to 48 kHz samples a chunk at a time, so a long track never
/// has to be in memory at once. `each` gets the samples in order, in chunks of about a second.
///
/// A stream cut off by a crash ends at its last whole page. A damaged page ends the stream
/// there: what came before it is kept, and [`Decoded::damage`] says what went wrong. Only a
/// stream that isn't Ogg Opus at all is an error.
pub fn decode_ogg_opus_chunks<R: Read + Seek>(input: R, mut each: impl FnMut(&[f32])) -> Result<Decoded> {
    let mut reader = PacketReader::new(input);
    let pre_skip = read_headers(&mut reader)?;
    let mut skip = pre_skip;
    let mut decoder = Decoder::new()?;
    let mut frame = vec![0f32; MAX_FRAME];
    // The final page's granule trims the encoder's padding off the end, which is less than a
    // packet, so the last `MAX_FRAME` samples are held back until the end is known.
    let mut pending = Vec::with_capacity(CHUNK + 2 * MAX_FRAME);
    let mut decoded = Decoded::default();
    let mut end = u64::MAX;
    loop {
        let packet = match next_packet(&mut reader) {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(e) => {
                decoded.damage = Some(format!("{e:#}"));
                break;
            }
        };
        let n = match decoder.decode(&packet.data, &mut frame) {
            Ok(n) => n,
            Err(e) => {
                decoded.damage = Some(format!("{e:#}"));
                break;
            }
        };
        let skipped = (skip as usize).min(n);
        skip -= skipped as u64;
        pending.extend_from_slice(&frame[skipped..n]);
        // Granules count the pre-skip too.
        end = packet.absgp_page();
        if pending.len() >= CHUNK + MAX_FRAME {
            let ready = pending.len() - MAX_FRAME;
            each(&pending[..ready]);
            decoded.samples += ready as u64;
            pending.drain(..ready);
        }
    }
    // A stream cut off by a crash has no trimming granule; it keeps all that decoded.
    let keep = end.saturating_sub(pre_skip).saturating_sub(decoded.samples);
    pending.truncate(keep.min(pending.len() as u64) as usize);
    if !pending.is_empty() {
        each(&pending);
        decoded.samples += pending.len() as u64;
    }
    Ok(decoded)
}
/// Decodes a mono Ogg Opus stream to 48 kHz samples, all at once. Damage part-way is logged
/// and what came before it kept; [`decode_ogg_opus_chunks`] says so to the caller instead.
pub fn decode_ogg_opus<R: Read + Seek>(input: R) -> Result<Vec<f32>> {
    let mut samples = Vec::new();
    let decoded = decode_ogg_opus_chunks(input, |chunk| samples.extend_from_slice(chunk))?;
    if let Some(damage) = decoded.damage {
        log::warn!("audio damaged after {} samples, kept what came before: {damage}", decoded.samples);
    }
    Ok(samples)
}

pub fn read_ogg_opus(path: &Path) -> Result<Vec<f32>> {
    let file = std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    decode_ogg_opus(std::io::BufReader::new(file)).with_context(|| format!("decoding {}", path.display()))
}

/// [`decode_ogg_opus_chunks`] on a file.
pub fn read_ogg_opus_chunks(path: &Path, each: impl FnMut(&[f32])) -> Result<Decoded> {
    let file = std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    decode_ogg_opus_chunks(std::io::BufReader::new(file), each).with_context(|| format!("decoding {}", path.display()))
}

/// Changes a stream's sample rate as it arrives, by drawing straight lines between samples.
/// Plain, but speech survives it well, and devices rarely differ from 48 kHz by much.
pub struct Resampler {
    /// Input samples per output sample.
    step: f64,
    /// When the next output falls, between the previous input sample (0) and the next (1).
    next: f64,
    previous: f32,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        Self { step: from.max(1) as f64 / to.max(1) as f64, next: 1.0, previous: 0.0 }
    }

    /// Takes one input sample and appends whatever output it completes.
    pub fn push(&mut self, sample: f32, out: &mut Vec<f32>) {
        while self.next <= 1.0 {
            out.push(self.previous + (sample - self.previous) * self.next as f32);
            self.next += self.step;
        }
        self.next -= 1.0;
        self.previous = sample;
    }
}

/// The rate speech models listen at.
pub const SPEECH_RATE: u32 = 16_000;

/// Brings 48 kHz audio down to 16 kHz for transcription. Everything above 8 kHz would fold
/// back as noise, so it is filtered out first.
pub fn to_speech_rate(samples: &[f32]) -> Vec<f32> {
    // A windowed-sinc low-pass at 7.2 kHz: 63 taps, Blackman window.
    const TAPS: usize = 63;
    let cutoff = 7_200.0 / SAMPLE_RATE as f32;
    let middle = (TAPS - 1) as f32 / 2.0;
    let mut kernel: Vec<f32> = (0..TAPS)
        .map(|i| {
            let x = i as f32 - middle;
            let sinc = if x == 0.0 {
                2.0 * cutoff
            } else {
                (std::f32::consts::TAU * cutoff * x).sin() / (std::f32::consts::PI * x)
            };
            let phase = std::f32::consts::TAU * i as f32 / (TAPS - 1) as f32;
            sinc * (0.42 - 0.5 * phase.cos() + 0.08 * (2.0 * phase).cos())
        })
        .collect();
    let gain: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|k| *k /= gain);

    let half = TAPS / 2;
    (0..samples.len() / 3)
        .map(|n| {
            let centre = n * 3;
            let from = centre.saturating_sub(half);
            let to = (centre + half + 1).min(samples.len());
            // Where the kernel hangs off either end, the missing audio counts as silence.
            let skipped = half.saturating_sub(centre);
            samples[from..to].iter().zip(&kernel[skipped..]).map(|(s, k)| s * k).sum()
        })
        .collect()
}

// The decoder is only ever used from the thread that owns its reader.
unsafe impl Send for Decoder {}

/// How much audio is decoded and thrown away after a seek, so the decoder has settled by the
/// time its output is heard.
const PRE_ROLL: u64 = 3840;

/// Where a page starts in the file, and how many samples (counting the pre-skip) the packets
/// before it decode to.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PageStart {
    offset: u64,
    before: u64,
}

/// Lists the pages from `offset` on that start with a whole packet, reading only their headers.
/// Stops quietly at the end of the file, or at a page cut short or damaged.
fn index_pages<R: Read + Seek>(mut file: R, offset: u64) -> std::io::Result<Vec<PageStart>> {
    let mut pages = Vec::new();
    let length = file.seek(std::io::SeekFrom::End(0))?;
    let mut at = offset;
    let mut before = 0;
    file.seek(std::io::SeekFrom::Start(at))?;
    let mut header = [0u8; 27];
    let mut segments = [0u8; 255];
    loop {
        if file.read_exact(&mut header).is_err() || &header[..4] != b"OggS" {
            break;
        }
        let count = header[26] as usize;
        if file.read_exact(&mut segments[..count]).is_err() {
            break;
        }
        let body: u64 = segments[..count].iter().map(|&s| s as u64).sum();
        let next = at + 27 + count as u64 + body;
        if next > length {
            break;
        }
        // A page that continues a packet from the one before can't be started from.
        if header[5] & 1 == 0 {
            pages.push(PageStart { offset: at, before });
        }
        let granule = u64::from_le_bytes(header[6..14].try_into().unwrap());
        // -1 means no packet ends on this page.
        if granule != u64::MAX {
            before = granule;
        }
        at = next;
        file.seek(std::io::SeekFrom::Start(at))?;
    }
    Ok(pages)
}

/// Reads a track a little at a time, from any point in it, for playback.
pub struct TrackReader {
    path: std::path::PathBuf,
    reader: PacketReader<std::io::BufReader<std::fs::File>>,
    decoder: Decoder,
    pre_skip: u64,
    /// Where the audio pages start, read the first time the track is sought in.
    pages: Option<Vec<PageStart>>,
    /// Where the first audio page starts, just after the headers.
    audio_offset: u64,
    /// Decoded samples still to throw away before the next one that counts.
    discard: u64,
    ready: std::collections::VecDeque<f32>,
    /// The index of the next sample `read` will hand out.
    position: u64,
    frame: Vec<f32>,
}

impl TrackReader {
    pub fn open(path: &Path) -> Result<Self> {
        let file = std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let mut reader = PacketReader::new(std::io::BufReader::new(file));
        let pre_skip = read_headers(&mut reader).with_context(|| format!("reading {}", path.display()))?;
        // Both headers end their pages, so the audio starts on a page of its own.
        let audio_offset = reader.get_mut().stream_position()?;
        Ok(Self {
            path: path.to_path_buf(),
            reader,
            decoder: Decoder::new()?,
            pre_skip,
            pages: None,
            audio_offset,
            discard: pre_skip,
            ready: Default::default(),
            position: 0,
            frame: vec![0.0; MAX_FRAME],
        })
    }

    /// The index of the next sample `read` will hand out.
    pub fn position(&self) -> u64 {
        self.position
    }

    /// Moves to `sample`. The pages are indexed by their headers the first time, so after that
    /// this finds its page by bisecting and decodes at most a page's worth of packets.
    pub fn seek(&mut self, sample: u64) -> Result<()> {
        if self.pages.is_none() {
            let file = std::fs::File::open(&self.path).with_context(|| format!("opening {}", self.path.display()))?;
            self.pages = Some(index_pages(std::io::BufReader::new(file), self.audio_offset)?);
        }
        let pages = self.pages.as_deref().unwrap_or_default();
        self.decoder = Decoder::new()?;
        self.ready.clear();
        self.position = sample;
        // Positions in the stream count the pre-skip samples too.
        let target = sample + self.pre_skip;
        let start_from = target.saturating_sub(PRE_ROLL);
        // The last page that starts at or before where decoding has to begin.
        let page = pages.partition_point(|page| page.before <= start_from).checked_sub(1).map(|i| pages[i]);
        let PageStart { offset, before } = page.unwrap_or(PageStart { offset: self.audio_offset, before: 0 });
        self.reader.seek_bytes(std::io::SeekFrom::Start(offset))?;
        let mut at = before;
        while let Some(packet) = next_packet(&mut self.reader)? {
            let length = packet_samples(&packet.data)?;
            if at + length + PRE_ROLL <= target {
                at += length;
                continue;
            }
            self.discard = target.saturating_sub(at);
            self.decode(&packet.data)?;
            return Ok(());
        }
        // Past the end: there is nothing left to read.
        self.discard = 0;
        Ok(())
    }

    fn decode(&mut self, packet: &[u8]) -> Result<()> {
        let n = self.decoder.decode(packet, &mut self.frame)?;
        let skip = (self.discard as usize).min(n);
        self.discard -= skip as u64;
        self.ready.extend(&self.frame[skip..n]);
        Ok(())
    }

    /// Fills `out` with the next samples. Returns fewer than asked only at the end of the track.
    pub fn read(&mut self, out: &mut [f32]) -> Result<usize> {
        while self.ready.len() < out.len() {
            let Some(packet) = next_packet(&mut self.reader)? else { break };
            self.decode(&packet.data)?;
        }
        let n = out.len().min(self.ready.len());
        for (slot, sample) in out.iter_mut().zip(self.ready.drain(..n)) {
            *slot = sample;
        }
        self.position += n as u64;
        Ok(n)
    }
}

/// How many samples an Opus packet decodes to, without decoding it.
fn packet_samples(packet: &[u8]) -> Result<u64> {
    let length = unsafe { sys::opus_packet_get_nb_samples(packet.as_ptr(), packet.len() as i32, SAMPLE_RATE as i32) };
    check(length, "reading an Opus packet's length")?;
    Ok(length as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn tone(samples: usize) -> Vec<f32> {
        (0..samples).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / SAMPLE_RATE as f32).sin() * 0.4).collect()
    }

    fn roundtrip(input: &[f32], chunk: usize) -> Vec<f32> {
        let mut writer = OggOpusWriter::new(Cursor::new(Vec::new()), 32_000).unwrap();
        for part in input.chunks(chunk) {
            writer.push(part).unwrap();
        }
        let bytes = writer.finish().unwrap().into_inner();
        decode_ogg_opus(Cursor::new(bytes)).unwrap()
    }

    #[test]
    fn length_survives_a_roundtrip_exactly() {
        for len in [1, 959, 960, 961, 48_000, 48_000 + 317] {
            assert_eq!(roundtrip(&tone(len), 1024).len(), len, "length {len}");
        }
    }

    #[test]
    fn a_recording_cut_off_mid_page_keeps_every_page_before_it() {
        let mut writer = OggOpusWriter::new(Cursor::new(Vec::new()), 32_000).unwrap();
        writer.push(&tone(3 * 48_000)).unwrap();
        // As a crash leaves it: never finished, and the last page only partly on disk.
        let mut bytes = writer.ogg.into_inner().into_inner();
        bytes.truncate(bytes.len() - 100);
        let audio = decode_ogg_opus(Cursor::new(bytes)).unwrap();
        assert!((40_000..3 * 48_000).contains(&audio.len()), "the first second survives: {}", audio.len());
    }

    #[test]
    fn empty_recording_is_a_valid_empty_stream() {
        assert!(roundtrip(&[], 1024).is_empty());
    }

    #[test]
    fn audio_content_is_preserved() {
        let input = tone(48_000);
        let output = roundtrip(&input, 441);
        let energy = |s: &[f32]| (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt();
        // Skip the codec's attack at the very start.
        let (a, b) = (energy(&input[4800..]), energy(&output[4800..]));
        assert!((a - b).abs() / a < 0.1, "rms in {a}, out {b}");
    }

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|x| x * x).sum::<f32>() / samples.len().max(1) as f32).sqrt()
    }

    /// Two seconds of silence, then two of tone, on disk.
    fn quiet_then_loud() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("track.ogg");
        let mut writer = OggOpusWriter::new(std::fs::File::create(&path).unwrap(), 32_000).unwrap();
        writer.push_silence(96_000).unwrap();
        writer.push(&tone(96_000)).unwrap();
        writer.finish().unwrap();
        (dir, path)
    }

    #[test]
    fn a_track_reads_back_in_pieces_the_same_as_all_at_once() {
        let (_dir, path) = quiet_then_loud();
        let whole = read_ogg_opus(&path).unwrap();
        let mut reader = TrackReader::open(&path).unwrap();
        let mut pieces = Vec::new();
        let mut chunk = [0f32; 1000];
        loop {
            let n = reader.read(&mut chunk).unwrap();
            pieces.extend_from_slice(&chunk[..n]);
            if n < chunk.len() {
                break;
            }
        }
        // The streaming reader does not trim the encoder's padding at the very end.
        assert!(pieces.len() >= whole.len() && pieces.len() - whole.len() < 960, "{} vs {}", pieces.len(), whole.len());
        assert_eq!(pieces[..whole.len()], whole[..]);
        assert_eq!(reader.position(), pieces.len() as u64);
    }

    #[test]
    fn seeking_lands_on_the_right_moment() {
        let (_dir, path) = quiet_then_loud();
        let mut reader = TrackReader::open(&path).unwrap();
        let mut half_second = vec![0f32; 24_000];

        // Just before the tone starts there is silence, and the tone begins on time.
        reader.seek(96_000 - 24_000).unwrap();
        reader.read(&mut half_second).unwrap();
        assert!(rms(&half_second) < 0.01, "still silent: {}", rms(&half_second));
        reader.read(&mut half_second).unwrap();
        assert!(rms(&half_second) > 0.2, "the tone has begun: {}", rms(&half_second));
        assert_eq!(reader.position(), 96_000 + 24_000);

        // Backwards works too, and so does asking for a moment past the end.
        reader.seek(1000).unwrap();
        reader.read(&mut half_second).unwrap();
        assert!(rms(&half_second) < 0.01);
        reader.seek(10_000_000).unwrap();
        assert_eq!(reader.read(&mut half_second).unwrap(), 0);
    }

    /// Opus bytes of `input`, finished or cut off as a crash leaves them.
    fn encoded(input: &[f32], finish: bool) -> Vec<u8> {
        let mut writer = OggOpusWriter::new(Cursor::new(Vec::new()), 32_000).unwrap();
        writer.push(input).unwrap();
        if finish { writer.finish().unwrap().into_inner() } else { writer.ogg.into_inner().into_inner() }
    }

    #[test]
    fn decoding_in_chunks_gives_the_same_audio_as_all_at_once() {
        let bytes = encoded(&tone(5 * 48_000 + 123), true);
        let whole = decode_ogg_opus(Cursor::new(bytes.clone())).unwrap();
        let mut chunks = Vec::new();
        let mut pieces = Vec::new();
        let decoded = decode_ogg_opus_chunks(Cursor::new(bytes), |chunk| {
            chunks.push(chunk.len());
            pieces.extend_from_slice(chunk);
        })
        .unwrap();
        assert_eq!(pieces, whole);
        assert_eq!(decoded, Decoded { samples: whole.len() as u64, damage: None });
        assert!(chunks.len() > 3 && chunks.iter().all(|&n| n <= CHUNK + 2 * MAX_FRAME), "{chunks:?}");
    }

    #[test]
    fn a_damaged_page_ends_the_stream_and_keeps_what_came_before() {
        let mut bytes = encoded(&tone(6 * 48_000), true);
        // Spoil a byte in the middle of the file: that page fails its checksum.
        let middle = bytes.len() / 2;
        bytes[middle] ^= 0xff;
        let pages = index_pages(Cursor::new(bytes.clone()), 0).unwrap();
        let spoiled = pages[pages.partition_point(|page| page.offset <= middle as u64) - 1];
        let pre_skip = read_headers(&mut PacketReader::new(Cursor::new(bytes.clone()))).unwrap();
        let mut kept = 0;
        let decoded = decode_ogg_opus_chunks(Cursor::new(bytes.clone()), |chunk| kept += chunk.len()).unwrap();
        assert!(decoded.damage.is_some());
        assert_eq!(decoded.samples, kept as u64);
        assert!(spoiled.before >= 2 * 48_000, "{spoiled:?}");
        assert_eq!(kept as u64, spoiled.before - pre_skip, "every page before the spoiled one survives");
        // All at once, the same audio comes back rather than an error.
        assert_eq!(decode_ogg_opus(Cursor::new(bytes)).unwrap().len(), kept);
    }

    #[test]
    fn a_stream_that_is_not_opus_is_still_an_error() {
        assert!(decode_ogg_opus_chunks(Cursor::new(b"not audio at all".to_vec()), |_| ()).is_err());
        assert!(decode_ogg_opus_chunks(Cursor::new(Vec::new()), |_| ()).is_err());
    }

    #[test]
    fn the_page_index_stops_at_a_page_cut_short() {
        let mut bytes = encoded(&tone(5 * 48_000), false);
        let whole = index_pages(Cursor::new(bytes.clone()), 0).unwrap();
        bytes.truncate(bytes.len() - 10);
        let cut = index_pages(Cursor::new(bytes), 0).unwrap();
        assert_eq!(cut.len(), whole.len() - 1);
        assert_eq!(cut[..], whole[..cut.len()]);
        assert!(whole.windows(2).all(|w| w[0].offset < w[1].offset && w[0].before <= w[1].before));
    }

    #[test]
    fn seeking_through_the_index_matches_walking_from_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("track.ogg");
        let mut writer = OggOpusWriter::new(std::fs::File::create(&path).unwrap(), 32_000).unwrap();
        // A minute that changes all the time, so landing a packet off would show.
        let audio: Vec<f32> =
            (0..60 * 48_000).map(|i| ((i as f32 * 0.37).sin() * (i as f32 * 0.0011).cos()) * 0.4).collect();
        writer.push(&audio).unwrap();
        writer.finish().unwrap();

        let mut indexed = TrackReader::open(&path).unwrap();
        let mut walking = TrackReader::open(&path).unwrap();
        let (mut a, mut b) = (vec![0f32; 4000], vec![0f32; 4000]);
        for at in [0, 1, 959, 960, 3840, 3841, 48_000, 1_000_003, 2_000_000, 59 * 48_000, 60 * 48_000 - 10, 70 * 48_000]
        {
            indexed.seek(at).unwrap();
            // No index: the seek walks every packet from the first.
            walking.pages = Some(Vec::new());
            walking.seek(at).unwrap();
            let (n, m) = (indexed.read(&mut a).unwrap(), walking.read(&mut b).unwrap());
            assert_eq!(n, m, "at {at}");
            assert_eq!(a[..n], b[..m], "at {at}");
            assert_eq!(indexed.position(), at + n as u64);
        }
        assert!(indexed.pages.as_ref().unwrap().len() > 50);
    }

    #[test]
    fn resampling_keeps_length_pitch_and_level() {
        let convert = |from: u32, to: u32| {
            let mut resampler = Resampler::new(from, to);
            let mut out = Vec::new();
            for i in 0..from {
                resampler.push((i as f32 * 440.0 * std::f32::consts::TAU / from as f32).sin() * 0.5, &mut out);
            }
            out
        };
        for (from, to) in [(44_100, 48_000), (48_000, 44_100), (96_000, 48_000), (16_000, 48_000)] {
            let out = convert(from, to);
            // The last input sample has no successor to draw a line to, so a few outputs are owed.
            let owed = (to / from).max(1) as i64;
            assert!(
                (out.len() as i64 - to as i64).abs() <= owed,
                "{from} to {to}: one second stays one second, got {}",
                out.len()
            );
            assert!((rms(&out) - 0.3536).abs() < 0.01, "{from} to {to}: the level is kept: {}", rms(&out));
            // A 440 Hz tone crosses zero 880 times a second at any rate.
            let crossings = out.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
            assert!((878..=882).contains(&crossings), "{from} to {to}: the pitch is kept: {crossings} crossings");
        }
        let same = convert(48_000, 48_000);
        assert_eq!(same.len(), 48_000);
    }

    #[test]
    fn speech_rate_audio_keeps_voices_and_drops_what_would_alias() {
        let sine = |hz: f32| -> Vec<f32> {
            (0..48_000).map(|i| (i as f32 * hz * std::f32::consts::TAU / 48_000.0).sin() * 0.5).collect()
        };
        let voice = to_speech_rate(&sine(1_000.0));
        assert_eq!(voice.len(), 16_000);
        assert!(
            (rms(&voice[100..15_900]) - 0.3536).abs() < 0.01,
            "a 1 kHz tone passes untouched: {}",
            rms(&voice[100..15_900])
        );
        // 12 kHz would land on 4 kHz at the new rate if it got through.
        let hiss = to_speech_rate(&sine(12_000.0));
        assert!(rms(&hiss[100..15_900]) < 0.003, "12 kHz is gone: {}", rms(&hiss[100..15_900]));
        assert!(to_speech_rate(&[]).is_empty());
    }

    #[test]
    fn silence_padding_counts_towards_length() {
        let mut writer = OggOpusWriter::new(Cursor::new(Vec::new()), 32_000).unwrap();
        writer.push(&tone(1000)).unwrap();
        writer.push_silence(5000).unwrap();
        assert_eq!(writer.samples(), 6000);
        let bytes = writer.finish().unwrap().into_inner();
        assert_eq!(decode_ogg_opus(Cursor::new(bytes)).unwrap().len(), 6000);
    }
}
