//! Playing a meeting back: both tracks mixed into one, from any moment in it.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use anyhow::Result;

use crate::audio::{SAMPLE_RATE, TrackReader};

/// What the player and its audio thread both see.
#[derive(Default)]
pub(crate) struct Shared {
    /// The next sample to be played.
    position: AtomicU64,
    playing: AtomicBool,
    /// Playback ran off the end of the recording.
    ended: AtomicBool,
}

pub(crate) enum Command {
    Play,
    Pause,
    Seek(u64),
    Quit,
}

/// The two tracks of a meeting, read together.
pub(crate) struct Mixer {
    tracks: Vec<TrackReader>,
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
            _ => Ok(Mixer { tracks: open, scratch: Vec::new() }),
        }
    }

    pub(crate) fn seek(&mut self, sample: u64) -> Result<()> {
        self.tracks.iter_mut().try_for_each(|track| track.seek(sample))
    }

    /// Fills `out` with the mix. Returns how many samples had audio behind them; less than
    /// `out.len()` means every track has ended.
    pub(crate) fn read(&mut self, out: &mut [f32]) -> usize {
        out.fill(0.0);
        self.scratch.resize(out.len(), 0.0);
        let mut longest = 0;
        for track in &mut self.tracks {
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
        let backend = platform::start(mixer, shared.clone())?;
        Ok(Player { shared, backend })
    }

    pub fn play(&self) {
        // Playing from the end starts over.
        if self.shared.ended.swap(false, Ordering::Relaxed) {
            self.backend.send(Command::Seek(0));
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
        self.shared.position.store(sample, Ordering::Relaxed);
        self.shared.ended.store(false, Ordering::Relaxed);
        self.backend.send(Command::Seek(sample));
    }

    /// Seconds into the recording.
    pub fn position(&self) -> f64 {
        self.shared.position.load(Ordering::Relaxed) as f64 / SAMPLE_RATE as f64
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::Relaxed)
    }
}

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
        drop(player);
        if let Some(listener) = listener {
            assert!(listener.stop().unwrap().system.has_audio(), "the sink really received sound");
        }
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
