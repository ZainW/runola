//! Transcription on this machine, through transcribe.cpp: Parakeet for the words, Sortformer
//! for who said them. Nothing leaves the computer; the cost is a model download the first
//! time and minutes of processor time per meeting.

pub mod models;

use std::ops::Range;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use transcribe_cpp::{DiarizeOptions, Model, RunOptions, SpeakerSegment};

use super::{Engine, Piece, Utterance, group};
use crate::audio::{SPEECH_RATE, read_ogg_opus, to_speech_rate};

/// One slice of level-measuring, 30 ms.
const FRAME: usize = SPEECH_RATE as usize * 30 / 1000;
/// The longest stretch handed to the recogniser at once.
const MAX_CHUNK: usize = SPEECH_RATE as usize * 45;

pub struct Local {
    recogniser: PathBuf,
    diarizer: PathBuf,
}

impl Local {
    pub fn new(models: models::Paths) -> Self {
        Self { recogniser: models.recogniser, diarizer: models.diarizer }
    }
}

impl Engine for Local {
    fn name(&self) -> String {
        format!("local:{}", models::RECOGNISER.name)
    }

    fn parallel(&self) -> bool {
        false
    }

    fn transcribe_track(&self, audio: &Path, diarize: bool) -> Result<Vec<Utterance>> {
        let pcm = to_speech_rate(&read_ogg_opus(audio)?);
        let chunks = chunks(&pcm, &speech_regions(&pcm));
        if chunks.is_empty() {
            return Ok(Vec::new());
        }
        quiet_the_library();
        let mut session =
            Model::load(&self.recogniser).and_then(|m| m.session()).context("loading the transcription model")?;
        let mut words = Vec::new();
        for chunk in chunks {
            let offset_ms = samples_to_ms(chunk.start);
            let heard = session.run(&pcm[chunk.clone()], &RunOptions::default()).context("transcribing")?;
            if heard.words.is_empty() && !heard.text.trim().is_empty() {
                // A model without word timings still says what was said, and roughly when.
                words.push(Word {
                    text: heard.text.trim().to_owned(),
                    start_ms: offset_ms,
                    end_ms: samples_to_ms(chunk.end),
                });
            }
            words.extend(heard.words.iter().map(|w| Word {
                text: w.text.trim().to_owned(),
                start_ms: offset_ms + w.t0_ms.max(0) as u64,
                end_ms: offset_ms + w.t1_ms.max(0) as u64,
            }));
        }
        drop(session);
        let turns = if diarize {
            let mut session =
                Model::load(&self.diarizer).and_then(|m| m.diarize_session()).context("loading the speaker model")?;
            session.run(&pcm, &DiarizeOptions::default()).context("telling the speakers apart")?
        } else {
            Vec::new()
        };
        Ok(group(words.into_iter().filter(|w| !w.text.is_empty()).map(|w| Piece {
            speaker: speaker_of(&w, &turns),
            text: format!(" {}", w.text),
            start_ms: w.start_ms,
            end_ms: w.end_ms,
        })))
    }
}

/// The native library narrates every model load to stderr unless told otherwise.
fn quiet_the_library() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(transcribe_cpp::disable_logging);
}

struct Word {
    text: String,
    start_ms: u64,
    end_ms: u64,
}

fn samples_to_ms(samples: usize) -> u64 {
    samples as u64 * 1000 / SPEECH_RATE as u64
}

/// Who was speaking during a word: the turn it overlaps most, or failing that the nearest one.
fn speaker_of(word: &Word, turns: &[SpeakerSegment]) -> String {
    let (start, end) = (word.start_ms as i64, word.end_ms as i64);
    let overlap = |turn: &SpeakerSegment| (end.min(turn.t1_ms) - start.max(turn.t0_ms)).max(0);
    let distance = |turn: &SpeakerSegment| (turn.t0_ms - end).max(start - turn.t1_ms).max(0);
    let best = turns
        .iter()
        .filter(|turn| overlap(turn) > 0)
        .max_by_key(|turn| overlap(turn))
        .or_else(|| turns.iter().min_by_key(|turn| distance(turn)));
    best.map_or_else(|| "1".to_owned(), |turn| (turn.speaker_id + 1).to_string())
}

/// Finds where someone is speaking, as sample ranges. A meeting track is mostly not speech
/// (your microphone while others talk, the others while you do), and silence costs as much
/// to transcribe as words.
fn speech_regions(pcm: &[f32]) -> Vec<Range<usize>> {
    /// A gap shorter than this (600 ms) is a breath, not the end of a region.
    const BRIDGE: usize = 20;
    /// Kept on each side of a region (210 ms), so word edges are not clipped.
    const PAD: usize = 7;
    /// A region shorter than this (150 ms) is a click or a cough.
    const SHORTEST: usize = 5;

    let levels: Vec<f32> =
        pcm.chunks(FRAME).map(|frame| (frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32).sqrt()).collect();
    if levels.is_empty() {
        return Vec::new();
    }
    // The quietest tenth of the track is taken as the room's noise.
    let mut sorted = levels.clone();
    sorted.sort_by(f32::total_cmp);
    let threshold = (sorted[sorted.len() / 10] * 3.0).max(0.004);

    let mut regions: Vec<Range<usize>> = Vec::new();
    for (i, _) in levels.iter().enumerate().filter(|(_, level)| **level > threshold) {
        match regions.last_mut() {
            Some(last) if i <= last.end + BRIDGE => last.end = i + 1,
            _ => regions.push(i..i + 1),
        }
    }
    regions
        .into_iter()
        .filter(|r| r.len() >= SHORTEST)
        .map(|r| r.start.saturating_sub(PAD) * FRAME..((r.end + PAD) * FRAME).min(pcm.len()))
        .collect()
}

/// Packs speech regions into pieces short enough for the recogniser. A region longer than
/// the limit is cut where it is quietest, never mid-word if that can be helped.
fn chunks(pcm: &[f32], regions: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for region in regions {
        let mut start = region.start;
        while region.end - start > MAX_CHUNK {
            // Look for the quietest 30 ms in the last 8 s before the limit.
            let window = start + MAX_CHUNK - SPEECH_RATE as usize * 8..start + MAX_CHUNK;
            let level = |at: usize| pcm[at..(at + FRAME).min(pcm.len())].iter().map(|s| s * s).sum::<f32>();
            let cut =
                window.step_by(FRAME).min_by(|a, b| level(*a).total_cmp(&level(*b))).expect("the window is not empty");
            out.push(start..cut);
            start = cut;
        }
        match out.last_mut() {
            // Regions close together share a chunk, pauses and all, so sentences stay whole.
            Some(last)
                if last.end <= start
                    && region.end - last.start <= MAX_CHUNK
                    && start - last.end < SPEECH_RATE as usize * 3 =>
            {
                last.end = region.end
            }
            _ => out.push(start..region.end),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: usize = SPEECH_RATE as usize;

    /// Speech-like sound: a tone that swells and fades a few times a second.
    fn talk(samples: usize) -> Vec<f32> {
        (0..samples).map(|i| (i as f32 * 0.3).sin() * 0.2 * (0.6 + 0.4 * (i as f32 * 0.002).sin())).collect()
    }

    fn hush(samples: usize) -> Vec<f32> {
        (0..samples).map(|i| (i as f32 * 1.7).sin() * 0.0005).collect()
    }

    fn seconds(range: &Range<usize>) -> (f32, f32) {
        (range.start as f32 / SECOND as f32, range.end as f32 / SECOND as f32)
    }

    #[test]
    fn only_the_talking_is_found() {
        let pcm = [hush(2 * SECOND), talk(3 * SECOND), hush(4 * SECOND), talk(SECOND), hush(SECOND)].concat();
        let regions = speech_regions(&pcm);
        assert_eq!(regions.len(), 2, "{regions:?}");
        let (from, to) = seconds(&regions[0]);
        assert!((1.6..2.0).contains(&from) && (5.0..5.4).contains(&to), "the first region, padded: {from}..{to}");
        let (from, to) = seconds(&regions[1]);
        assert!((8.6..9.0).contains(&from) && (10.0..10.4).contains(&to), "the second: {from}..{to}");
        assert!(speech_regions(&hush(5 * SECOND)).is_empty(), "a silent track has nothing to transcribe");
        assert!(speech_regions(&[]).is_empty());
    }

    #[test]
    fn a_breath_does_not_split_a_sentence_but_a_click_is_ignored() {
        let pcm = [
            hush(SECOND),
            talk(SECOND),
            hush(SECOND / 3),
            talk(SECOND),
            hush(3 * SECOND),
            talk(SECOND / 20),
            hush(SECOND),
        ]
        .concat();
        let regions = speech_regions(&pcm);
        assert_eq!(regions.len(), 1, "{regions:?}");
        let (from, to) = seconds(&regions[0]);
        assert!(from < 1.0 && to > 3.3, "{from}..{to}");
    }

    #[test]
    fn long_speech_is_cut_at_its_quietest_moment() {
        // A minute of talk with one short lull at 40 s, inside the cut window.
        let pcm = [talk(40 * SECOND), hush(SECOND / 5), talk(20 * SECOND)].concat();
        let pieces = chunks(&pcm, std::slice::from_ref(&(0..pcm.len())));
        assert_eq!(pieces.len(), 2);
        let (_, cut) = seconds(&pieces[0]);
        assert!((40.0..40.3).contains(&cut), "cut in the lull, not mid-word: {cut}");
        assert_eq!((pieces[0].start, pieces[1].end), (0, pcm.len()));
        assert!(pieces.iter().all(|p| p.len() <= MAX_CHUNK));
    }

    #[test]
    fn nearby_regions_share_a_chunk_and_distant_ones_do_not() {
        let (a, b, c) = (0..5 * SECOND, 6 * SECOND..9 * SECOND, 30 * SECOND..33 * SECOND);
        let pcm = talk(40 * SECOND);
        assert_eq!(chunks(&pcm, &[a.clone(), b.clone(), c.clone()]), [0..9 * SECOND, c]);
    }

    /// The real models on real speech. `scripts/real-test.sh` points at both.
    #[test]
    #[ignore = "needs the models and sample audio; run scripts/real-test.sh"]
    fn real_speech_is_transcribed_and_two_speakers_are_told_apart() {
        let models = PathBuf::from(std::env::var("RUNOLA_MODELS").expect("RUNOLA_MODELS points at the models"));
        let samples =
            PathBuf::from(std::env::var("RUNOLA_SAMPLES").expect("RUNOLA_SAMPLES points at the sample audio"));
        let engine = Local::new(models::ensure(&models, &mut |_, _| {}).unwrap());

        let started = std::time::Instant::now();
        let speech = engine.transcribe_track(&samples.join("jfk.ogg"), false).unwrap();
        let said: String = speech.iter().map(|u| u.text.to_lowercase()).collect::<Vec<_>>().join(" ");
        println!("jfk in {:.1}s: {speech:?}", started.elapsed().as_secs_f32());
        assert!(said.contains("ask not what your country can do for you"), "{said}");
        assert!(
            speech[0].end_ms > speech[0].start_ms && speech.last().unwrap().end_ms <= 11_500,
            "times fall inside the clip"
        );
        assert!(speech.iter().all(|u| u.speaker == "1"), "without diarization there is one speaker");

        let started = std::time::Instant::now();
        let talk = engine.transcribe_track(&samples.join("multitalker-2spk-mix.ogg"), true).unwrap();
        println!("two speakers in {:.1}s:", started.elapsed().as_secs_f32());
        for u in &talk {
            println!("  [{:>6}-{:>6}] {}: {}", u.start_ms, u.end_ms, u.speaker, u.text);
        }
        let mut speakers: Vec<&str> = talk.iter().map(|u| u.speaker.as_str()).collect();
        speakers.sort();
        speakers.dedup();
        assert_eq!(speakers.len(), 2, "two voices: {speakers:?}");
        assert!(talk.iter().map(|u| u.text.len()).sum::<usize>() > 100, "and they said something");
    }

    #[test]
    fn words_go_to_whoever_was_speaking() {
        let turn = |speaker_id, t0_ms, t1_ms| SpeakerSegment { t0_ms, t1_ms, speaker_id, p: 1.0 };
        let turns = [turn(0, 0, 2000), turn(1, 1900, 4000)];
        let word = |start_ms, end_ms| Word { text: "x".into(), start_ms, end_ms };
        assert_eq!(speaker_of(&word(500, 900), &turns), "1");
        assert_eq!(speaker_of(&word(1850, 2400), &turns), "2", "the turn it overlaps most");
        assert_eq!(speaker_of(&word(4500, 4800), &turns), "2", "past every turn: the nearest");
        assert_eq!(speaker_of(&word(0, 100), &[]), "1", "no turns at all");
    }
}
