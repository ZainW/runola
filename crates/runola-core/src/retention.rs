//! Keeping recordings only so long. Once a meeting is written up and old enough, its audio is
//! deleted; its transcript, notes and details stay. Anything that might still need the audio
//! keeps it: a meeting not yet written up, one whose write-up failed, one being worked on.

use std::path::Path;

use anyhow::Result;
use jiff::{SignedDuration, Timestamp, ToSpan, ZonedDateTime};
use serde::{Deserialize, Serialize};

use crate::store::{Library, Meeting, Meta, Status};

/// How long a meeting keeps its audio once it is written up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KeepAudio {
    #[default]
    #[serde(rename = "forever")]
    Forever,
    #[serde(rename = "90d")]
    Days90,
    #[serde(rename = "30d")]
    Days30,
    #[serde(rename = "7d")]
    Days7,
}

impl KeepAudio {
    pub const ALL: [KeepAudio; 4] = [KeepAudio::Forever, KeepAudio::Days90, KeepAudio::Days30, KeepAudio::Days7];

    /// How many days, or `None` for forever.
    pub fn days(self) -> Option<u32> {
        match self {
            KeepAudio::Forever => None,
            KeepAudio::Days90 => Some(90),
            KeepAudio::Days30 => Some(30),
            KeepAudio::Days7 => Some(7),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            KeepAudio::Forever => "Forever",
            KeepAudio::Days90 => "90 days",
            KeepAudio::Days30 => "30 days",
            KeepAudio::Days7 => "7 days",
        }
    }

    /// What the settings file and the command line call it: `forever`, `90d`, `30d`, `7d`.
    pub fn id(self) -> &'static str {
        match self {
            KeepAudio::Forever => "forever",
            KeepAudio::Days90 => "90d",
            KeepAudio::Days30 => "30d",
            KeepAudio::Days7 => "7d",
        }
    }

    /// Reads `forever`, `30d`, `30` or `30 days`.
    pub fn parse(text: &str) -> Option<KeepAudio> {
        let text = text.trim().to_lowercase();
        let days = text.trim_end_matches("days").trim_end_matches('d').trim();
        KeepAudio::ALL.into_iter().find(|k| k.id() == text || k.days().is_some_and(|n| n.to_string() == days))
    }

    /// Whether this keeps recordings for less time than `other` does.
    pub fn shorter_than(self, other: KeepAudio) -> bool {
        self.days().unwrap_or(u32::MAX) < other.days().unwrap_or(u32::MAX)
    }
}

/// A meeting that ended at or before this moment has had its audio long enough; `None` means
/// never. Days are calendar days where you are now, so across a change to or from summer time
/// the cutoff stays at the same time of day rather than moving by an hour.
pub fn cutoff(keep: KeepAudio, now: &ZonedDateTime) -> Option<Timestamp> {
    let days = keep.days()?;
    now.checked_sub(i64::from(days).days()).ok().map(|then| then.timestamp())
}

/// When a meeting's recording ended: its start plus how long it ran. One imported from a file
/// counts from when it came in, if that's later: it was only here from then.
fn ended(meta: &Meta) -> Timestamp {
    let ran = SignedDuration::from_millis(i64::try_from(meta.duration_ms).unwrap_or(i64::MAX));
    let ended = meta.started_at.timestamp().checked_add(ran).unwrap_or(Timestamp::MAX);
    meta.imported.as_ref().and_then(|i| i.at).map_or(ended, |imported| ended.max(imported))
}

/// What is on disk beside `meeting.json` that the rules look at.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Files {
    pub audio: bool,
    pub transcript: bool,
    pub notes: bool,
}

impl Files {
    pub fn of(meeting: &Meeting) -> Files {
        Files {
            audio: !meeting.audio_files().is_empty(),
            transcript: meeting.has_transcript(),
            notes: meeting.has_enhanced(),
        }
    }
}

/// Why a meeting keeps its audio for now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stays {
    /// Recordings are kept forever.
    Forever,
    /// There is none, or none left.
    NoAudio,
    /// Still recording, not yet transcribed, without finished notes, or its last write-up
    /// failed: the audio is the only way to try again.
    Unfinished,
    /// Kept from assistants. That is the one way a meeting is set apart, so it is left alone.
    Kept,
    /// Kept by hand, whatever the recording retention setting says.
    KeptAudio,
    /// Not old enough yet, or from the future as far as this clock knows.
    Recent,
}

/// Whether a meeting's audio may be deleted now under `keep`: `None` if it may, or why not.
pub fn stays(meta: &Meta, files: Files, keep: KeepAudio, now: &ZonedDateTime) -> Option<Stays> {
    let Some(cutoff) = cutoff(keep, now) else { return Some(Stays::Forever) };
    if !files.audio {
        return Some(Stays::NoAudio);
    }
    let written_up = meta.status == Status::Enhanced
        && meta.failed.is_none()
        && meta.transcribed_with.is_some()
        && files.transcript
        && files.notes;
    if !written_up {
        return Some(Stays::Unfinished);
    }
    if meta.keep_from_assistants {
        return Some(Stays::Kept);
    }
    if meta.keep_audio {
        return Some(Stays::KeptAudio);
    }
    if ended(meta) > cutoff {
        return Some(Stays::Recent);
    }
    None
}

/// A meeting whose audio is due to go, and how big that audio is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Due {
    pub id: String,
    pub bytes: u64,
}

/// The meetings among `meetings` whose audio `keep` would delete now.
pub fn due(meetings: &[Meeting], keep: KeepAudio, now: &ZonedDateTime) -> Vec<Due> {
    meetings
        .iter()
        .filter(|m| stays(&m.meta, Files::of(m), keep, now).is_none())
        .map(|m| Due { id: m.id(), bytes: m.audio_files().iter().map(|f| file_size(f)).sum() })
        .collect()
}

/// What a sweep did.
#[derive(Debug, Default)]
pub struct Swept {
    /// The meetings whose audio went, by id.
    pub removed: Vec<String>,
    pub freed: u64,
    /// Meetings noted as having lost their audio by a removal cut off before it deleted any,
    /// whose note was taken back since they aren't due now.
    pub restored: Vec<String>,
}

/// Deletes the audio of every meeting `keep` says has had it long enough, or only of those in
/// `only` when given (the ones a person was shown). A meeting someone is recording or writing
/// up is claimed, so it is passed over and looked at again next time. `hold` is asked about
/// each meeting just before its files go, and its answer is kept until they have: `None`
/// leaves the meeting be (the one playing, say), and holding the answer keeps it from
/// starting to play meanwhile. A meeting that fails is logged and passed over.
pub fn sweep<G>(
    library: &Library,
    keep: KeepAudio,
    now: &ZonedDateTime,
    only: Option<&[String]>,
    hold: impl Fn(&str) -> Option<G>,
) -> Result<Swept> {
    let mut swept = Swept::default();
    for mut meeting in library.meetings()? {
        let id = meeting.id();
        if meeting.removal_unfinished() && stays(&meeting.meta, Files::of(&meeting), keep, now).is_some() {
            if let Ok(claim) = meeting.claim()
                && meeting.reload().is_ok()
                && meeting.removal_unfinished()
            {
                match meeting.unmark_audio_removed(&claim) {
                    Ok(()) => swept.restored.push(id),
                    Err(e) => log::warn!("couldn't note that \"{}\" kept its audio: {e:#}", meeting.meta.title),
                }
            }
            continue;
        }
        let Some(days) = keep.days() else { continue };
        if only.is_some_and(|ids| !ids.contains(&id)) || stays(&meeting.meta, Files::of(&meeting), keep, now).is_some()
        {
            continue;
        }
        let Ok(claim) = meeting.claim() else { continue };
        // Read again now it is ours: it may have moved on since the list was read.
        if meeting.reload().is_err() || stays(&meeting.meta, Files::of(&meeting), keep, now).is_some() {
            continue;
        }
        let Some(_held) = hold(&id) else { continue };
        // Read once more under the claim just before deleting: keeping the recording may have
        // been set as the sweep reached this meeting.
        if meeting.reload().is_err() || stays(&meeting.meta, Files::of(&meeting), keep, now).is_some() {
            continue;
        }
        match meeting.remove_audio(days, &claim) {
            Ok(freed) => {
                log::info!("removed the recording of \"{}\", older than {days} days", meeting.meta.title);
                swept.freed += freed;
                swept.removed.push(id);
            }
            Err(e) => log::warn!("couldn't remove the recording of \"{}\": {e:#}", meeting.meta.title),
        }
    }
    Ok(swept)
}

/// How much room the meetings folder takes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Footprint {
    /// Everything in the folder.
    pub total: u64,
    /// The recordings in it.
    pub audio: u64,
}

/// Measures the meetings folder: what it holds and how much of it is audio. Reads every
/// folder, so call it off the UI thread.
pub fn footprint(library: &Library) -> Result<Footprint> {
    let meetings = library.meetings()?;
    Ok(Footprint {
        total: folder_size(library.root(), true),
        audio: meetings.iter().flat_map(|m| m.audio_files()).map(|f| file_size(&f)).sum(),
    })
}

fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

/// Everything under `dir`. Links are followed only when `follow` (for the library itself, where
/// a linked meeting counts), never below, so a link can't lead round in circles.
fn folder_size(dir: &Path, follow: bool) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|entry| {
            let path = entry.path();
            let meta = if follow { std::fs::metadata(&path) } else { std::fs::symlink_metadata(&path) };
            match meta {
                Ok(meta) if meta.is_dir() => folder_size(&path, false),
                Ok(meta) if meta.is_file() => meta.len(),
                _ => 0,
            }
        })
        .sum()
}

/// A size as people read it: `640 KB`, `38 MB`, `1.4 GB`. Decimal units, as file managers show.
pub fn size(bytes: u64) -> String {
    const KB: f64 = 1e3;
    const MB: f64 = 1e6;
    const GB: f64 = 1e9;
    // Rounded first, then put in a unit, so 999.6 KB reads as 1 MB rather than 1000 KB.
    let b = bytes as f64;
    if bytes < 1000 {
        return format!("{bytes} bytes");
    }
    let kb = (b / KB).round();
    if kb < 1000.0 {
        return format!("{kb:.0} KB");
    }
    let mb = (b / MB).round();
    if mb < 1000.0 {
        return format!("{mb:.0} MB");
    }
    let tenths = (b / GB * 10.0).round();
    if tenths < 100.0 {
        return format!("{:.1} GB", tenths / 10.0);
    }
    let gb = (b / GB).round();
    if gb < 1000.0 { format!("{gb:.0} GB") } else { format!("{:.1} TB", b / 1e12) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stt::{Segment, Transcript};

    fn at(text: &str) -> ZonedDateTime {
        text.parse().unwrap()
    }

    /// A meeting's details: started at `started`, `minutes` long, written up.
    fn meta(started: &str, minutes: u64) -> Meta {
        serde_json::from_value(serde_json::json!({
            "title": "Call",
            "started_at": started,
            "duration_ms": minutes * 60_000,
            "status": "enhanced",
            "transcribed_with": "local:parakeet",
            "enhanced_with": "model",
        }))
        .unwrap()
    }

    const ALL_THERE: Files = Files { audio: true, transcript: true, notes: true };

    #[test]
    fn forever_keeps_everything() {
        let now = at("2026-11-19T12:00:00[UTC]");
        let ancient = meta("2019-01-01T09:00:00[UTC]", 30);
        assert_eq!(stays(&ancient, ALL_THERE, KeepAudio::Forever, &now), Some(Stays::Forever));
        assert_eq!(cutoff(KeepAudio::Forever, &now), None);
    }

    #[test]
    fn audio_goes_once_the_meeting_ended_that_many_days_ago() {
        let now = at("2026-11-19T12:00:00[UTC]");
        for (keep, days) in [(KeepAudio::Days7, 7), (KeepAudio::Days30, 30), (KeepAudio::Days90, 90)] {
            let end = now.checked_sub((days as i64).days()).unwrap();
            // Ended exactly at the cutoff: old enough. A second later: not yet.
            let exactly = meta(&end.checked_sub(30.minutes()).unwrap().to_string(), 30);
            assert_eq!(stays(&exactly, ALL_THERE, keep, &now), None, "{keep:?}, exactly");
            let just_after =
                meta(&end.checked_sub(30.minutes()).unwrap().checked_add(1.second()).unwrap().to_string(), 30);
            assert_eq!(stays(&just_after, ALL_THERE, keep, &now), Some(Stays::Recent), "{keep:?}, a second short");
            let long_ago = meta(&end.checked_sub(400.days()).unwrap().to_string(), 30);
            assert_eq!(stays(&long_ago, ALL_THERE, keep, &now), None, "{keep:?}, long ago");
        }
    }

    #[test]
    fn age_counts_from_when_the_recording_ended() {
        let now = at("2026-11-19T12:00:00[UTC]");
        // Started eight days ago, but ran for two days (left recording over a weekend).
        let long = meta("2026-11-11T11:00:00[UTC]", 48 * 60);
        assert_eq!(stays(&long, ALL_THERE, KeepAudio::Days7, &now), Some(Stays::Recent));
        let short = meta("2026-11-11T11:00:00[UTC]", 30);
        assert_eq!(stays(&short, ALL_THERE, KeepAudio::Days7, &now), None);
    }

    #[test]
    fn a_meeting_from_the_future_keeps_its_audio() {
        // The clock was set back, or the meeting came from a computer that was ahead.
        let now = at("2026-11-19T12:00:00[UTC]");
        let ahead = meta("2027-02-01T09:00:00[UTC]", 30);
        assert_eq!(stays(&ahead, ALL_THERE, KeepAudio::Days7, &now), Some(Stays::Recent));
    }

    #[test]
    fn days_are_calendar_days_across_the_end_of_summer_time() {
        // Toronto left summer time at 02:00 on 1 November 2026, so the week to the 3rd at noon
        // is 169 hours long, not 168.
        let now = at("2026-11-03T12:00:00-05:00[America/Toronto]");
        assert_eq!(cutoff(KeepAudio::Days7, &now), Some("2026-10-27T16:00:00Z".parse().unwrap()), "noon EDT");
        // Ended at 12:30 EDT a week ago: 168½ hours ago, which is more than 7 × 24, but by the
        // calendar it isn't a week old until 12:30.
        let half_past = meta("2026-10-27T12:00:00-04:00[America/Toronto]", 30);
        assert_eq!(stays(&half_past, ALL_THERE, KeepAudio::Days7, &now), Some(Stays::Recent));
        let before_noon = meta("2026-10-27T11:00:00-04:00[America/Toronto]", 59);
        assert_eq!(stays(&before_noon, ALL_THERE, KeepAudio::Days7, &now), None);
    }

    #[test]
    fn days_are_calendar_days_across_the_start_of_summer_time() {
        // Toronto went to summer time at 02:00 on 8 March 2026: that week is 167 hours long.
        let now = at("2026-03-10T12:00:00-04:00[America/Toronto]");
        assert_eq!(cutoff(KeepAudio::Days7, &now), Some("2026-03-03T17:00:00Z".parse().unwrap()), "noon EST");
        // Ended at 11:30 EST: only 167½ hours ago, but a week ago by the calendar.
        let morning = meta("2026-03-03T11:00:00-05:00[America/Toronto]", 30);
        assert_eq!(stays(&morning, ALL_THERE, KeepAudio::Days7, &now), None);
        let afternoon = meta("2026-03-03T12:00:00-05:00[America/Toronto]", 30);
        assert_eq!(stays(&afternoon, ALL_THERE, KeepAudio::Days7, &now), Some(Stays::Recent));
    }

    #[test]
    fn a_meeting_recorded_in_another_time_zone_is_aged_by_the_moment_it_ended() {
        // Recorded at 20:00 in Tokyo (11:00 UTC) on 1 November; read in Toronto a month later at
        // 08:00 EST (13:00 UTC). By wall clocks "1 Nov 20:00" looks later than the cutoff of
        // "1 Nov 08:00", but it ended two hours before it.
        let now = at("2026-12-01T08:00:00-05:00[America/Toronto]");
        let tokyo = meta("2026-11-01T20:00:00+09:00[Asia/Tokyo]", 30);
        assert_eq!(stays(&tokyo, ALL_THERE, KeepAudio::Days30, &now), None);
        // And one recorded at 03:00 on 1 November in Hawaii, which looks earlier than 08:00 but
        // was 13:00 UTC, the cutoff itself, so it ended after it.
        let honolulu = meta("2026-11-01T03:00:00-10:00[Pacific/Honolulu]", 30);
        assert_eq!(stays(&honolulu, ALL_THERE, KeepAudio::Days30, &now), Some(Stays::Recent));
    }

    #[test]
    fn nothing_unfinished_loses_its_audio() {
        let now = at("2026-11-19T12:00:00[UTC]");
        let old = || meta("2026-01-05T09:00:00[UTC]", 30);
        for status in [Status::Recording, Status::Recorded, Status::Transcribed] {
            let mut m = old();
            m.status = status;
            assert_eq!(stays(&m, ALL_THERE, KeepAudio::Days7, &now), Some(Stays::Unfinished), "{status:?}");
        }
        let mut failed = old();
        failed.failed = Some(crate::store::Failure { reason: "no key".into(), lasting: true });
        assert_eq!(stays(&failed, ALL_THERE, KeepAudio::Days7, &now), Some(Stays::Unfinished), "failed");
        let mut never_transcribed = old();
        never_transcribed.transcribed_with = None;
        assert_eq!(stays(&never_transcribed, ALL_THERE, KeepAudio::Days7, &now), Some(Stays::Unfinished));
        // Said to be written up, but the files that say so are missing.
        for files in [Files { transcript: false, ..ALL_THERE }, Files { notes: false, ..ALL_THERE }] {
            assert_eq!(stays(&old(), files, KeepAudio::Days7, &now), Some(Stays::Unfinished), "{files:?}");
        }
    }

    #[test]
    fn an_old_recording_imported_lately_is_aged_from_its_import() {
        let now = at("2026-11-19T12:00:00[UTC]");
        let mut imported = meta("2026-01-05T09:00:00[UTC]", 30);
        imported.imported = Some(crate::store::Imported {
            file: "zoom_0.mp4".into(),
            format: "MP4".into(),
            at: Some("2026-11-18T12:00:00Z".parse().unwrap()),
        });
        assert_eq!(stays(&imported, ALL_THERE, KeepAudio::Days7, &now), Some(Stays::Recent));
        let later = at("2026-11-25T12:00:00[UTC]");
        assert_eq!(stays(&imported, ALL_THERE, KeepAudio::Days7, &later), None, "a week after it came in");
        // Imported by an older Runola, which didn't say when: aged from the recording.
        imported.imported.as_mut().unwrap().at = None;
        assert_eq!(stays(&imported, ALL_THERE, KeepAudio::Days7, &now), None);
    }

    #[test]
    fn a_meeting_kept_from_assistants_keeps_its_audio() {
        let now = at("2026-11-19T12:00:00[UTC]");
        let mut kept = meta("2026-01-05T09:00:00[UTC]", 30);
        kept.keep_from_assistants = true;
        assert_eq!(stays(&kept, ALL_THERE, KeepAudio::Days7, &now), Some(Stays::Kept));
    }

    #[test]
    fn a_meeting_kept_by_hand_keeps_its_audio() {
        let now = at("2026-11-19T12:00:00[UTC]");
        let mut kept = meta("2026-01-05T09:00:00[UTC]", 30);
        kept.keep_audio = true;
        assert_eq!(stays(&kept, ALL_THERE, KeepAudio::Days7, &now), Some(Stays::KeptAudio));
    }

    #[test]
    fn a_sweep_rechecks_keeping_the_recording_under_the_claim() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let now = at("2026-11-19T12:00:00[UTC]");
        let old = written_up(&library, "Old", "2026-09-01T09:00:00[UTC]");
        // Someone keeps the recording as the sweep reaches it.
        let kept = std::sync::Mutex::new(Meeting::load(old.dir()).unwrap());
        let swept = sweep(&library, KeepAudio::Days30, &now, None, |_| {
            kept.lock().unwrap().modify(|meta| meta.keep_audio = true).unwrap();
            Some(())
        })
        .unwrap();
        assert!(swept.removed.is_empty());
        assert!(!Meeting::load(old.dir()).unwrap().audio_files().is_empty(), "left alone");
    }

    #[test]
    fn a_meeting_without_audio_has_nothing_to_remove() {
        let now = at("2026-11-19T12:00:00[UTC]");
        let gone = Files { audio: false, ..ALL_THERE };
        assert_eq!(stays(&meta("2026-01-05T09:00:00[UTC]", 30), gone, KeepAudio::Days7, &now), Some(Stays::NoAudio));
    }

    #[test]
    fn periods_read_and_compare() {
        assert_eq!(KeepAudio::parse("30d"), Some(KeepAudio::Days30));
        assert_eq!(KeepAudio::parse(" 90 days "), Some(KeepAudio::Days90));
        assert_eq!(KeepAudio::parse("7"), Some(KeepAudio::Days7));
        assert_eq!(KeepAudio::parse("Forever"), Some(KeepAudio::Forever));
        assert_eq!(KeepAudio::parse("12d"), None);
        assert_eq!(KeepAudio::parse(""), None);
        assert!(KeepAudio::Days7.shorter_than(KeepAudio::Days30));
        assert!(KeepAudio::Days90.shorter_than(KeepAudio::Forever));
        assert!(!KeepAudio::Forever.shorter_than(KeepAudio::Days7));
        assert!(!KeepAudio::Days30.shorter_than(KeepAudio::Days30));
        for keep in KeepAudio::ALL {
            assert_eq!(KeepAudio::parse(keep.id()), Some(keep));
        }
    }

    #[test]
    fn sizes_read_as_people_say_them() {
        assert_eq!(size(512), "512 bytes");
        assert_eq!(size(640_000), "640 KB");
        assert_eq!(size(38_200_000), "38 MB");
        assert_eq!(size(1_400_000_000), "1.4 GB");
        assert_eq!(size(23_000_000_000), "23 GB");
        // Rounded before the unit is chosen.
        assert_eq!(size(999_600), "1 MB");
        assert_eq!(size(999_400), "999 KB");
        assert_eq!(size(999_600_000), "1.0 GB");
        assert_eq!(size(9_960_000_000), "10 GB");
        assert_eq!(size(9_940_000_000), "9.9 GB");
        assert_eq!(size(999_700_000_000), "1.0 TB");
    }

    /// A written-up meeting on disk with both tracks, `minutes` long, started at `started`.
    fn written_up(library: &Library, title: &str, started: &str) -> Meeting {
        let mut m = library.create(title, at(started)).unwrap();
        std::fs::write(m.mic_track(), vec![0; 1_000]).unwrap();
        std::fs::write(m.system_track(), vec![0; 3_000]).unwrap();
        m.modify(|meta| {
            meta.status = Status::Recorded;
            meta.duration_ms = 30 * 60_000;
        })
        .unwrap();
        let said = Segment { speaker: "s1".into(), start_ms: 0, end_ms: 900, text: "Hello".into() };
        m.set_transcript(&Transcript { engine: "local:parakeet".into(), segments: vec![said] }).unwrap();
        m.set_enhanced("## Notes", "model").unwrap();
        m
    }

    #[test]
    fn a_sweep_removes_old_audio_and_keeps_everything_else() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let now = at("2026-11-19T12:00:00[UTC]");
        let old = written_up(&library, "Old", "2026-09-01T09:00:00[UTC]");
        // A piece a long write-up cut and didn't get to remove goes too.
        std::fs::write(old.dir().join(".mic.part2.ogg"), vec![0; 500]).unwrap();
        written_up(&library, "Recent", "2026-11-15T09:00:00[UTC]");
        let mut failed = written_up(&library, "Failed", "2026-09-02T09:00:00[UTC]");
        failed.modify(|meta| meta.failed = Some(crate::store::Failure { reason: "x".into(), lasting: true })).unwrap();
        let mut unfinished = library.create("Unfinished", at("2026-09-03T09:00:00[UTC]")).unwrap();
        std::fs::write(unfinished.mic_track(), b"audio").unwrap();
        unfinished.modify(|meta| meta.status = Status::Recorded).unwrap();
        let playing = written_up(&library, "Playing", "2026-09-04T09:00:00[UTC]");
        let busy = written_up(&library, "Busy", "2026-09-05T09:00:00[UTC]");
        let claim = busy.claim().unwrap();

        let meetings = library.meetings().unwrap();
        let going = due(&meetings, KeepAudio::Days30, &now);
        let ids: Vec<&str> = going.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids.len(), 3, "{ids:?}");
        assert!(going.iter().any(|d| d.id == old.id() && d.bytes == 4_500));
        assert!(due(&meetings, KeepAudio::Days90, &now).is_empty(), "none is 90 days old yet");
        assert!(due(&meetings, KeepAudio::Forever, &now).is_empty());
        assert_eq!(due(&meetings, KeepAudio::Days7, &now).len(), 3, "Recent is four days old");

        let swept = sweep(&library, KeepAudio::Days30, &now, None, |id| (id != playing.id()).then_some(())).unwrap();
        assert_eq!(swept.removed, vec![old.id()], "the one playing and the one claimed are left");
        assert_eq!(swept.freed, 4_500);
        let read = Meeting::load(old.dir()).unwrap();
        assert!(read.audio_files().is_empty());
        assert_eq!(read.meta.audio_removed.map(|r| r.after_days), Some(30));
        assert_eq!(read.meta.status, Status::Enhanced);
        assert!(read.transcript().unwrap().is_some() && read.enhanced().unwrap().is_some());
        for kept in [&failed, &unfinished, &playing, &busy] {
            assert!(!Meeting::load(kept.dir()).unwrap().audio_files().is_empty(), "{}", kept.meta.title);
        }

        drop(claim);
        let again = sweep(&library, KeepAudio::Days30, &now, None, |_| Some(())).unwrap();
        assert_eq!(again.removed.len(), 2, "the claimed one goes once it is let go, with the one that played");
        let once = sweep(&library, KeepAudio::Days30, &now, None, |_| Some(())).unwrap();
        assert!(once.removed.is_empty(), "once is enough");
    }

    #[test]
    fn a_meeting_without_its_audio_is_never_transcribed_again() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut m = written_up(&library, "Old", "2026-09-01T09:00:00[UTC]");
        let claim = m.claim().unwrap();
        m.remove_audio(30, &claim).unwrap();
        drop(claim);
        let config = crate::config::Config::default();
        let error =
            crate::pipeline::write_up_again(&config, &mut m, &mut |_| {}, &crate::jobs::Cancel::never()).unwrap_err();
        assert!(format!("{error:#}").contains("removed after 30 days"), "{error:#}");
        let read = Meeting::load(m.dir()).unwrap();
        assert!(read.transcript().unwrap().is_some(), "the transcript is still there");
        let error = crate::pipeline::transcribe(&config, &read, &mut |_| {}).unwrap_err();
        assert!(format!("{error:#}").contains("nothing to transcribe"), "{error:#}");
    }

    #[test]
    fn the_footprint_counts_the_folder_and_its_audio() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        written_up(&library, "Old", "2026-06-01T09:00:00[UTC]");
        written_up(&library, "Week", "2026-11-15T09:00:00[UTC]");
        let found = footprint(&library).unwrap();
        assert_eq!(found.audio, 2 * 4_000);
        assert!(found.total > found.audio, "the notes and details count too");
    }

    #[test]
    fn a_sweep_after_confirming_takes_only_the_meetings_shown() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let now = at("2026-11-19T12:00:00[UTC]");
        let shown = written_up(&library, "Shown", "2026-09-01T09:00:00[UTC]");
        // Written up after the count was shown, or simply not counted then.
        let later = written_up(&library, "Later", "2026-09-02T09:00:00[UTC]");
        let ids = [shown.id()];
        let swept = sweep(&library, KeepAudio::Days30, &now, Some(&ids), |_| Some(())).unwrap();
        assert_eq!(swept.removed, ids);
        assert!(!Meeting::load(later.dir()).unwrap().audio_files().is_empty());
    }

    #[test]
    fn a_meeting_is_asked_about_at_the_moment_its_files_would_go() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let now = at("2026-11-19T12:00:00[UTC]");
        let old = written_up(&library, "Old", "2026-09-01T09:00:00[UTC]");
        // What is playing is read when asked, not before the sweep starts.
        let playing = std::sync::Mutex::new(None::<String>);
        let asked = std::cell::Cell::new(0);
        let hold = |id: &str| {
            asked.set(asked.get() + 1);
            *playing.lock().unwrap() = Some(id.to_string()); // it started playing meanwhile
            let held = playing.lock().unwrap();
            (held.as_deref() != Some(id)).then_some(())
        };
        assert!(sweep(&library, KeepAudio::Days30, &now, None, hold).unwrap().removed.is_empty());
        assert_eq!(asked.get(), 1);
        assert!(!Meeting::load(old.dir()).unwrap().audio_files().is_empty(), "left playing");
    }

    #[test]
    fn a_removal_that_deletes_nothing_takes_its_note_back() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let mut m = written_up(&library, "Old", "2026-09-01T09:00:00[UTC]");
        let claim = m.claim().unwrap();
        crate::store::FAIL_NEXT_REMOVE.with(|fail| fail.set(true));
        assert!(m.remove_audio(30, &claim).is_err());
        drop(claim);
        let read = Meeting::load(m.dir()).unwrap();
        assert_eq!(read.meta.audio_removed, None, "the recording is all still there");
        assert_eq!(read.audio_files().len(), 2);
        let claim = read.claim().unwrap();
        assert!(read.stage_rewrite(&claim).is_ok());
    }

    #[test]
    fn a_removal_cut_off_before_deleting_anything_is_undone_unless_still_due() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let now = at("2026-11-19T12:00:00[UTC]");
        // Killed between noting the removal and deleting a file.
        let mut m = written_up(&library, "Old", "2026-09-01T09:00:00[UTC]");
        m.modify(|meta| {
            meta.mic.peak = 0.5;
            meta.system.peak = 0.5;
            meta.audio_removed = Some(crate::store::AudioRemoved { at: jiff::Timestamp::now(), after_days: 30 });
        })
        .unwrap();
        assert!(m.removal_unfinished());
        // Recordings are kept forever now, so it keeps them, and its note goes.
        let swept = sweep(&library, KeepAudio::Forever, &now, None, |_| Some(())).unwrap();
        assert_eq!(swept.restored, vec![m.id()]);
        let read = Meeting::load(m.dir()).unwrap();
        assert_eq!((read.meta.audio_removed, read.audio_files().len()), (None, 2));

        // Still due, the removal is finished instead.
        m.reload().unwrap();
        m.modify(|meta| {
            meta.audio_removed = Some(crate::store::AudioRemoved { at: jiff::Timestamp::now(), after_days: 30 })
        })
        .unwrap();
        let swept = sweep(&library, KeepAudio::Days30, &now, None, |_| Some(())).unwrap();
        assert_eq!((swept.removed.len(), swept.restored.len()), (1, 0));
        let read = Meeting::load(m.dir()).unwrap();
        assert!(read.audio_files().is_empty() && read.meta.audio_removed.is_some());
        assert!(!read.removal_unfinished(), "finished");
    }

    #[test]
    fn a_meeting_loaded_before_its_audio_went_still_keeps_its_transcript() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let now = at("2026-11-19T12:00:00[UTC]");
        let m = written_up(&library, "Old", "2026-09-01T09:00:00[UTC]");
        // Write Up Again loads it, then the sweep gets in before it is claimed.
        let mut stale = Meeting::load(m.dir()).unwrap();
        assert_eq!(sweep(&library, KeepAudio::Days30, &now, None, |_| Some(())).unwrap().removed.len(), 1);
        assert!(stale.meta.audio_removed.is_none(), "it doesn't know yet");
        assert!(
            crate::pipeline::write_up_again(
                &crate::config::Config::default(),
                &mut stale,
                &mut |_| {},
                &crate::jobs::Cancel::never(),
            )
            .is_err()
        );
        let read = Meeting::load(m.dir()).unwrap();
        assert!(read.transcript().unwrap().is_some() && read.enhanced().unwrap().is_some());
    }
}
