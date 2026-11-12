//! Speech to text. An engine turns one audio track into speaker-labelled
//! segments; this module decides which tracks to send and merges the results.

#[cfg(feature = "local")]
pub mod local;
pub mod soniox;

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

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
#[derive(Debug, Clone, PartialEq)]
pub struct Utterance {
    pub speaker: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

pub trait Engine: Sync {
    fn name(&self) -> String;

    /// Whether both tracks of a call can be transcribed at once. A cloud engine can; one
    /// running on this machine would only fight itself for memory and cores.
    fn parallel(&self) -> bool {
        true
    }

    /// Transcribes one mono track, separating speakers when `diarize` is set.
    fn transcribe_track(&self, audio: &Path, diarize: bool) -> Result<Vec<Utterance>>;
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
/// diarized on its own.
pub fn transcribe(engine: &dyn Engine, tracks: &Tracks<'_>) -> Result<Transcript> {
    let segments = match (tracks.mic, tracks.system) {
        (None, None) => bail!("both tracks are silent, so there is nothing to transcribe"),
        (Some(room), None) | (None, Some(room)) => number_speakers(engine.transcribe_track(room, true)?),
        (Some(mic), Some(system)) if !engine.parallel() => {
            let others = engine.transcribe_track(system, true)?;
            merge_call(engine.transcribe_track(mic, false)?, others)
        }
        (Some(mic), Some(system)) => {
            let (others, you) = std::thread::scope(|scope| {
                let others = scope.spawn(|| engine.transcribe_track(system, true));
                let you = engine.transcribe_track(mic, false);
                (others.join().expect("transcription thread panicked"), you)
            });
            merge_call(you?, others?)
        }
    };
    Ok(Transcript { engine: engine.name(), segments })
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

        fn transcribe_track(&self, audio: &Path, diarize: bool) -> Result<Vec<Utterance>> {
            let name = audio.to_string_lossy().into_owned();
            self.calls.lock().unwrap().push((name.clone(), diarize));
            Ok(if name == "mic" { self.mic.clone() } else { self.system.clone() })
        }
    }

    fn run(engine: &Scripted, mic: bool, system: bool) -> Vec<(String, String)> {
        let tracks = Tracks { mic: mic.then_some(Path::new("mic")), system: system.then_some(Path::new("system")) };
        let transcript = transcribe(engine, &tracks).unwrap();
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
    fn two_silent_tracks_are_an_error() {
        let engine = Scripted { mic: vec![], system: vec![], calls: Mutex::default() };
        let tracks = Tracks { mic: None, system: None };
        assert!(transcribe(&engine, &tracks).is_err());
    }
}
