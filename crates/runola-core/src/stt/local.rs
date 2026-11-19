//! Transcription on this machine, through transcribe.cpp: Parakeet or Cohere Transcribe for
//! the words, Sortformer for who said them. Nothing leaves the computer; the cost is a model download the first
//! time and minutes of processor time per meeting.

pub mod live;
pub mod models;

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result, anyhow};
use transcribe_cpp::{DiarizeOptions, Model, RunOptions, SpeakerSegment};

use super::{Engine, Piece, Progress, Report, Utterance, group};
use crate::audio::{SAMPLE_RATE, SPEECH_RATE, TrackReader, to_speech_rate};

/// One slice of level-measuring, 30 ms.
const FRAME: usize = SPEECH_RATE as usize * 30 / 1000;
/// The longest stretch handed to the recogniser at once.
const MAX_CHUNK: usize = SPEECH_RATE as usize * 45;
/// The same for a model without word timings: each piece's text is placed at the piece's
/// start, so shorter pieces keep the transcript's times closer to what was said.
const MAX_UNTIMED_CHUNK: usize = SPEECH_RATE as usize * 20;
/// A piece shorter than this (400 ms) between two changes of speaker is joined to the one
/// before: alone it is a fragment of a word, which a model without timings makes things up from.
const SHORTEST_PIECE: usize = SPEECH_RATE as usize * 2 / 5;
/// How long telling the speakers apart takes, next to transcribing the same length of audio,
/// for sharing out the progress. With Parakeet, five minutes of talk (`a_long_track`) took 10 s
/// for the words and 4 to 5 s more for the speakers. Cohere Transcribe is slower at the words,
/// so with it the speakers are less of the work than this says.
const DIARIZING: f64 = 0.4;

/// Transcribes on this machine. One is made per meeting: the models it loads stay loaded for
/// both tracks and go when it does, so they don't hold on to memory between meetings.
pub struct Local {
    model: &'static models::ModelFile,
    /// The language to tell a model that must be told it.
    language: Option<String>,
    recogniser: PathBuf,
    diarizer: PathBuf,
    loaded: Mutex<Loaded>,
}

#[derive(Default)]
struct Loaded {
    recogniser: Option<Model>,
    diarizer: Option<Model>,
}

impl Local {
    /// `model` is the recogniser at `models.recogniser`; `language` is passed to it as is.
    pub fn new(model: &'static models::ModelFile, models: models::Paths, language: Option<&str>) -> Self {
        Self {
            model,
            language: language.map(str::to_owned),
            recogniser: models.recogniser,
            diarizer: models.diarizer,
            loaded: Mutex::default(),
        }
    }

    fn run_options(&self) -> RunOptions {
        RunOptions { language: self.language.clone(), ..RunOptions::default() }
    }

    /// Who is speaking when, over the whole track.
    fn turns(&self, pcm: &[f32]) -> Result<Vec<SpeakerSegment>> {
        // The whole track goes to the speaker model in one run, which is how it keeps track of
        // who is who: it works through the audio a chunk at a time itself, carrying the voices
        // it has heard so far. Cutting the track up here would number the voices afresh in
        // every piece. Memory grows with the track: measured with `a_long_track`, the whole
        // track peaks at 1.8 GB for an hour without this step, 2.3 GB with it, and 3.5 GB
        // for two hours, so a five-hour call wants about 7 GB.
        let mut session = self
            .model(|l| &mut l.diarizer, &self.diarizer)
            .and_then(|m| Ok(m.diarize_session()?))
            .context("loading the speaker model")?;
        session.run(pcm, &DiarizeOptions::default()).context("telling the speakers apart")
    }

    /// A model, loaded the first time it is asked for. Loading takes seconds and hundreds of
    /// megabytes, so it is done once per meeting, not once per track.
    fn model(&self, which: fn(&mut Loaded) -> &mut Option<Model>, path: &Path) -> Result<Model> {
        let mut loaded = self.loaded.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let slot = which(&mut loaded);
        if slot.is_none() {
            quiet_the_library();
            match Model::load(path) {
                Ok(model) => *slot = Some(model),
                Err(e) => {
                    // Perhaps damaged since it was checked: the next write-up checks it again.
                    models::distrust(path);
                    return Err(e.into());
                }
            }
        }
        Ok(slot.clone().expect("loaded above"))
    }

    fn transcribe_here(&self, audio: &Path, diarize: bool, report: Report<'_>) -> Result<Vec<Utterance>> {
        report(Progress::Done(0.0));
        let pcm = speech_audio(audio)?;
        let heard = if self.model.word_timings {
            self.timed(&pcm, diarize, report)
        } else {
            self.untimed(&pcm, diarize, report)
        };
        report(Progress::Done(1.0));
        heard
    }

    /// A model that times each word: the words first, then each goes to whoever was speaking.
    fn timed(&self, pcm: &[f32], diarize: bool, report: Report<'_>) -> Result<Vec<Utterance>> {
        let chunks = chunks(pcm, &speech_regions(pcm), MAX_CHUNK);
        if chunks.is_empty() {
            return Ok(Vec::new());
        }
        let words_share = if diarize { 1.0 / (1.0 + DIARIZING) } else { 1.0 };
        let mut said = Said::new(&chunks, 0.0, words_share, report);
        let mut session = self
            .model(|l| &mut l.recogniser, &self.recogniser)
            .and_then(|m| Ok(m.session()?))
            .context("loading the transcription model")?;
        let options = self.run_options();
        let mut words = Vec::new();
        for chunk in chunks {
            let offset_ms = samples_to_ms(chunk.start);
            let heard = session.run(&pcm[chunk.clone()], &options).context("transcribing")?;
            said.done(&chunk);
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
        let turns = if diarize { self.turns(pcm)? } else { Vec::new() };
        Ok(group(words.into_iter().filter(|w| !w.text.is_empty()).map(|w| Piece {
            speaker: speaker_of(&w, &turns),
            text: format!(" {}", w.text),
            start_ms: w.start_ms,
            end_ms: w.end_ms,
        })))
    }

    /// A model that says only what was said in a piece, not when: who speaks when comes first,
    /// and the speech is cut wherever the speaker changes, so each piece is one voice.
    fn untimed(&self, pcm: &[f32], diarize: bool, report: Report<'_>) -> Result<Vec<Utterance>> {
        let regions = speech_regions(pcm);
        if regions.is_empty() {
            return Ok(Vec::new());
        }
        let turns = if diarize { self.turns(pcm)? } else { Vec::new() };
        let speakers_share = if diarize { DIARIZING / (1.0 + DIARIZING) } else { 0.0 };
        report(Progress::Done(speakers_share as f32));
        let pieces = cut_at(chunks(pcm, &regions, MAX_UNTIMED_CHUNK), &changes(&turns));
        let mut said = Said::new(&pieces, speakers_share, 1.0 - speakers_share, report);
        let mut session = self
            .model(|l| &mut l.recogniser, &self.recogniser)
            .and_then(|m| Ok(m.session()?))
            .context("loading the transcription model")?;
        let options = self.run_options();
        let mut heard = Vec::new();
        for piece in pieces {
            let piece_heard = session.run(&pcm[piece.clone()], &options).context("transcribing")?;
            said.done(&piece);
            let span = Word {
                text: piece_heard.text.trim().to_owned(),
                start_ms: samples_to_ms(piece.start),
                end_ms: samples_to_ms(piece.end),
            };
            if !span.text.is_empty() {
                heard.push(Piece {
                    speaker: speaker_of(&span, &turns),
                    text: format!(" {}", span.text),
                    start_ms: span.start_ms,
                    end_ms: span.end_ms,
                });
            }
        }
        Ok(group(heard))
    }
}

impl Engine for Local {
    fn name(&self) -> String {
        format!("local:{}", self.model.name)
    }

    /// The models by their hashes, so a model replaced under the same name isn't taken for
    /// the one that made a kept transcript, and the language it was told.
    fn identity(&self) -> String {
        let (recogniser, diarizer) = (self.model, models::DIARIZER);
        let mut identity = format!(
            "local:{}@{} diarizer={}@{}",
            recogniser.name,
            &recogniser.sha256[..16],
            diarizer.name,
            &diarizer.sha256[..16]
        );
        if let Some(language) = &self.language {
            identity.push_str(&format!(" language={language}"));
        }
        identity
    }

    fn parallel(&self) -> bool {
        false
    }

    fn effort(&self, seconds: f64, diarize: bool) -> f64 {
        if diarize { seconds * (1.0 + DIARIZING) } else { seconds }
    }

    /// Runs on a thread of its own at low priority: a long meeting keeps every core busy for
    /// minutes, and whatever you are doing meanwhile comes first.
    fn transcribe_track(&self, audio: &Path, diarize: bool, report: Report<'_>) -> Result<Vec<Utterance>> {
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .name("runola-transcribe".into())
                .spawn_scoped(scope, || {
                    lower_priority();
                    self.transcribe_here(audio, diarize, report)
                })
                .context("starting the transcription thread")?
                .join()
                .map_err(|_| anyhow!("the transcription thread panicked"))?
        })
    }
}

/// Says how far the recogniser has got through the speech it was given, as a share of the
/// track's work: `before` is done already, and the speech is `share` of it.
struct Said<'a> {
    total: usize,
    done: usize,
    before: f64,
    share: f64,
    report: Report<'a>,
}

impl<'a> Said<'a> {
    fn new(pieces: &[Range<usize>], before: f64, share: f64, report: Report<'a>) -> Self {
        Self { total: pieces.iter().map(Range::len).sum::<usize>().max(1), done: 0, before, share, report }
    }

    fn done(&mut self, piece: &Range<usize>) {
        self.done += piece.len();
        (self.report)(Progress::Done((self.before + self.share * self.done as f64 / self.total as f64) as f32));
    }
}

/// Makes the calling thread, and the threads it starts from now on, give way to everything
/// else on the machine.
fn lower_priority() {
    #[cfg(target_os = "linux")]
    {
        // On Linux a nice value belongs to one thread, and threads it starts inherit it.
        let tid = unsafe { libc::gettid() };
        if unsafe { libc::setpriority(libc::PRIO_PROCESS, tid as libc::id_t, 10) } != 0 {
            log::warn!("couldn't lower the transcription's priority: {}", std::io::Error::last_os_error());
        }
    }
    #[cfg(target_os = "macos")]
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
}

/// A track at the rate the models listen at. It is decoded a few seconds at a time and
/// brought down to 16 kHz as it goes, so the 48 kHz audio (690 MB an hour) is never held whole.
///
/// The playback reader decodes in pieces already. A streaming decoder made for this in
/// `audio` can take its place: only this function reads the file.
fn speech_audio(path: &Path) -> Result<Vec<f32>> {
    let mut reader = TrackReader::open(path)?;
    let mut block = vec![0f32; SAMPLE_RATE as usize * 10];
    let mut resampler = Downsampler::default();
    let mut out = Vec::new();
    loop {
        let n = reader.read(&mut block).with_context(|| format!("decoding {}", path.display()))?;
        if n == 0 {
            break;
        }
        resampler.push(&block[..n], &mut out);
    }
    resampler.finish(&mut out);
    Ok(out)
}

/// [`to_speech_rate`] a block at a time, with the same result as on the whole track: each block
/// is filtered with enough of its neighbours on either side that the filter never notices the seam.
struct Downsampler {
    /// Samples not yet turned into output, after `EDGE` samples of what came before.
    held: Vec<f32>,
}

impl Downsampler {
    /// Half the filter's length or more, and a whole number of output samples.
    const EDGE: usize = 33;
    const EDGE_OUT: usize = Self::EDGE / 3;

    fn push(&mut self, samples: &[f32], out: &mut Vec<f32>) {
        self.held.extend_from_slice(samples);
        let ready = self.held.len().saturating_sub(2 * Self::EDGE) / 3;
        if ready == 0 {
            return;
        }
        let used = 3 * ready;
        let filtered = to_speech_rate(&self.held[..used + 2 * Self::EDGE]);
        out.extend_from_slice(&filtered[Self::EDGE_OUT..Self::EDGE_OUT + ready]);
        self.held.drain(..used);
    }

    /// The rest, where the track's end counts as silence, as it does for the whole track.
    fn finish(self, out: &mut Vec<f32>) {
        let filtered = to_speech_rate(&self.held);
        out.extend_from_slice(filtered.get(Self::EDGE_OUT..).unwrap_or_default());
    }
}

impl Default for Downsampler {
    /// Before the track starts there is silence, as there is for the whole track.
    fn default() -> Self {
        Self { held: vec![0.0; Self::EDGE] }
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

/// Where the speaker changes, as sample offsets: halfway across the gap (or overlap) between one
/// voice's turn and the next voice's.
fn changes(turns: &[SpeakerSegment]) -> Vec<usize> {
    let mut sorted: Vec<&SpeakerSegment> = turns.iter().collect();
    sorted.sort_by_key(|turn| turn.t0_ms);
    sorted
        .windows(2)
        .filter(|pair| pair[0].speaker_id != pair[1].speaker_id)
        .map(|pair| {
            let at_ms = (pair[0].t1_ms + pair[1].t0_ms).max(0) as u64 / 2;
            (at_ms * SPEECH_RATE as u64 / 1000) as usize
        })
        .collect()
}

/// Cuts each chunk at every change of speaker inside it. A piece too short to hold a word is
/// joined to the one before it in the same chunk.
fn cut_at(chunks: Vec<Range<usize>>, changes: &[usize]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    for chunk in chunks {
        let mut pieces: Vec<Range<usize>> = Vec::new();
        let mut start = chunk.start;
        for &at in changes.iter().filter(|at| chunk.start < **at && **at < chunk.end) {
            pieces.push(start..at);
            start = at;
        }
        pieces.push(start..chunk.end);
        let mut joined: Vec<Range<usize>> = Vec::new();
        for piece in pieces {
            match joined.last_mut() {
                Some(last) if piece.len() < SHORTEST_PIECE || last.len() < SHORTEST_PIECE => last.end = piece.end,
                _ => joined.push(piece),
            }
        }
        out.extend(joined);
    }
    out
}

/// Packs speech regions into pieces no longer than `max` samples. A region longer than that is
/// cut where it is quietest, never mid-word if that can be helped.
fn chunks(pcm: &[f32], regions: &[Range<usize>], max: usize) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for region in regions {
        let mut start = region.start;
        while region.end - start > max {
            // Look for the quietest 30 ms in the last 8 s before the limit.
            let window = start + max - SPEECH_RATE as usize * 8..start + max;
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
                    && region.end - last.start <= max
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
        let pieces = chunks(&pcm, std::slice::from_ref(&(0..pcm.len())), MAX_CHUNK);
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
        assert_eq!(chunks(&pcm, &[a.clone(), b.clone(), c.clone()], MAX_CHUNK), [0..9 * SECOND, c]);
    }

    /// The engine the real-model tests use: Parakeet, or Cohere Transcribe in English with
    /// `RUNOLA_LOCAL_MODEL=cohere`.
    fn local_engine(dir: &Path) -> Local {
        let cohere = std::env::var("RUNOLA_LOCAL_MODEL").is_ok_and(|m| m == "cohere");
        let model = if cohere { &models::COHERE } else { &models::PARAKEET };
        Local::new(model, models::ensure(dir, model, &mut |_, _| {}).unwrap(), cohere.then_some("en"))
    }

    #[test]
    fn speech_is_cut_where_the_speaker_changes() {
        let turn = |speaker_id, t0_ms, t1_ms| SpeakerSegment { t0_ms, t1_ms, speaker_id, p: 1.0 };
        let turns = [turn(0, 0, 3000), turn(0, 3200, 5000), turn(1, 5400, 9000), turn(0, 8800, 12_000)];
        let at = changes(&turns);
        assert_eq!(at, [5200 * SECOND / 1000, 8900 * SECOND / 1000], "only between different voices");
        let pieces = cut_at(vec![0..12 * SECOND, 20 * SECOND..25 * SECOND], &at);
        assert_eq!(pieces, [0..at[0], at[0]..at[1], at[1]..12 * SECOND, 20 * SECOND..25 * SECOND]);
        // A change a moment after another leaves a sliver, which joins its neighbour.
        let sliver = cut_at(std::iter::once(0..10 * SECOND).collect(), &[4 * SECOND, 4 * SECOND + SECOND / 10]);
        assert_eq!(sliver, [0..4 * SECOND + SECOND / 10, 4 * SECOND + SECOND / 10..10 * SECOND]);
        assert_eq!(
            cut_at(std::iter::once(0..SECOND).collect(), &[]),
            Vec::from_iter(std::iter::once(0..SECOND)),
            "one voice: nothing to cut"
        );
    }

    /// The real models on real speech. `scripts/real-test.sh` points at both.
    #[test]
    #[ignore = "needs the models and sample audio; run scripts/real-test.sh"]
    fn real_speech_is_transcribed_and_two_speakers_are_told_apart() {
        let models = PathBuf::from(std::env::var("RUNOLA_MODELS").expect("RUNOLA_MODELS points at the models"));
        let samples =
            PathBuf::from(std::env::var("RUNOLA_SAMPLES").expect("RUNOLA_SAMPLES points at the sample audio"));
        let engine = local_engine(&models);

        let started = std::time::Instant::now();
        let speech = engine.transcribe_track(&samples.join("jfk.ogg"), false, &|_| {}).unwrap();
        let said: String = speech.iter().map(|u| u.text.to_lowercase()).collect::<Vec<_>>().join(" ");
        println!("jfk in {:.1}s: {speech:?}", started.elapsed().as_secs_f32());
        assert!(said.contains("ask not what your country can do for you"), "{said}");
        assert!(
            speech[0].end_ms > speech[0].start_ms && speech.last().unwrap().end_ms <= 11_500,
            "times fall inside the clip"
        );
        assert!(speech.iter().all(|u| u.speaker == "1"), "without diarization there is one speaker");

        let started = std::time::Instant::now();
        let talk = engine.transcribe_track(&samples.join("multitalker-2spk-mix.ogg"), true, &|_| {}).unwrap();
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
    fn bringing_a_track_down_a_block_at_a_time_matches_doing_it_whole() {
        let track: Vec<f32> = (0..100_003).map(|i| (i as f32 * 0.37).sin() * (i as f32 * 0.0011).cos() * 0.5).collect();
        for block in [1, 64, 7_777, 480_000] {
            let mut down = Downsampler::default();
            let mut out = Vec::new();
            for part in track.chunks(block) {
                down.push(part, &mut out);
            }
            down.finish(&mut out);
            assert_eq!(out, to_speech_rate(&track), "in blocks of {block}");
        }
    }

    #[test]
    fn a_track_is_read_at_the_rate_the_models_listen_at() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("mic.ogg");
        let track: Vec<f32> = (0..SAMPLE_RATE as usize * 25).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
        let mut writer = crate::audio::OggOpusWriter::new(std::fs::File::create(&path).unwrap(), 32_000).unwrap();
        writer.push(&track).unwrap();
        writer.finish().unwrap();
        let whole = to_speech_rate(&crate::audio::read_ogg_opus(&path).unwrap());
        let streamed = speech_audio(&path).unwrap();
        // The whole-file decoder trims the encoder's padding off the end; the reader doesn't.
        assert!(
            streamed.len() >= whole.len() && streamed.len() - whole.len() < 400,
            "{} vs {}",
            streamed.len(),
            whole.len()
        );
        let close = whole.iter().zip(&streamed).take(whole.len() - 20).all(|(a, b)| (a - b).abs() < 1e-6);
        assert!(close, "the same audio");
    }

    /// How long, and how much memory, a long track takes. Measured with
    /// `RUNOLA_LONG_TRACK=<an hour of speech> /usr/bin/time -v cargo test --release …`.
    #[test]
    #[ignore = "needs the models and a long recording"]
    fn a_long_track() {
        let models = PathBuf::from(std::env::var("RUNOLA_MODELS").expect("RUNOLA_MODELS points at the models"));
        let track = PathBuf::from(std::env::var("RUNOLA_LONG_TRACK").expect("RUNOLA_LONG_TRACK is a long recording"));
        let diarize = std::env::var_os("RUNOLA_NO_DIARIZE").is_none();
        let engine = local_engine(&models);
        let started = std::time::Instant::now();
        // When the words were done, which is what the progress counts on to share out the time.
        let words_done = Mutex::new(None);
        let heard = engine
            .transcribe_track(&track, diarize, &|progress| {
                if progress == Progress::Done(if diarize { (1.0 / (1.0 + DIARIZING)) as f32 } else { 1.0 }) {
                    words_done.lock().unwrap().get_or_insert(started.elapsed().as_secs_f32());
                }
            })
            .unwrap();
        let mut speakers: Vec<&str> = heard.iter().map(|u| u.speaker.as_str()).collect();
        speakers.sort();
        speakers.dedup();
        println!(
            "{} utterances, {} speakers, the last at {} s, in {:.0} s",
            heard.len(),
            speakers.len(),
            heard.last().map_or(0, |u| u.end_ms / 1000),
            started.elapsed().as_secs_f32()
        );
        println!("the words were done at {:.0} s", words_done.lock().unwrap().unwrap_or_default());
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
