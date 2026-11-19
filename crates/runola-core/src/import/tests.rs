use std::path::{Path, PathBuf};

use super::*;
use crate::jobs::Cancelled;
use crate::store::{Library, SYSTEM_TRACK, Status};

fn media(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/media").join(name)
}

fn library() -> (tempfile::TempDir, Library) {
    let dir = tempfile::tempdir().unwrap();
    let library = Library::open(dir.path().join("Runola")).unwrap();
    (dir, library)
}

/// Everything in the library's folder, hidden entries too.
fn everything_in(library: &Library) -> Vec<String> {
    std::fs::read_dir(library.root()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
}

fn run(library: &Library, file: &Path) -> Result<Meeting> {
    import(library, file, &Options::default(), &mut |_| {}, &Cancel::never())
}

/// A WAV of `seconds` of a tone, `channels` wide at `rate`.
fn wav(path: &Path, rate: u32, channels: u16, seconds: f32, level: f32) {
    let frames = (rate as f32 * seconds) as usize;
    let mut data = Vec::new();
    for i in 0..frames {
        let sample = ((i as f32 * 0.05).sin() * level * i16::MAX as f32) as i16;
        for _ in 0..channels {
            data.extend_from_slice(&sample.to_le_bytes());
        }
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * channels as u32 * 2).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&data);
    std::fs::write(path, out).unwrap();
}

#[test]
fn formats_are_told_apart_by_their_first_bytes() {
    let head = |name: &str| {
        std::fs::read(media(name)).unwrap()[..256.min(std::fs::metadata(media(name)).unwrap().len() as usize)].to_vec()
    };
    for (name, container) in [
        ("tone.m4a", Container::Mp4),
        ("tone.mp4", Container::Mp4),
        ("tone.mov", Container::Mp4),
        ("tone.mp3", Container::Mp3),
        ("tone.aac", Container::Aac),
        ("tone.wav", Container::Wav),
        ("tone.aiff", Container::Aiff),
        ("tone.flac", Container::Flac),
        ("tone.ogg", Container::Ogg),
        ("tone.opus", Container::Ogg),
        ("tone.webm", Container::Matroska),
    ] {
        assert_eq!(detect(&head(name)).unwrap(), container, "{name}");
    }
    // What a file is, not what it is called: an MP3 without its ID3 tag starts with a frame.
    assert_eq!(detect(&[0xFF, 0xFB, 0x90, 0x64]).unwrap(), Container::Mp3);
    assert_eq!(detect(b"\0\0\0\x14ftypqt  \0\0\0\0").unwrap(), Container::Mp4);
    assert_eq!(detect(b"\0\0\0\x08wide\0\0\0\0mdat").unwrap(), Container::Mp4, "QuickTime without ftyp");

    let refused = |head: &[u8]| detect(head).unwrap_err().0;
    assert!(refused(b"RF64\xff\xff\xff\xffWAVEds64").contains("RF64"), "named, not called damaged");
    let wma = refused(&[0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11]);
    assert!(wma.contains("WMA") && wma.contains("M4A, MP3"), "says what does work: {wma}");
    assert!(refused(b"#!AMR\n").contains("AMR"));
    assert!(refused(b"RIFF\0\0\0\0AVI LIST").contains("AVI"));
    assert!(refused(b"\x89PNG\r\n\x1a\n").contains("picture"));
    assert!(refused(b"\0\0\0\x18ftypheic").contains("picture"));
    assert!(refused(b"%PDF-1.7").contains("document"));
    assert!(refused(b"").contains("empty"));
    assert!(refused(b"hello, world").contains("can’t read"));
}

#[test]
fn titles_come_from_file_names_that_say_something() {
    let title = |name: &str| title_from(Path::new(name));
    assert_eq!(title("Weekly sync (2026-11-10 14:02 GMT-5).mp4"), "Weekly sync");
    assert_eq!(title("Weekly sync (2026-11-10 14:02 GMT-5) (1).mp4"), "Weekly sync", "a second download");
    assert_eq!(title("Customer_call_with_Acme.m4a"), "Customer call with Acme");
    assert_eq!(title("roadmap-review.webm"), "roadmap review");
    assert_eq!(title("Design review - Recording.mp4"), "Design review");
    assert_eq!(title("2026-11-10 Standup.m4a"), "Standup");
    assert_eq!(title("1-on-1 with Priya.m4a"), "1-on-1 with Priya");
    assert_eq!(title("Q3 planning v2.mp3"), "Q3 planning v2");
    // Names a machine gave: the notes will name the meeting instead.
    for nothing in [
        "zoom_0.mp4",
        "audio1234567890.m4a",
        "video1234567890.mp4",
        "GMT20261110-150322_Recording_1920x1080.mp4",
        "GMT20261110-150322_Recording.m4a",
        "New Recording 3.m4a",
        "Recording.m4a",
        "abc-defg-hij (2026-11-10 14:02 GMT-5).webm",
        "abc-defg-hij.webm",
        "20261110_140203.wav",
        "untitled.mp3",
    ] {
        assert_eq!(title(nothing), DEFAULT_TITLE, "{nothing}");
    }
}

#[test]
fn tag_dates_need_a_time_of_day() {
    let utc = |text: &str| moment(text).map(|at| at.to_string());
    assert_eq!(utc("2026-11-10T14:02:03Z").unwrap(), "2026-11-10T14:02:03Z");
    assert_eq!(utc("2026-11-10T14:02:03.000000Z").unwrap(), "2026-11-10T14:02:03Z");
    assert_eq!(utc("2026-11-10T09:02:03-0500").unwrap(), "2026-11-10T14:02:03Z", "QuickTime's offsets");
    assert_eq!(utc("2026-11-10T09:02:03-05:00").unwrap(), "2026-11-10T14:02:03Z");
    assert!(moment("2026-11-10 14:02:03").is_some(), "local time");
    assert!(moment("2026-11-10").is_none(), "a day says too little");
    assert!(moment("2026").is_none());
    assert!(moment("1904-01-01T00:00:00Z").is_none(), "an unset clock");
    assert!(moment("2999-01-01T00:00:00Z").is_none(), "the future");
    assert!(moment("soon").is_none());
}

#[test]
fn start_times_come_from_inside_the_file_first() {
    let modified = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_790_000_000);
    let started = |name: &str, container| started_at(&media(name), container, &[], Some(modified)).timestamp();
    for (name, container) in [
        ("tone.m4a", Container::Mp4),
        ("tone.mp4", Container::Mp4),
        ("tone.mov", Container::Mp4),
        ("tone.webm", Container::Matroska),
    ] {
        assert_eq!(started(name, container).as_second(), 1_794_319_323, "{name}: 2026-11-10T14:02:03Z");
    }
    // No date inside: when the file was last changed.
    assert_eq!(started("tone.mp3", Container::Mp3).as_second(), 1_790_000_000);
    // A tag with one, where the container has none.
    let tags = [("date".to_string(), "2026-11-10T14:02:03Z".to_string())];
    let tagged = started_at(&media("tone.flac"), Container::Flac, &tags, Some(modified));
    assert_eq!(tagged.timestamp().as_second(), 1_794_319_323);
    // To the second, with nanoseconds of its own, so two imports of one file are two meetings.
    assert_ne!(tagged.timestamp().subsec_nanosecond(), 0);
    assert_eq!(tagged.time_zone(), &TimeZone::system());
}

#[test]
fn every_format_imports_as_one_mixed_track() {
    let (_tmp, library) = library();
    for (name, seconds, format) in [
        ("tone.m4a", 2.0, "M4A"),
        ("tone.mp4", 2.0, "MP4"),
        ("tone.mov", 2.0, "MOV"),
        ("tone.mp3", 2.0, "MP3"),
        ("tone.aac", 2.0, "AAC"),
        ("tone.wav", 1.0, "WAV"),
        ("tone.aiff", 1.0, "AIFF"),
        ("tone.flac", 1.0, "FLAC"),
        ("tone.ogg", 2.0, "Ogg"),
        ("tone.opus", 2.0, "OPUS"),
        ("tone.webm", 2.0, "WebM"),
    ] {
        let mut seen = Vec::new();
        let meeting =
            import(&library, &media(name), &Options::default(), &mut |done| seen.push(done), &Cancel::never())
                .unwrap_or_else(|e| panic!("{name}: {e:#}"));
        let meta = &meeting.meta;
        assert_eq!(meta.status, Status::Recorded, "{name}");
        let length = meta.duration_ms as f32 / 1000.0;
        // Encoders pad a frame or two at either end.
        assert!((length - seconds).abs() < 0.15, "{name}: {length} s");
        assert!(meta.system.has_audio() && !meta.mic.has_audio(), "{name}: one track, not the microphone");
        let imported = meta.imported.as_ref().unwrap();
        assert_eq!((imported.file.as_str(), imported.format.as_str()), (name, format));
        assert_eq!(meta.title, "tone", "{name}");
        let decoded = crate::audio::read_ogg_opus(&meeting.dir().join(SYSTEM_TRACK)).unwrap();
        assert!((decoded.len() as f32 / 48_000.0 - length).abs() < 0.05, "{name}: stored at 48 kHz");
        assert!(!meeting.mic_track().exists(), "{name}");
        assert!(seen.windows(2).all(|w| w[0] <= w[1]) && seen.last() == Some(&1.0), "{name}: {seen:?}");
    }
    assert_eq!(library.meetings().unwrap().len(), 11);
}

#[test]
fn stereo_at_any_rate_is_mixed_down_to_48_khz() {
    let (tmp, library) = library();
    let file = tmp.path().join("Interview with Sam.wav");
    wav(&file, 22_050, 2, 3.0, 0.5);
    let meeting = run(&library, &file).unwrap();
    assert_eq!(meeting.meta.title, "Interview with Sam");
    assert!((meeting.meta.duration_ms as i64 - 3000).abs() < 30, "{}", meeting.meta.duration_ms);
    assert!((meeting.meta.system.peak - 0.5).abs() < 0.05, "{}", meeting.meta.system.peak);
    let decoded = crate::audio::read_ogg_opus(&meeting.dir().join(SYSTEM_TRACK)).unwrap();
    assert!((decoded.len() as i64 - 3 * 48_000).abs() < 1000, "{}", decoded.len());
}

#[test]
fn the_original_is_only_read() {
    let (tmp, library) = library();
    let file = tmp.path().join("memo.m4a");
    std::fs::copy(media("tone.m4a"), &file).unwrap();
    let before = (std::fs::read(&file).unwrap(), std::fs::metadata(&file).unwrap().modified().unwrap());
    let options = Options { title: Some("Hallway chat".into()), template: Some("standup".into()) };
    let meeting = import(&library, &file, &options, &mut |_| {}, &Cancel::never()).unwrap();
    assert_eq!((std::fs::read(&file).unwrap(), std::fs::metadata(&file).unwrap().modified().unwrap()), before);
    assert_eq!(meeting.meta.title, "Hallway chat");
    assert_eq!(meeting.meta.template.as_deref(), Some("standup"));
    // Read back from disk, as the rest of Runola will.
    let found = library.find("Hallway").unwrap();
    assert_eq!(found.meta.imported, meeting.meta.imported);
    assert!(found.id().starts_with("2026-11-10 "), "{}", found.id());
}

#[test]
fn a_file_that_cant_be_read_leaves_nothing_behind() {
    let (tmp, library) = library();
    let write = |name: &str, bytes: &[u8]| {
        let path = tmp.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let mut m4a = std::fs::read(media("tone.m4a")).unwrap();
    m4a.truncate(m4a.len() / 3);
    let mut garbage = b"\0\0\0\x18ftypM4A \0\0\0\0M4A mp42isom".to_vec();
    garbage.extend((0..20_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8));
    let silent = tmp.path().join("silent.wav");
    wav(&silent, 16_000, 1, 2.0, 0.0);
    let cases = [
        (write("cut short.m4a", &m4a), "couldn’t be read"),
        (write("garbage.m4a", &garbage), "couldn’t be read"),
        (write("song.wma", &[0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9]), "WMA"),
        (write("empty.mp3", b""), "empty"),
        (write("notes.txt", b"just some notes"), "can’t read"),
        (silent, "silent"),
        (media("picture-only.mp4"), "no sound"),
        (tmp.path().to_path_buf(), "folder"),
    ];
    for (file, says) in cases {
        let error = run(&library, &file).unwrap_err();
        let message = format!("{error:#}");
        assert!(error.is::<Unreadable>(), "{}: {message}", file.display());
        assert!(message.contains(says), "{}: {message}", file.display());
        assert!(!message.contains(tmp.path().to_str().unwrap()), "names the file, not where it is: {message}");
        assert_eq!(everything_in(&library), Vec::<String>::new(), "{} left something", file.display());
    }
    assert!(run(&library, &tmp.path().join("not there.m4a")).is_err());
    assert_eq!(everything_in(&library), Vec::<String>::new());
}

#[test]
fn an_import_stopped_part_way_leaves_nothing_behind() {
    let (tmp, library) = library();
    let file = tmp.path().join("long.wav");
    wav(&file, 16_000, 1, 60.0, 0.4);
    let cancel = Cancel::default();
    let mut seen = 0;
    let stopping = cancel.clone();
    let outcome = import(
        &library,
        &file,
        &Options::default(),
        &mut |_| {
            seen += 1;
            if seen == 3 {
                // Part-way, with the staged track half written.
                assert_eq!(everything_in(&library).len(), 1, "being put together out of sight");
                assert!(library.meetings().unwrap().is_empty(), "and not a meeting yet");
                stopping.cancel();
            }
        },
        &cancel,
    );
    assert!(outcome.unwrap_err().is::<Cancelled>());
    assert_eq!(everything_in(&library), Vec::<String>::new());
}

#[test]
fn a_file_that_ends_early_is_kept_and_says_so() {
    let (tmp, library) = library();
    let file = tmp.path().join("cut.wav");
    wav(&file, 16_000, 1, 10.0, 0.4);
    // The header still says ten seconds; a download cut off after four.
    let bytes = std::fs::read(&file).unwrap();
    std::fs::write(&file, &bytes[..44 + 4 * 16_000 * 2]).unwrap();
    let meeting = run(&library, &file).unwrap();
    assert!((meeting.meta.duration_ms as i64 - 4000).abs() < 50);
    let problem = meeting.meta.problems.first().expect("a problem noted");
    assert!(problem.contains("0:04") && problem.contains("0:10"), "{problem}");
}

#[test]
fn staging_left_by_a_crash_is_cleared_and_never_listed() {
    let (_tmp, library) = library();
    let staged = library.stage().unwrap();
    std::fs::write(staged.dir().join("meeting.json"), "{}").unwrap();
    assert!(library.meetings().unwrap().is_empty(), "a meeting being put together isn't one yet");
    // A crash: the folder stays, until it is old.
    let dir = staged.dir().to_path_buf();
    std::mem::forget(staged);
    drop(library.stage().unwrap());
    assert!(dir.exists(), "it could be another Runola's, still working");
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(7 * 60 * 60);
    std::fs::File::open(&dir).unwrap().set_modified(old).unwrap();
    drop(library.stage().unwrap());
    assert!(!dir.exists());
}

#[test]
fn mvhd_and_date_utc_are_found_however_they_are_laid_out() {
    let tmp = tempfile::tempdir().unwrap();
    // A 64-bit `mdat` before `moov`, and a version 1 `mvhd`.
    let mut mp4 = Vec::new();
    mp4.extend_from_slice(&16u32.to_be_bytes());
    mp4.extend_from_slice(b"ftypisom\0\0\0\0");
    mp4.extend_from_slice(&1u32.to_be_bytes());
    mp4.extend_from_slice(b"mdat");
    mp4.extend_from_slice(&24u64.to_be_bytes());
    mp4.extend_from_slice(&[0; 8]);
    let created: u64 = 1_794_319_323 + 2_082_844_800;
    let mut mvhd = vec![1, 0, 0, 0];
    mvhd.extend_from_slice(&created.to_be_bytes());
    mvhd.extend_from_slice(&[0; 20]);
    let moov_len = 8 + 8 + mvhd.len() as u32;
    mp4.extend_from_slice(&moov_len.to_be_bytes());
    mp4.extend_from_slice(b"moov");
    mp4.extend_from_slice(&(8 + mvhd.len() as u32).to_be_bytes());
    mp4.extend_from_slice(b"mvhd");
    mp4.extend_from_slice(&mvhd);
    let path = tmp.path().join("a.mp4");
    std::fs::write(&path, &mp4).unwrap();
    assert_eq!(mp4_created(&path).unwrap().as_second(), 1_794_319_323);

    // A segment of unknown size, as a recording made in a browser has.
    let ns: i64 = (1_794_319_323 - 978_307_200) * 1_000_000_000;
    let mut mkv = vec![0x1A, 0x45, 0xDF, 0xA3, 0x84, b'w', b'e', b'b', b'm'];
    mkv.extend_from_slice(&[0x18, 0x53, 0x80, 0x67, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
    mkv.extend_from_slice(&[0xEC, 0x82, 0, 0]);
    mkv.extend_from_slice(&[0x15, 0x49, 0xA9, 0x66, 0x8B, 0x44, 0x61, 0x88]);
    mkv.extend_from_slice(&ns.to_be_bytes());
    let path = tmp.path().join("a.webm");
    std::fs::write(&path, &mkv).unwrap();
    assert_eq!(matroska_created(&path).unwrap().as_second(), 1_794_319_323);
    // Without one, nothing: never a guess.
    std::fs::write(&path, &mkv[..21]).unwrap();
    assert!(matroska_created(&path).is_none());
}

/// A WAV whose header says what `rate`, `riff` and `data` say, around four seconds of a tone.
fn wav_with(path: &Path, rate: Option<u32>, riff: Option<u32>, data: Option<u32>) {
    wav(path, 16_000, 1, 4.0, 0.4);
    let mut bytes = std::fs::read(path).unwrap();
    let mut put = |at: usize, value: Option<u32>| {
        if let Some(value) = value {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
    };
    put(4, riff);
    put(24, rate);
    put(28, rate.map(|rate| rate.wrapping_mul(2)));
    put(40, data);
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn damaged_copies_of_every_sample_never_panic_or_leave_anything() {
    // Symphonia asserts on some damage (Matroska's EBML header, MP4's sample tables); a panic
    // must come back as a damaged file, never escape and leave an import hanging.
    let dir = tempfile::tempdir().unwrap();
    let (_tmp, library) = library();
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize
    };
    let (mut kept, mut refused) = (0, 0);
    for name in [
        "tone.m4a",
        "tone.mp4",
        "tone.mov",
        "tone.mp3",
        "tone.aac",
        "tone.wav",
        "tone.aiff",
        "tone.flac",
        "tone.ogg",
        "tone.opus",
        "tone.webm",
    ] {
        let original = std::fs::read(media(name)).unwrap();
        for i in 0..48 {
            let mut bytes = original.clone();
            match i % 4 {
                // Bits flipped anywhere.
                0 | 1 => (0..1 + next() % 8).for_each(|_| {
                    let at = next() % bytes.len();
                    bytes[at] ^= 1 << (next() % 8);
                }),
                // In the headers, where the parsers trust what they read.
                2 => (0..1 + next() % 4).for_each(|_| {
                    let at = next() % bytes.len().min(512);
                    bytes[at] = next() as u8;
                }),
                // Cut off anywhere.
                _ => bytes.truncate(next() % bytes.len()),
            }
            let path = dir.path().join(format!("{i}-{name}"));
            std::fs::write(&path, &bytes).unwrap();
            match run(&library, &path) {
                Ok(meeting) => {
                    kept += 1;
                    assert!(meeting.meta.duration_ms <= 3000, "{name} #{i}: {} ms", meeting.meta.duration_ms);
                    std::fs::remove_dir_all(meeting.dir()).unwrap();
                }
                Err(e) => {
                    refused += 1;
                    assert!(e.is::<Unreadable>(), "{name} #{i}: {e:#}");
                }
            }
            assert_eq!(everything_in(&library), Vec::<String>::new(), "{name} #{i} left something");
        }
    }
    println!("{kept} damaged copies kept what they could, {refused} refused");
}

/// A WebM that makes Symphonia's Matroska reader panic, every time.
pub(crate) fn panicking_webm() -> Vec<u8> {
    let mut bytes = std::fs::read(media("tone.webm")).unwrap();
    bytes[4] = 0;
    bytes
}

#[test]
fn a_decoder_that_panics_is_a_damaged_file() {
    let (tmp, library) = library();
    let file = tmp.path().join("meet.webm");
    std::fs::write(&file, panicking_webm()).unwrap();
    let decoding = std::panic::catch_unwind(|| {
        let source = MediaSourceStream::new(Box::new(std::io::Cursor::new(panicking_webm())), Default::default());
        symphonia::default::get_probe()
            .format(&Hint::new(), source, &FormatOptions::default(), &MetadataOptions::default())
            .map(|_| ())
    });
    assert!(decoding.is_err(), "Symphonia still panics on this, so the test still tests something");
    let error = run(&library, &file).unwrap_err();
    assert!(error.is::<Unreadable>() && format!("{error}").contains("may be damaged"), "{error:#}");
    assert_eq!(everything_in(&library), Vec::<String>::new());
}

#[test]
fn rates_no_recording_has_are_refused() {
    let (tmp, library) = library();
    for rate in [0, 1, 400, 1_000_000] {
        let file = tmp.path().join(format!("{rate}.wav"));
        wav_with(&file, Some(rate), None, None);
        let message = format!("{:#}", run(&library, &file).unwrap_err());
        assert!(message.contains("damaged"), "{rate}: {message}");
        assert_eq!(everything_in(&library), Vec::<String>::new());
    }
    let file = tmp.path().join("phone.wav");
    wav_with(&file, Some(8_000), None, None);
    assert!(run(&library, &file).is_ok(), "telephone audio is a recording");
}

#[test]
fn a_wav_still_being_written_is_kept_and_says_so() {
    let (tmp, library) = library();
    // As recorders leave the header until they finish: no length, or one for the whole disk.
    for (riff, data) in [(0, u32::MAX), (u32::MAX, u32::MAX), (0, 0), (100, 320_000)] {
        let file = tmp.path().join("growing.wav");
        wav_with(&file, None, Some(riff), Some(data));
        let meeting = run(&library, &file).unwrap_or_else(|e| panic!("{riff} {data}: {e:#}"));
        assert!((meeting.meta.duration_ms as i64 - 4000).abs() < 50, "{riff} {data}");
        let note = meeting.meta.problems.first().unwrap_or_else(|| panic!("{riff} {data}: no note"));
        assert!(note.contains("0:04") && !note.contains(":16:"), "{riff} {data}: {note}");
        std::fs::remove_dir_all(meeting.dir()).unwrap();
    }
}

#[test]
fn box_sizes_that_overflow_are_not_followed() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("huge.mp4");
    let mut mp4 = Vec::new();
    mp4.extend_from_slice(&1u32.to_be_bytes());
    mp4.extend_from_slice(b"free");
    mp4.extend_from_slice(&u64::MAX.to_be_bytes());
    mp4.extend_from_slice(&[0; 32]);
    std::fs::write(&path, &mp4).unwrap();
    assert!(mp4_created(&path).is_none());
    mp4[8..16].copy_from_slice(&(u64::MAX - 4).to_be_bytes());
    std::fs::write(&path, &mp4).unwrap();
    assert!(mp4_created(&path).is_none());
}

#[test]
fn the_same_file_imported_twice_is_two_meetings() {
    let (tmp, library) = library();
    let file = tmp.path().join("Sync.wav");
    wav(&file, 16_000, 1, 1.0, 0.4);
    let first = run(&library, &file).unwrap();
    let second = run(&library, &file).unwrap();
    assert_ne!(first.uid(), second.uid());
    assert_eq!(library.find(&first.uid()).unwrap().dir(), first.dir());
    assert_eq!(library.find(&second.uid()).unwrap().dir(), second.dir());
    // However the clock falls, a uid taken is never handed out again.
    let at = first.meta.started_at.clone();
    assert_ne!(crate::store::uid_for(&unique(&library, at).unwrap()), first.uid());
}

#[test]
fn a_file_dated_when_no_recording_could_be_starts_now() {
    let (tmp, library) = library();
    let file = tmp.path().join("odd.wav");
    wav(&file, 16_000, 1, 1.0, 0.4);
    let epoch = std::time::SystemTime::UNIX_EPOCH;
    for modified in [epoch, epoch + std::time::Duration::from_secs(1_950_000_000)] {
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(modified).unwrap();
        let meeting = run(&library, &file).unwrap();
        let off = (meeting.meta.started_at.timestamp() - Timestamp::now()).get_seconds().abs();
        assert!(off < 60, "{modified:?} became {}", meeting.meta.started_at);
    }
}

#[test]
fn stopped_as_it_finishes_is_stopped() {
    let (tmp, library) = library();
    let file = tmp.path().join("short.wav");
    wav(&file, 16_000, 1, 1.0, 0.4);
    let cancel = Cancel::default();
    let stopping = cancel.clone();
    let outcome = import(
        &library,
        &file,
        &Options::default(),
        &mut |done| {
            if done >= 1.0 {
                stopping.cancel();
            }
        },
        &cancel,
    );
    assert!(outcome.unwrap_err().is::<Cancelled>());
    assert_eq!(everything_in(&library), Vec::<String>::new());
}
