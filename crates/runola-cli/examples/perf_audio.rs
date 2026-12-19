//! The parts of the pipeline that don't need a window or a service. See scripts/perf.sh.

use std::path::Path;
use std::time::{Duration, Instant};

use runola_core::{capture::Capture, import, store::Library};
use serde_json::json;

fn main() {
    let root = std::env::current_dir().unwrap();
    assert!(root.join(".runola-perf").is_file() && std::env::var_os("HOME").unwrap() == root.join("home"));
    match std::env::args().nth(1).as_deref() {
        Some("import") => {
            let library = Library::open(root.join("import")).unwrap();
            assert!(library.meetings().unwrap().is_empty());
            let start = Instant::now();
            let m =
                import::import(&library, Path::new("hour.m4a"), &Default::default(), &mut |_| {}, &Default::default())
                    .unwrap();
            let ms = start.elapsed().as_secs_f64() * 1000.;
            assert!(m.meta.duration_ms.abs_diff(3_600_000) < 100 && m.meta.system.has_audio());
            assert!(m.meta.problems.is_empty());
            m.set_notes("ship friday").unwrap();
            println!(
                "{}",
                json!({"import ms":ms, "import audio bytes":m.dir().join("system.ogg").metadata().unwrap().len()})
            );
        }
        #[cfg(feature = "local")]
        Some("speech") => {
            use runola_core::stt::{
                Engine,
                local::{Local, models},
            };
            // No ensure(): a missing model must never turn into a download.
            let paths = models::Paths {
                recogniser: root.join(models::PARAKEET.file),
                diarizer: root.join(models::DIARIZER.file),
            };
            let engine = Local::new(&models::PARAKEET, paths, None);
            let start = Instant::now();
            let words = engine.transcribe_track(Path::new("speech.ogg"), true, &|_| {}).unwrap();
            let seconds = start.elapsed().as_secs_f64();
            assert!(words.last().unwrap().end_ms > 290_000 && words.iter().map(|w| w.text.len()).sum::<usize>() > 1000);
            if std::env::var_os("RUNOLA_PERF_COMPARE").is_some() {
                std::fs::write("utterances.json", serde_json::to_vec(&words).unwrap()).unwrap();
            }
            println!(
                "{}",
                json!({"speech seconds":seconds, "speech RTF":seconds/300., "speech utterances":words.len()})
            );
        }
        Some("capture") => {
            assert_eq!(std::env::var_os("PIPEWIRE_RUNTIME_DIR").unwrap(), root.join("run"));
            assert_eq!(std::env::var("PIPEWIRE_REMOTE").unwrap(), "pipewire-0");
            let seconds: u64 = std::env::args().nth(2).unwrap().parse().unwrap();
            let capture = Capture::start(&root, None).unwrap();
            for _ in 0..seconds {
                std::thread::sleep(Duration::from_secs(1));
                assert!(!capture.failed(), "{:?}", capture.problems());
            }
            let recording = capture.stop().unwrap();
            // The virtual microphone is deliberately silent; only the sink hears the tone.
            assert!(
                recording.problems.iter().all(|s| s.contains("only silence for a minute")),
                "{:?}",
                recording.problems
            );
            assert!(recording.system.peak > 0.05 && !recording.mic.has_audio(), "{recording:?}");
            assert!(recording.duration >= Duration::from_secs(seconds - 1));
            println!(
                "{}",
                json!({"capture seconds":recording.duration.as_secs_f64(), "capture peak level":recording.system.peak})
            );
        }
        _ => panic!("run scripts/perf.sh"),
    }
}
