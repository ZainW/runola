//! Faster playback that keeps voices at their own pitch: WSOLA (waveform similarity overlap-add).
//!
//! The recording is cut into overlapping frames 30 ms long. Each is laid down half a frame after
//! the last, but read from `speed` times as far along the recording, so the same audio takes
//! less time. Where exactly each frame is read from is nudged by up to 7.5 ms, to wherever it
//! best continues the frame before it, so the waves line up and nothing warbles or clicks.
//! Frames are faded in and out with a Hann window, whose halves add up to exactly one: at 1×
//! the output is the recording itself.

use anyhow::Result;

/// Frame length, the hop between frames as played, and how far a frame may be nudged, in
/// samples at 48 kHz.
const FRAME: usize = 1440;
const HOP: usize = FRAME / 2;
const TOLERANCE: usize = 360;
/// The fastest and slowest it will play.
pub(crate) const SPEED_RANGE: std::ops::RangeInclusive<f64> = 0.5..=2.0;

/// Where the audio comes from: the meeting's mix, or a test signal.
pub(crate) trait Source {
    /// Fills `out` from the current place on. Returns how many samples it had; fewer than
    /// `out.len()` means it has ended.
    fn read(&mut self, out: &mut [f32]) -> usize;
    fn seek(&mut self, sample: u64) -> Result<()>;
}

pub(crate) struct Stretch<S> {
    source: S,
    window: Vec<f32>,
    /// What has been read from the source and is still needed, starting at sample `base`.
    input: Vec<f32>,
    base: u64,
    /// Where the source ended, once it has.
    end: Option<u64>,
    /// Where in the recording the next frame belongs, before any nudge.
    next: f64,
    /// Where the last frame was actually read from.
    last: Option<u64>,
    /// The second half of the last frame, faded out, which the next frame is added to.
    tail: Vec<f32>,
    /// The hop being played, how much of it has been, and where in the recording it starts
    /// and how fast it moves through it.
    hop: Vec<f32>,
    played: usize,
    hop_at: f64,
    hop_speed: f64,
    finished: bool,
}

impl<S: Source> Stretch<S> {
    /// Starts at the beginning of `source`.
    pub(crate) fn new(source: S) -> Stretch<S> {
        let window =
            (0..FRAME).map(|i| 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / FRAME as f64).cos() as f32).collect();
        let mut stretch = Stretch {
            source,
            window,
            input: Vec::new(),
            base: 0,
            end: None,
            next: 0.0,
            last: None,
            tail: vec![0.0; HOP],
            hop: Vec::new(),
            played: 0,
            hop_at: 0.0,
            hop_speed: 1.0,
            finished: false,
        };
        stretch.restart(0);
        stretch
    }

    /// Moves to `sample` in the recording. What plays next fades in over 15 ms.
    pub(crate) fn seek(&mut self, sample: u64) -> Result<()> {
        self.restart(sample);
        self.source.seek(sample)
    }

    fn restart(&mut self, sample: u64) {
        self.input.clear();
        self.base = sample;
        self.end = None;
        self.next = sample as f64;
        self.last = None;
        self.tail.fill(0.0);
        self.hop.clear();
        self.played = 0;
        self.hop_at = sample as f64;
        self.hop_speed = 1.0;
        self.finished = false;
    }

    /// Where in the recording the next sample read comes from, in samples.
    pub(crate) fn position(&self) -> f64 {
        let at = self.hop_at + self.played as f64 * self.hop_speed;
        self.end.map_or(at, |end| at.min(end as f64))
    }

    /// Fills `out` with the recording played at `speed`. Returns how many samples it filled;
    /// fewer than `out.len()` means the recording is over.
    pub(crate) fn read(&mut self, out: &mut [f32], speed: f64) -> usize {
        let mut filled = 0;
        while filled < out.len() {
            if self.played == self.hop.len() && !self.step(speed) {
                break;
            }
            let n = (out.len() - filled).min(self.hop.len() - self.played);
            out[filled..filled + n].copy_from_slice(&self.hop[self.played..self.played + n]);
            (filled, self.played) = (filled + n, self.played + n);
        }
        filled
    }

    /// Makes the next hop. False once there is nothing left to play.
    fn step(&mut self, speed: f64) -> bool {
        if self.finished {
            return false;
        }
        let speed = speed.clamp(*SPEED_RANGE.start(), *SPEED_RANGE.end());
        if self.end.is_some_and(|end| self.next >= end as f64) {
            // Past the end: the last frame's fade-out is the last of it.
            self.hop.clone_from(&self.tail);
            self.tail.fill(0.0);
            (self.played, self.hop_at, self.hop_speed, self.finished) = (0, self.next, 0.0, true);
            return true;
        }
        let ideal = self.next.round().max(self.base as f64) as u64;
        let from = match self.last {
            None => ideal,
            // At 1× the frame that carries straight on from the last is the recording itself.
            Some(last) if speed == 1.0 => last + HOP as u64,
            Some(last) => self.best(last + HOP as u64, ideal),
        };
        self.fill(from + FRAME as u64);
        let frame = &self.input[(from - self.base) as usize..][..FRAME];
        self.hop.resize(HOP, 0.0);
        for i in 0..HOP {
            self.hop[i] = self.tail[i] + frame[i] * self.window[i];
            self.tail[i] = frame[HOP + i] * self.window[HOP + i];
        }
        if speed == 1.0 {
            self.next = from as f64;
        }
        (self.played, self.hop_at, self.hop_speed) = (0, self.next, speed);
        self.next += HOP as f64 * speed;
        self.last = Some(from);
        // Keep only what a later frame can still read.
        let keep = (from + HOP as u64).min((self.next as u64).saturating_sub(TOLERANCE as u64)).max(self.base);
        self.input.drain(..(keep - self.base) as usize);
        self.base = keep;
        true
    }

    /// Where near `ideal` a frame best carries on from the audio at `natural`, which is where
    /// the last frame would have gone on. A coarse look, then a fine one around the best.
    fn best(&mut self, natural: u64, ideal: u64) -> u64 {
        let lo = ideal.saturating_sub(TOLERANCE as u64).max(self.base);
        let hi = ideal + TOLERANCE as u64;
        self.fill((hi + HOP as u64).max(natural + HOP as u64));
        let at = |sample: u64| (sample - self.base) as usize;
        let target = &self.input[at(natural)..][..HOP];
        let score = |from: u64, stride: usize| {
            let candidate = &self.input[at(from)..][..HOP];
            let (mut together, mut energy) = (0.0f32, 0.0f32);
            for i in (0..HOP).step_by(stride) {
                together += target[i] * candidate[i];
                energy += candidate[i] * candidate[i];
            }
            together / (energy + 1e-9).sqrt()
        };
        // Ties, as in silence, go to where the frame belongs.
        let mut found = (ideal, score(ideal, 2));
        for from in (lo..=hi).step_by(4) {
            let s = score(from, 2);
            if s > found.1 {
                found = (from, s);
            }
        }
        let coarse = found.0;
        found.1 = score(coarse, 1);
        for from in coarse.saturating_sub(3).max(lo)..=(coarse + 3).min(hi) {
            let s = score(from, 1);
            if s > found.1 {
                found = (from, s);
            }
        }
        found.0
    }

    /// Reads from the source until the input reaches `sample`, with silence past its end.
    fn fill(&mut self, sample: u64) {
        let wanted = (sample - self.base) as usize;
        while self.input.len() < wanted && self.end.is_none() {
            let have = self.input.len();
            self.input.resize(have + 2048, 0.0);
            let n = self.source.read(&mut self.input[have..]);
            self.input.truncate(have + n);
            if n < 2048 {
                self.end = Some(self.base + self.input.len() as u64);
            }
        }
        if self.input.len() < wanted {
            self.input.resize(wanted, 0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A recording held in memory.
    struct Samples {
        data: Vec<f32>,
        at: usize,
    }

    impl Source for Samples {
        fn read(&mut self, out: &mut [f32]) -> usize {
            let n = out.len().min(self.data.len().saturating_sub(self.at));
            out[..n].copy_from_slice(&self.data[self.at..self.at + n]);
            self.at += n;
            n
        }
        fn seek(&mut self, sample: u64) -> Result<()> {
            self.at = (sample as usize).min(self.data.len());
            Ok(())
        }
    }

    fn stretch(data: Vec<f32>) -> Stretch<Samples> {
        Stretch::new(Samples { data, at: 0 })
    }

    /// A voice-like sound: a buzz whose pitch glides between 110 and 220 Hz, with overtones,
    /// rising and falling in loudness as syllables do.
    fn voice(seconds: f64) -> Vec<f32> {
        let mut phase = 0.0f64;
        (0..(seconds * 48_000.0) as usize)
            .map(|i| {
                let t = i as f64 / 48_000.0;
                phase += std::f64::consts::TAU * (165.0 + 55.0 * (t * 1.3).sin()) / 48_000.0;
                let buzz: f64 = (1..6).map(|h| (phase * h as f64).sin() / h as f64).sum();
                (buzz * 0.25 * (0.6 + 0.4 * (t * 4.0 * std::f64::consts::TAU).sin())) as f32
            })
            .collect()
    }

    fn sine(seconds: f64, hz: f64) -> Vec<f32> {
        (0..(seconds * 48_000.0) as usize)
            .map(|i| (std::f64::consts::TAU * hz * i as f64 / 48_000.0).sin() as f32 * 0.5)
            .collect()
    }

    /// Everything it plays, read `chunk` samples at a time.
    fn play_all(s: &mut Stretch<Samples>, speed: f64, chunk: usize) -> Vec<f32> {
        let mut out = Vec::new();
        let mut buf = vec![0f32; chunk];
        loop {
            let n = s.read(&mut buf, speed);
            out.extend_from_slice(&buf[..n]);
            if n < chunk {
                return out;
            }
        }
    }

    fn largest_step(samples: &[f32]) -> f32 {
        samples.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
    }

    /// The quietest and loudest 5 ms of a stretch of the 0.5 tone, as rms (the tone is 0.354).
    fn loudness_range(samples: &[f32]) -> (f32, f32) {
        samples
            .as_chunks::<240>()
            .0
            .iter()
            .map(|block| (block.iter().map(|x| x * x).sum::<f32>() / 240.0).sqrt())
            .fold((f32::MAX, 0.0), |(lo, hi), rms| (lo.min(rms), hi.max(rms)))
    }

    #[test]
    fn faster_takes_proportionally_less_time() {
        let input = voice(6.0);
        for speed in [1.0, 1.25, 1.5, 2.0] {
            let out = play_all(&mut stretch(input.clone()), speed, 512);
            let expected = input.len() as f64 / speed;
            assert!(
                (out.len() as f64 - expected).abs() <= (FRAME + HOP) as f64,
                "at {speed}×: {} samples, expected about {expected}",
                out.len()
            );
        }
    }

    #[test]
    fn at_normal_speed_it_is_the_recording_itself() {
        let input = voice(2.0);
        let out = play_all(&mut stretch(input.clone()), 1.0, 300);
        assert!(out.len() >= input.len());
        // The first hop fades in, as after any seek; from there on it is sample for sample.
        let worst = (HOP..input.len()).map(|i| (out[i] - input[i]).abs()).fold(0.0, f32::max);
        assert!(worst < 1e-5, "differs by {worst}");
    }

    #[test]
    fn frames_join_without_clicks_or_dips() {
        // A pure tone shows any seam: a jump between samples, or a dip in loudness where two
        // frames overlap out of phase.
        let input = sine(3.0, 210.0);
        let input_step = largest_step(&input);
        for speed in [1.25, 1.5, 2.0] {
            let out = play_all(&mut stretch(input.clone()), speed, 777);
            let settled = &out[FRAME..out.len() - FRAME];
            let step = largest_step(settled);
            assert!(step <= input_step * 1.15, "at {speed}×: a step of {step} where the tone moves {input_step}");
            // Loudness over each 5 ms stays that of the tone.
            let (lo, hi) = loudness_range(settled);
            assert!(lo > 0.33 && hi < 0.38, "at {speed}×: 5 ms stretches from {lo} to {hi} rms, the tone is 0.354");
            // And it is the same note: a 210 Hz tone crosses zero 420 times a second.
            let crossings = settled.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
            let hz = crossings as f64 / 2.0 / (settled.len() as f64 / 48_000.0);
            assert!((hz - 210.0).abs() < 2.0, "at {speed}×: the tone is at {hz} Hz");
        }
    }

    #[test]
    fn how_it_is_read_does_not_change_what_it_plays() {
        let input = voice(2.0);
        let whole = play_all(&mut stretch(input.clone()), 1.5, 4096);
        for chunk in [1, 37, 720, 1000] {
            assert_eq!(play_all(&mut stretch(input.clone()), 1.5, chunk), whole, "read {chunk} at a time");
        }
    }

    #[test]
    fn changing_speed_mid_way_is_seamless() {
        let input = sine(3.0, 180.0);
        let mut s = stretch(input.clone());
        let mut out = Vec::new();
        let mut buf = vec![0f32; 1000];
        for speed in [1.0, 2.0, 1.25, 1.0, 1.5, 1.0] {
            for _ in 0..12 {
                let n = s.read(&mut buf, speed);
                out.extend_from_slice(&buf[..n]);
            }
        }
        let settled = &out[FRAME..out.len() - FRAME];
        assert!(largest_step(settled) <= largest_step(&input) * 1.15);
        let (lo, hi) = loudness_range(settled);
        assert!(lo > 0.33 && hi < 0.38, "5 ms stretches from {lo} to {hi} rms, the tone is 0.354");
    }

    #[test]
    fn the_position_follows_what_is_played_at_every_speed() {
        let input = voice(8.0);
        for speed in [1.0, 1.25, 1.5, 2.0] {
            let mut s = stretch(input.clone());
            assert_eq!(s.position(), 0.0);
            let mut buf = vec![0f32; 480];
            let mut played = 0;
            for _ in 0..100 {
                played += s.read(&mut buf, speed);
                // Half a second of output is `speed` half-seconds of the recording, to within
                // how far a frame may be nudged.
                let expected = played as f64 * speed;
                assert!(
                    (s.position() - expected).abs() <= TOLERANCE as f64,
                    "at {speed}×, {played} played: at {} not {expected}",
                    s.position()
                );
            }
            // A seek lands exactly where it was asked to, and plays from there.
            s.seek(96_000).unwrap();
            assert_eq!(s.position(), 96_000.0);
            s.read(&mut buf, speed);
            assert!((s.position() - (96_000.0 + 480.0 * speed)).abs() <= TOLERANCE as f64);
            // It ends at the end of the recording, saying so.
            let rest = play_all(&mut s, speed, 480);
            assert!(rest.len() as f64 <= (input.len() - 96_000) as f64 / speed + (FRAME + HOP) as f64);
            assert_eq!(s.position(), input.len() as f64);
            assert_eq!(s.read(&mut buf, speed), 0, "nothing more after the end");
        }
    }

    #[test]
    fn a_seek_fades_in_rather_than_clicking() {
        let mut s = stretch(vec![0.8; 48_000]);
        s.seek(10_000).unwrap();
        let mut buf = vec![0f32; HOP];
        s.read(&mut buf, 1.5);
        assert!(buf[0].abs() < 0.01 && largest_step(&buf) < 0.01, "it starts from silence and rises smoothly");
    }
}
