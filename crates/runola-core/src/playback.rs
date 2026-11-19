//! Playing a meeting back: both tracks mixed into one, from any moment in it.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use anyhow::Result;

use crate::audio::{SAMPLE_RATE, TrackReader};

use stretch::{SPEED_RANGE, Source, Stretch};

/// What the player and its audio thread both see.
pub(crate) struct Shared {
    /// The next sample of the recording to be played, and the seek it was played since, in
    /// one word (see [`pack`]), so the audio thread can't report from before a seek over the
    /// position the seek set.
    playhead: AtomicU64,
    /// The seeks asked for, counted, wrapping at [`SEEK_MASK`].
    seeks: AtomicU32,
    playing: AtomicBool,
    /// Playback ran off the end of the recording.
    ended: AtomicBool,
    /// How fast it plays, 1.0 being as recorded, as the bits of an `f32`.
    speed: AtomicU32,
}

/// The playhead's low bits count seeks; the rest, 40 bits, hold the sample: eight months at
/// 48 kHz.
const SEEK_BITS: u32 = 24;
const SEEK_MASK: u32 = (1 << SEEK_BITS) - 1;

fn pack(sample: u64, seek: u32) -> u64 {
    (sample.min(u64::MAX >> SEEK_BITS) << SEEK_BITS) | (seek & SEEK_MASK) as u64
}

fn unpack(playhead: u64) -> (u64, u32) {
    (playhead >> SEEK_BITS, playhead as u32 & SEEK_MASK)
}

impl Default for Shared {
    fn default() -> Self {
        Shared {
            playhead: AtomicU64::new(0),
            seeks: AtomicU32::new(0),
            playing: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            speed: AtomicU32::new(1f32.to_bits()),
        }
    }
}

impl Shared {
    fn speed(&self) -> f64 {
        f32::from_bits(self.speed.load(Ordering::Relaxed)) as f64
    }

    /// Asks for a seek to `sample`, which shows as the position at once. Gives the seek's
    /// number, which the audio thread is sent with it.
    fn ask_seek(&self, sample: u64) -> u32 {
        let seek = self.seeks.fetch_add(1, Ordering::Relaxed).wrapping_add(1) & SEEK_MASK;
        self.playhead.store(pack(sample, seek), Ordering::Relaxed);
        self.ended.store(false, Ordering::Relaxed);
        seek
    }

    /// Whether `seek` is the last one asked for. One that isn't can be skipped: a later one is
    /// on its way, as when an arrow key is held down.
    fn is_latest(&self, seek: u32) -> bool {
        self.seeks.load(Ordering::Relaxed) & SEEK_MASK == seek
    }

    /// The audio thread, having made seek `seek` last, says where in the recording it has got
    /// to, in samples. Said from before a newer seek, it is ignored.
    fn played_to(&self, sample: f64, seek: u32) {
        let sample = sample.max(0.0).round() as u64;
        let _ = self.playhead.try_update(Ordering::Relaxed, Ordering::Relaxed, |playhead| {
            (unpack(playhead).1 == seek).then(|| pack(sample, seek))
        });
    }

    fn position(&self) -> u64 {
        unpack(self.playhead.load(Ordering::Relaxed)).0
    }
}

pub(crate) enum Command {
    Play,
    Pause,
    /// Go to this sample; the number is the seek's, from [`Shared::ask_seek`].
    Seek(u64, u32),
    Quit,
}

/// The meeting's mix at the speed it is played.
pub(crate) type Stretched = Stretch<Mixer>;

/// The two tracks of a meeting, read together.
pub(crate) struct Mixer {
    tracks: Vec<TrackReader>,
    /// Tracks whose last seek failed, which stay silent rather than play the wrong moment.
    silent: Vec<bool>,
    scratch: Vec<f32>,
}

impl Mixer {
    /// Opens whichever tracks exist. A meeting recorded without a microphone has only one.
    pub(crate) fn open(tracks: &[&Path]) -> Result<Mixer> {
        let mut open = Vec::new();
        let mut problem = None;
        for path in tracks {
            match TrackReader::open(path) {
                Ok(track) => open.push(track),
                Err(e) => problem = Some(e),
            }
        }
        match (open.is_empty(), problem) {
            (true, Some(e)) => Err(e),
            (true, None) => anyhow::bail!("this meeting has no recording"),
            _ => Ok(Mixer { silent: vec![false; open.len()], tracks: open, scratch: Vec::new() }),
        }
    }
}

impl Source for Mixer {
    /// Moves every track, even when one can't move. Says the first that couldn't.
    fn seek(&mut self, sample: u64) -> Result<()> {
        let mut failed = None;
        for (track, silent) in self.tracks.iter_mut().zip(&mut self.silent) {
            let moved = track.seek(sample);
            *silent = moved.is_err();
            failed = failed.or(moved.err());
        }
        failed.map_or(Ok(()), Err)
    }

    /// Fills `out` with the mix. Returns how many samples had audio behind them; less than
    /// `out.len()` means every track has ended.
    fn read(&mut self, out: &mut [f32]) -> usize {
        out.fill(0.0);
        self.scratch.resize(out.len(), 0.0);
        let mut longest = 0;
        for (track, _) in self.tracks.iter_mut().zip(&self.silent).filter(|(_, silent)| !**silent) {
            // A track that fails mid-way falls silent; the other one keeps playing.
            let n = track.read(&mut self.scratch).unwrap_or(0);
            longest = longest.max(n);
            for (mixed, sample) in out.iter_mut().zip(&self.scratch[..n]) {
                *mixed = (*mixed + sample).clamp(-1.0, 1.0);
            }
        }
        longest
    }
}

/// Plays a meeting's recording. Starts paused at the beginning.
pub struct Player {
    shared: Arc<Shared>,
    backend: platform::Handle,
}

impl Player {
    pub fn open(mic: &Path, system: &Path) -> Result<Player> {
        let mixer = Mixer::open(&[mic, system])?;
        let shared = Arc::new(Shared::default());
        let backend = platform::start(Stretch::new(mixer), shared.clone())?;
        Ok(Player { shared, backend })
    }

    pub fn play(&self) {
        // Playing from the end starts over.
        if self.shared.ended.load(Ordering::Relaxed) {
            self.backend.send(Command::Seek(0, self.shared.ask_seek(0)));
        }
        // Said at once, not when the audio thread gets to it: whoever asks straight after
        // pressing Play would otherwise hear it is paused, and stop watching the playhead.
        self.shared.playing.store(true, Ordering::Relaxed);
        self.backend.send(Command::Play);
    }

    pub fn pause(&self) {
        self.shared.playing.store(false, Ordering::Relaxed);
        self.backend.send(Command::Pause);
    }

    pub fn seek(&self, seconds: f64) {
        let sample = (seconds.max(0.0) * SAMPLE_RATE as f64) as u64;
        // Shown at once, so a scrubber does not jump back while the audio thread catches up.
        self.backend.send(Command::Seek(sample, self.shared.ask_seek(sample)));
    }

    /// Plays at `speed` times as fast as it was recorded, from 0.5 to 2, with voices kept at
    /// their own pitch. It takes effect within 15 ms, playing or not.
    pub fn set_speed(&self, speed: f64) {
        let speed = speed.clamp(*SPEED_RANGE.start(), *SPEED_RANGE.end()) as f32;
        self.shared.speed.store(speed.to_bits(), Ordering::Relaxed);
    }

    /// Seconds into the recording.
    pub fn position(&self) -> f64 {
        self.shared.position() as f64 / SAMPLE_RATE as f64
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::Relaxed)
    }
}

mod stretch;

#[cfg(all(target_os = "linux", not(feature = "cpal-backend")))]
#[path = "playback/pipewire.rs"]
mod platform;

#[cfg(any(not(target_os = "linux"), feature = "cpal-backend"))]
#[path = "playback/cpal.rs"]
mod platform;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::OggOpusWriter;

    fn track(dir: &Path, name: &str, seconds: u64, level: f32) -> std::path::PathBuf {
        let path = dir.join(name);
        let mut writer = OggOpusWriter::new(std::fs::File::create(&path).unwrap(), 32_000).unwrap();
        let tone: Vec<f32> = (0..seconds * 48_000).map(|i| (i as f32 * 0.06).sin() * level).collect();
        writer.push(&tone).unwrap();
        writer.finish().unwrap();
        path
    }

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn both_tracks_are_heard_and_a_missing_one_is_not_fatal() {
        let dir = tempfile::tempdir().unwrap();
        let (mic, system) = (track(dir.path(), "mic.ogg", 1, 0.2), track(dir.path(), "system.ogg", 2, 0.2));
        let mut second = vec![0f32; 48_000];

        let mut both = Mixer::open(&[&mic, &system]).unwrap();
        assert_eq!(both.read(&mut second), 48_000);
        let together = rms(&second[4800..]);
        // The shorter track ends; the longer one carries on alone.
        assert_eq!(both.read(&mut second), 48_000);
        let alone = rms(&second[4800..]);
        assert!(together > alone * 1.5, "two tracks are louder than one: {together} vs {alone}");
        assert!(both.read(&mut second) < 1000, "then the recording is over");

        let mut one = Mixer::open(&[&dir.path().join("absent.ogg"), &system]).unwrap();
        assert_eq!(one.read(&mut second), 48_000);
        assert!(Mixer::open(&[&dir.path().join("absent.ogg")]).is_err());
    }

    /// Real output: the player plays into a silent sink and the recorder hears it there.
    /// `scripts/real-test.sh` creates that sink and points PipeWire at it.
    #[test]
    #[ignore = "plays real audio; run scripts/real-test.sh"]
    fn a_recording_plays_pauses_seeks_and_ends() {
        use std::thread::sleep;
        use std::time::Duration;
        assert!(
            std::env::var("PIPEWIRE_NODE").is_ok_and(|node| node.contains("runola-real-test")),
            "run scripts/real-test.sh: this must not play out loud"
        );
        let dir = tempfile::tempdir().unwrap();
        let (mic, system) = (track(dir.path(), "mic.ogg", 3, 0.3), track(dir.path(), "system.ogg", 3, 0.3));
        let heard_in = tempfile::tempdir().unwrap();
        // With cpal on Linux there is no loopback to listen through, so the player is checked alone.
        let listener =
            (!cfg!(feature = "cpal-backend")).then(|| crate::capture::Capture::start(heard_in.path(), None).unwrap());

        let player = Player::open(&mic, &system).unwrap();
        assert!(!player.is_playing() && player.position() == 0.0, "it starts paused");
        player.play();
        assert!(player.is_playing(), "playing as soon as asked");
        sleep(Duration::from_millis(1200));
        let at = player.position();
        assert!(player.is_playing() && (0.7..1.8).contains(&at), "about 1.2 s in: {at}");

        player.pause();
        sleep(Duration::from_millis(300));
        let paused_at = player.position();
        sleep(Duration::from_millis(300));
        assert_eq!(player.position(), paused_at, "paused means nothing moves");

        player.seek(2.5);
        assert_eq!(player.position(), 2.5);
        player.play();
        sleep(Duration::from_millis(1200));
        assert!(!player.is_playing(), "it stopped at the end");
        assert!((2.9..3.1).contains(&player.position()), "at the end: {}", player.position());

        // Playing again from the end starts over.
        player.play();
        sleep(Duration::from_millis(400));
        assert!(player.is_playing() && player.position() < 1.0, "{}", player.position());

        // Twice as fast moves through the recording twice as fast.
        player.pause();
        player.seek(0.0);
        player.set_speed(2.0);
        player.play();
        sleep(Duration::from_millis(700));
        let at = player.position();
        assert!(player.is_playing() && (1.0..1.9).contains(&at), "about 1.4 s in at 2×: {at}");

        // A burst of seeks, as a held arrow key makes: the playhead never goes back past the last.
        for i in 0..30 {
            player.seek(i as f64 * 0.05);
        }
        assert_eq!(player.position(), 1.45);
        for _ in 0..10 {
            sleep(Duration::from_millis(15));
            assert!(player.position() >= 1.45, "went back to {}", player.position());
        }
        drop(player);
        if let Some(listener) = listener {
            assert!(listener.stop().unwrap().system.has_audio(), "the sink really received sound");
        }
    }

    #[test]
    fn the_audio_thread_never_reports_over_a_newer_seek() {
        let shared = Shared::default();
        shared.played_to(4_800.0, 0);
        assert_eq!(shared.position(), 4_800, "before any seek, what it plays is where it is");
        // Two seeks in a row, as a held arrow key makes.
        let first = shared.ask_seek(100_000);
        let second = shared.ask_seek(50_000);
        assert!(!shared.is_latest(first) && shared.is_latest(second));
        // Still playing from before them, or from the first, it can't move the playhead.
        shared.played_to(9_600.0, 0);
        shared.played_to(100_480.0, first);
        assert_eq!(shared.position(), 50_000);
        // From the last one it can.
        shared.played_to(50_480.0, second);
        assert_eq!(shared.position(), 50_480);
        // The count wraps, and still tells seeks apart.
        shared.seeks.store(SEEK_MASK, Ordering::Relaxed);
        let wrapped = shared.ask_seek(7);
        assert_eq!(wrapped, 0);
        shared.played_to(8.0, SEEK_MASK);
        assert_eq!(shared.position(), 7);
    }

    #[test]
    fn a_track_that_cannot_seek_falls_silent_and_the_other_still_moves() {
        let dir = tempfile::tempdir().unwrap();
        let (mic, system) = (track(dir.path(), "mic.ogg", 2, 0.2), track(dir.path(), "system.ogg", 2, 0.2));
        let mut mixer = Mixer::open(&[&mic, &system]).unwrap();
        // A track's first seek reads its file again, which has gone.
        std::fs::remove_file(&mic).unwrap();
        assert!(mixer.seek(48_000 + 24_000).is_err(), "the failure is said");
        let mut rest = vec![0f32; 48_000];
        let n = mixer.read(&mut rest);
        assert!((24_000..25_000).contains(&n), "the other track moved: {n} left");
        let alone = rms(&rest[4800..n]);
        let mut both = Mixer::open(&[&system, &system]).unwrap();
        both.seek(48_000 + 24_000).unwrap();
        both.read(&mut rest);
        assert!(rms(&rest[4800..n]) > alone * 1.5, "the one that couldn't seek is silent");
    }

    #[test]
    fn seeking_moves_every_track() {
        let dir = tempfile::tempdir().unwrap();
        let (mic, system) = (track(dir.path(), "mic.ogg", 2, 0.2), track(dir.path(), "system.ogg", 2, 0.2));
        let mut mixer = Mixer::open(&[&mic, &system]).unwrap();
        mixer.seek(48_000 + 24_000).unwrap();
        let mut rest = vec![0f32; 48_000];
        let n = mixer.read(&mut rest);
        assert!((24_000..25_000).contains(&n), "half a second is left: {n}");
    }
}
