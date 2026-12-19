//! A real offscreen window and a generated library. `scripts/perf.sh` drives one case per process.

use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use rune::{AppSpec, FrameGate, FrameObservation, FrameStage, StageBoundary, TextEdit, Tx, Waker};
use runola_core::config::{Config, SttEngine};
use runola_core::store::Library;
use serde_json::json;

use crate::app::{App, Playback, Stage, View};
use crate::{engine::Engine, palette, ui};

fn sandbox() {
    let root = std::env::current_dir().unwrap();
    assert!(root.join(".runola-perf").is_file());
    assert_eq!(std::env::var("RUNOLA_KEYRING").unwrap(), "off");
    for (key, folder) in [("HOME", "home"), ("XDG_CONFIG_HOME", "config"), ("XDG_RUNTIME_DIR", "run")] {
        assert_eq!(std::env::var_os(key).unwrap(), root.join(folder));
    }
    let library = std::env::var_os("RUNOLA_LIBRARY").unwrap();
    assert_eq!(Path::new(&library).canonicalize().unwrap().parent(), Some(root.as_path()));
}

#[test]
#[ignore = "needs the imported track from scripts/perf.sh"]
fn write_up() {
    sandbox();
    let mut config = Config::default();
    config.stt.engine = SttEngine::Soniox;
    config.stt.soniox.api_key = "s".into();
    config.stt.soniox.base_url = super::services();
    config.notes.api_key = "n".into();
    config.notes.base_url = config.stt.soniox.base_url.clone();
    let mut meeting = Library::open("import").unwrap().find("last").unwrap();
    assert!(meeting.transcript().unwrap().is_none());
    let start = Instant::now();
    runola_core::pipeline::write_up(&config, &mut meeting, &mut |_| {}).unwrap();
    let ms = start.elapsed().as_secs_f64() * 1000.;
    assert_eq!(meeting.transcript().unwrap().unwrap().segments.len(), 2);
    assert!(meeting.enhanced().unwrap().unwrap().contains("**Ship Friday**"));
    println!("perf {}", json!({"write-up ms":ms}));
}

fn mode() -> &'static str {
    static MODE: OnceLock<String> = OnceLock::new();
    MODE.get_or_init(|| std::env::var("RUNOLA_PERF").unwrap())
}

/// Take these counters outside the frame run: inspecting all the text changes the cache state.
#[test]
#[ignore = "needs the generated library from scripts/perf.sh"]
fn attribution() {
    use runola_core::overview::Show;
    sandbox();
    let mut s = open();
    let median = |f: &dyn Fn() -> usize| {
        let mut times = [0.; 11];
        for t in &mut times {
            let start = Instant::now();
            std::hint::black_box(f());
            *t = start.elapsed().as_secs_f64() * 1000.;
        }
        times[2..].sort_by(f64::total_cmp);
        times[6]
    };
    let all = s.overview.items(Show::All, false);
    assert!(s.lingering.is_empty() && all.len() == 1800);
    let shown = median(&|| s.shown_items(Show::Open, s.overview.items(Show::All, false)).len());
    let lingers = median(&|| all.iter().filter(|at| s.lingers(**at)).count());
    filter_for_memory_sample(&mut s, "pilot");
    assert!(!s.hits.is_empty());
    let said: usize = s.meetings.iter().flat_map(|m| &m.said).map(|v| v.text.len()).sum();
    let turns: usize = s.meetings.iter().flat_map(|m| &m.transcript).map(|v| v.text.len()).sum();
    println!(
        "perf {}",
        json!({
            "items filter and sort ms":shown, "items check lingering once each ms":lingers,
            "pilot meetings loaded":s.meetings.iter().filter(|m| m.loaded).count(),
            "pilot source text MiB":said as f64 / 1048576., "pilot turn text MiB":turns as f64 / 1048576.,
        })
    );
}

fn open() -> App {
    let start = Instant::now();
    let wake: Waker = if matches!(mode(), "memory" | "items") {
        let test_thread = std::thread::current();
        Arc::new(move || test_thread.unpark())
    } else {
        Arc::new(|| {})
    };
    let engine = Engine::open(wake).unwrap();
    let meetings = engine.meetings().unwrap();
    let mut s = App { meetings, engine: Some(engine), ..App::default() };
    println!("open {} {}", s.meetings.len(), start.elapsed().as_secs_f64() * 1000.);
    match mode() {
        "start" => s.indexer = Some(crate::overview::Indexer::start(Arc::new(|| {}))),
        "recording" => {
            let meetings = std::mem::take(&mut s.meetings);
            s.engine = None;
            crate::scene_during(&mut s);
            s.meetings.retain(|m| m.id == "roadmap");
            assert_eq!(s.meetings.len(), 1);
            s.meetings.extend(meetings.into_iter().skip(1));
        }
        "meeting" | "transcript wheel" | "playback" => {
            let id = s.meetings[0].id.clone();
            s.select(&id);
            let m = s.open().unwrap();
            assert!(s.transcript_visible && m.seconds == 7200 && m.stage == Stage::Done && m.said.len() == 1200);
            if mode() == "playback" {
                s.engine = None;
                s.playback = Some(Playback { id, position: 760., playing: true });
            }
        }
        "people" | "items" => {
            s.overview =
                runola_core::overview::Overview::scan(s.engine.as_ref().unwrap().library_root(), None).unwrap();
            assert_eq!(s.overview.entries.len(), 600);
            s.people = s.overview.people();
            s.indexed = true;
            s.experimental =
                runola_core::config::Experimental { action_items: true, people: true, ..Default::default() };
            assert!(!s.people.is_empty() && s.overview.open_count().0 > 0);
            s.show_view(if mode() == "people" { View::People } else { View::ActionItems });
        }
        "settings" | "cycles" => s.engine = None,
        "home" | "sidebar wheel" | "filter" | "palette" | "memory" => {}
        _ => panic!("unknown case"),
    }
    s
}

const WORDS: [&str; 20] = [
    "pilot", "pricing", "saml", "confirm", "design", "dollars", "zebra", "staging", "finance", "agreed", "next",
    "budget", "hiring", "timeline", "launch", "customer", "hamburg", "growth", "review", "margin",
];

/// Memory samples count completed searches; the timed typing scenarios let the worker run freely.
fn filter_for_memory_sample(s: &mut App, word: &str) {
    s.filter = TextEdit::new(word);
    let until = Instant::now() + Duration::from_secs(5);
    while !s.refilter() && !s.filter_current() {
        assert!(!s.filter_failed(), "search worker failed for {word}");
        let remaining = until.saturating_duration_since(Instant::now());
        assert!(!remaining.is_zero(), "search worker did not finish {word}");
        std::thread::park_timeout(remaining);
    }
}

fn poll(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let frame = (clock * 60.).round() as usize;
    let started = Instant::now();
    let mut changed = false;
    match mode() {
        "start" if frame == 0 => {
            tx.capture_frame_rect([10., 10., 1., 1.], |_: &mut App, pixels, _| {
                assert!(!pixels.unwrap().rgba.is_empty());
                println!("pixels");
            });
        }
        "settings" if s.settings.is_none() => {
            ui::actions::open_settings(s, tx);
            changed = true;
        }
        "memory" if (30..50).contains(&frame) => {
            s.select(&s.meetings[frame - 30].id.clone());
            assert!(s.open().unwrap().loaded);
            changed = true;
        }
        "memory" if (80..100).contains(&frame) => {
            let word = WORDS[frame - 80];
            filter_for_memory_sample(s, word);
            assert_eq!(s.hits.is_empty(), word == "zebra");
            changed = true;
        }
        "memory" if frame == 100 => {
            s.filter.clear();
            changed = true;
        }
        "cycles" if (30..430).contains(&frame) => match (frame - 30) % 20 {
            0 => ui::actions::open_settings(s, tx),
            5 => ui::actions::close_settings(s, tx),
            10 => palette::open(s, tx),
            15 => palette::close(s, tx),
            _ => {}
        },
        _ => {}
    }
    let update = crate::poll(s, clock, tx);
    POLL_MS.set(POLL_MS.get() + started.elapsed().as_secs_f64() * 1000.);
    match mode() {
        "cycles" if (30..430).contains(&frame) => {
            let phase = (frame - 30) % 20;
            assert_eq!(s.settings.is_some(), phase < 5);
            assert_eq!(s.palette.is_some(), (10..15).contains(&phase));
        }
        "start" if frame == 59 => assert_eq!(s.overview.entries.len(), s.meetings.len()),
        "playback" if frame == 130 => assert!(s.playhead() > 762.),
        "recording" if clock >= 59.99 => {
            assert!(s.live.is_some() && update);
            println!("recorded");
        }
        "filter" | "palette" if clock > 1.24 => {
            if let Some(p) = &s.palette {
                assert!(p.query.text == "pilot" && !p.found.is_empty());
            } else {
                assert!(s.filter.text == "pilot" && !s.hits.is_empty());
            }
            println!("searched");
        }
        "transcript wheel" | "sidebar wheel" if frame == 136 => {
            tx.read_elements(|s: &mut App, els, _| {
                let moved = els.iter().filter_map(|e| e.key.as_ref()).any(|key| {
                    if mode() == "transcript wheel" {
                        key.strip_prefix("turn-").and_then(|n| n.parse::<usize>().ok()).is_some_and(|n| n > 35)
                    } else {
                        s.meetings[35..].iter().any(|m| m.id == *key)
                    }
                });
                assert!(moved, "wheel never reached a later row");
                println!("scrolled");
            });
        }
        _ => {}
    }
    // Static pages would otherwise reuse a committed tree. Measure an actual rebuild separately from idle.
    changed || update || matches!(mode(), "home" | "meeting" | "settings" | "people" | "items" | "cycles")
}

thread_local! {
    static POLL_MS: std::cell::Cell<f64> = const { std::cell::Cell::new(0.) };
}

fn memory(label: &str) {
    let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap();
    let kib = |field: &str| {
        rollup
            .lines()
            .find_map(|l| l.strip_prefix(field))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    let mut snapshot =
        json!({"RSS":kib("Rss:"), "PSS":kib("Pss:"), "PSS anon":kib("Pss_Anon:"), "PSS file":kib("Pss_File:")});
    #[cfg(target_env = "gnu")]
    {
        // glibc's struct mallinfo2 consists of ten size_t fields (malloc.h).
        #[repr(C)]
        struct Info([usize; 10]);
        unsafe extern "C" {
            fn mallinfo2() -> Info;
        }
        // SAFETY: no arguments or borrowed memory; glibc takes its arena locks.
        let Info(fields) = unsafe { mallinfo2() };
        snapshot["malloc KiB"] = json!((fields[7] + fields[4]) / 1024);
    }
    println!("memory {label} {snapshot}");
}

fn checkpoint(frame: usize) {
    match (mode(), frame) {
        ("start", 0) => memory("first"),
        ("start", 59) => memory("idle"),
        ("memory" | "cycles", 29) => memory("before"),
        ("memory", 79) => memory("opened20"),
        ("memory", 129) => memory("searched20"),
        ("cycles", 229) => memory("closed10"),
        ("cycles", 459) => memory("closed20"),
        ("recording", 10) => memory("1s"),
        ("recording", 300) => memory("30s"),
        ("recording", 600) => memory("60s"),
        _ => {}
    }
}

#[test]
#[ignore = "scripts/perf.sh supplies a sandbox and checks every frame"]
fn window() {
    sandbox();
    crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
    let spec = AppSpec {
        fonts: ui::theme::FONTS,
        families: ui::theme::FAMILIES,
        poll: Some(poll),
        on_key: Some(ui::actions::on_key),
        ..AppSpec::new("Runola", (1240., 820.), open, ui::view)
    };
    let args: Vec<String> = serde_json::from_str(&std::env::var("RUNOLA_PERF_ARGS").unwrap()).unwrap();
    assert_eq!(args[0], "--frames");
    assert!(!args.iter().any(|s| s == "--native"));
    let mut stack = Vec::<(FrameStage, Instant)>::with_capacity(16);
    let mut stages = [0.; 4];
    let mut frame = 0;
    rune::App::new(spec)
        .args(args)
        .on_frame_observation_when(FrameGate::new(true), move |event| match event {
            FrameObservation::Stage(e) if e.seq().is_some() => {
                let slot = match e.stage() {
                    FrameStage::View => 0,
                    FrameStage::Layout => 1,
                    FrameStage::Paint => 2,
                    FrameStage::Text => 3,
                    _ => return,
                };
                if e.boundary() == StageBoundary::Begin {
                    stack.push((e.stage(), e.at()));
                } else {
                    let (stage, start) = stack.pop().unwrap();
                    assert_eq!(stage, e.stage());
                    stages[slot] += (e.at() - start).as_secs_f64() * 1000.;
                }
            }
            FrameObservation::Encoded(e) => {
                assert!(stack.is_empty());
                let [view, layout, paint, text] = stages;
                let (update, encode) = (e.update_ms().unwrap(), e.encode_ms().unwrap());
                let poll = POLL_MS.replace(0.);
                println!("frame {update} {encode} {view} {layout} {paint} {text} {poll}");
                checkpoint(frame);
                stages = [0.; 4];
                frame += 1;
            }
            FrameObservation::Interrupted => panic!("nested frame"),
            _ => {}
        })
        .try_run()
        .unwrap();
}
