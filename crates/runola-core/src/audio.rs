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
const MAX_FRAME: usize = 5760;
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
            let end = if self.packets_on_page >= PACKETS_PER_PAGE {
                self.packets_on_page = 0;
                PacketWriteEndInfo::EndPage
            } else {
                PacketWriteEndInfo::NormalPacket
            };
            self.ogg.write_packet(prev, self.serial, end, granule)?;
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

struct Decoder(*mut sys::OpusDecoder);

impl Decoder {
    fn new() -> Result<Self> {
        let mut err = 0;
        let ptr = unsafe { sys::opus_decoder_create(SAMPLE_RATE as i32, 1, &mut err) };
        check(err, "creating Opus decoder")?;
        Ok(Decoder(ptr))
    }

    fn decode(&mut self, packet: &[u8], out: &mut [f32]) -> Result<usize> {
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

/// Decodes a mono Ogg Opus stream to 48 kHz samples.
pub fn decode_ogg_opus<R: Read + Seek>(input: R) -> Result<Vec<f32>> {
    let mut reader = PacketReader::new(input);
    let head = reader.read_packet()?.context("empty Ogg stream")?;
    ensure!(head.data.starts_with(b"OpusHead") && head.data.len() >= 19, "not an Ogg Opus stream");
    ensure!(head.data[9] == 1, "expected a mono track, found {} channels", head.data[9]);
    let pre_skip = u16::from_le_bytes([head.data[10], head.data[11]]) as usize;
    reader.read_packet()?.context("missing OpusTags packet")?;

    let mut decoder = Decoder::new()?;
    let mut samples = Vec::new();
    let mut frame = vec![0f32; MAX_FRAME];
    let mut last_granule = 0;
    while let Some(packet) = reader.read_packet()? {
        let n = decoder.decode(&packet.data, &mut frame)?;
        samples.extend_from_slice(&frame[..n]);
        last_granule = packet.absgp_page();
    }
    // A stream cut off by a crash has no trimming granule; keep what decoded.
    let end = (last_granule as usize).min(samples.len());
    let start = pre_skip.min(end);
    Ok(samples[start..end].to_vec())
}

pub fn read_ogg_opus(path: &Path) -> Result<Vec<f32>> {
    let file = std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    decode_ogg_opus(std::io::BufReader::new(file)).with_context(|| format!("decoding {}", path.display()))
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
