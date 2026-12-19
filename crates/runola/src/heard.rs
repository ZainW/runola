//! What each side of a call has sounded like for the last minute, kept while it records. A
//! level bar shows this instant; this answers "has the other side been coming through?", which
//! is what someone glances over to check.

use std::collections::VecDeque;

/// Samples kept for each side: a minute of them.
pub const KEPT: usize = 120;
/// Seconds between samples.
const EVERY: f64 = 0.5;
/// A meter position at or under this is silence: about -45 dBFS, a little over the -48 dB foot
/// of the meter and the -50 dBFS under which a saved track counts as having no audio. It is
/// also the level the strip draws as a dot, so the words never disagree with the picture.
pub const SILENT: f32 = 0.0625;
/// A side silent this long, in seconds, while the other is heard, is said in words.
const QUIET_AFTER: f64 = 30.0;

/// One side of the call: your microphone, or everyone else.
#[derive(Clone, Debug, Default)]
pub struct Side {
    /// Meter positions, 0 to 1, oldest first. Each is the loudest level seen since the one
    /// before it, so a short word isn't lost between samples.
    samples: VecDeque<f32>,
    /// The loudest level since the last sample was taken.
    loudest: f32,
    /// When the next sample is due, in seconds into the recording.
    due: f64,
    /// When sound last came from this side, in seconds into the recording.
    last_heard: Option<f64>,
}

impl Side {
    fn feed(&mut self, seconds: f64, level: f32) {
        let level = level.clamp(0.0, 1.0);
        self.loudest = self.loudest.max(level);
        if level > SILENT {
            self.last_heard = Some(seconds);
        }
        // Hidden in the tray the recorder is read once a second: more than one sample is due,
        // and all but the first take the level as it is now. A longer gap is not made up.
        self.due = self.due.max(seconds - KEPT as f64 * EVERY);
        while seconds >= self.due {
            if self.samples.len() == KEPT {
                self.samples.pop_front();
            }
            self.samples.push_back(self.loudest.max(level));
            self.loudest = 0.0;
            self.due += EVERY;
        }
    }

    /// The samples kept, oldest first.
    pub fn samples(&self) -> impl DoubleEndedIterator<Item = f32> + ExactSizeIterator + '_ {
        self.samples.iter().copied()
    }

    /// How long this side has been silent at `seconds` into the recording, if it was heard
    /// before. A side never heard has nothing to compare with: it may have nothing to say yet.
    fn silent_for(&self, seconds: f64) -> Option<f64> {
        self.last_heard.map(|at| (seconds - at).max(0.0))
    }
}

/// Which side of the call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Mic,
    System,
}

/// Both sides of the call being recorded.
#[derive(Clone, Debug, Default)]
pub struct Heard {
    pub mic: Side,
    pub system: Side,
}

impl Heard {
    /// Takes in the two levels as they are `seconds` into the recording.
    pub fn feed(&mut self, seconds: f64, mic: f32, system: f32) {
        self.mic.feed(seconds, mic);
        self.system.feed(seconds, system);
    }

    /// The side that has gone quiet at `seconds` into the recording, and for how many seconds:
    /// it was heard earlier, nothing has come from it for half a minute, and the other side
    /// has been heard in that time. Both sides silent is a pause in the conversation, not a
    /// fault, and is never said.
    pub fn gone_quiet(&self, seconds: f64) -> Option<(Which, u32)> {
        let quiet = |side: &Side| side.silent_for(seconds).filter(|silent| *silent >= QUIET_AFTER);
        let heard = |side: &Side| side.silent_for(seconds).is_some_and(|silent| silent < QUIET_AFTER);
        match (quiet(&self.mic), quiet(&self.system)) {
            (Some(silent), None) if heard(&self.system) => Some((Which::Mic, silent as u32)),
            (None, Some(silent)) if heard(&self.mic) => Some((Which::System, silent as u32)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A recording fed ten times a second from `from` to `to`, with each side's level by time.
    fn fed(heard: &mut Heard, from: f64, to: f64, mic: impl Fn(f64) -> f32, system: impl Fn(f64) -> f32) {
        let mut t = from;
        while t < to {
            heard.feed(t, mic(t), system(t));
            t += 0.1;
        }
    }

    #[test]
    fn a_sample_is_the_loudest_level_since_the_one_before() {
        let mut side = Side::default();
        side.feed(0.0, 0.0);
        side.feed(0.1, 0.9);
        side.feed(0.2, 0.0);
        side.feed(0.5, 0.1);
        assert_eq!(side.samples().collect::<Vec<_>>(), [0.0, 0.9]);
    }

    #[test]
    fn a_minute_is_kept_and_no_more() {
        let mut heard = Heard::default();
        fed(&mut heard, 0.0, 200.0, |_| 0.5, |_| 0.0);
        assert_eq!(heard.mic.samples().len(), KEPT);
    }

    #[test]
    fn a_reading_once_a_second_fills_both_samples_due() {
        let mut side = Side::default();
        for second in 0..4 {
            side.feed(second as f64, 0.4);
        }
        assert_eq!(side.samples().collect::<Vec<_>>(), [0.4; 7]);
    }

    #[test]
    fn a_long_gap_between_readings_is_not_filled_with_made_up_sound() {
        let mut side = Side::default();
        side.feed(0.0, 0.5);
        side.feed(3600.0, 0.5);
        assert_eq!(side.samples().len(), KEPT);
    }

    #[test]
    fn a_side_that_stops_while_the_other_talks_is_said_after_half_a_minute() {
        let mut heard = Heard::default();
        fed(&mut heard, 0.0, 100.0, |_| 0.6, |t| if t < 50.0 { 0.6 } else { 0.0 });
        assert_eq!(heard.gone_quiet(70.0), None, "twenty seconds is a pause");
        assert_eq!(heard.gone_quiet(92.0).map(|(which, _)| which), Some(Which::System));
        assert_eq!(heard.gone_quiet(92.0).map(|(_, seconds)| seconds), Some(42));
    }

    #[test]
    fn sound_coming_back_takes_the_line_away() {
        let mut heard = Heard::default();
        fed(&mut heard, 0.0, 100.0, |_| 0.6, |t| if t < 50.0 { 0.6 } else { 0.0 });
        heard.feed(100.0, 0.6, 0.6);
        assert_eq!(heard.gone_quiet(100.0), None);
    }

    #[test]
    fn both_sides_silent_is_a_pause_not_a_fault() {
        let mut heard = Heard::default();
        fed(&mut heard, 0.0, 100.0, |t| if t < 50.0 { 0.6 } else { 0.0 }, |t| if t < 55.0 { 0.6 } else { 0.0 });
        assert_eq!(heard.gone_quiet(100.0), None);
    }

    #[test]
    fn a_side_never_heard_is_not_called_quiet() {
        // Alone before anyone joins: there has been nothing to hear yet.
        let mut heard = Heard::default();
        fed(&mut heard, 0.0, 100.0, |_| 0.6, |_| 0.0);
        assert_eq!(heard.gone_quiet(100.0), None);
    }

    #[test]
    fn a_noise_floor_counts_as_silence() {
        let mut heard = Heard::default();
        fed(&mut heard, 0.0, 100.0, |t| if t < 50.0 { 0.6 } else { 0.05 }, |_| 0.6);
        assert_eq!(heard.gone_quiet(100.0).map(|(which, _)| which), Some(Which::Mic));
    }
}
