//! Backend benchmarks and stress harness, with no window and no `runola` binary needed.
//!
//! Each scenario prints one JSON object per measurement on stdout. `scripts/bench-backend.sh`
//! runs every scenario in a fresh process, several times, and keeps the raw lines; see
//! `docs/benchmarks/README.md`.
//!
//! ```sh
//! cargo build --release -p runola-core --no-default-features --example backend_bench
//! target/release/examples/backend_bench library --root /some/disk/lib600 --meetings 600 --lines 600
//! target/release/examples/backend_bench save --threads 8 --ops 100 --bytes 90000
//! target/release/examples/backend_bench upload --mb 128
//! target/release/examples/backend_bench sse --mb 64
//! target/release/examples/backend_bench scheduler --jobs 6
//! ```
//!
//! Everything runs against temporary folders (under `$TMPDIR`) and servers on loopback that
//! play Soniox and the notes provider. Nothing reaches a real library, setting, key or service.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, Instant};

use runola_core::config::Config;
use runola_core::store::{Library, Meeting, Status, TrackStats};
use runola_core::stt::{Engine, Segment, Transcript};
use serde_json::{Value, json};

const WORDS: &[&str] = &[
    "we",
    "should",
    "ship",
    "the",
    "pilot",
    "on",
    "friday",
    "pricing",
    "is",
    "twelve",
    "dollars",
    "per",
    "seat",
    "hamburg",
    "needs",
    "saml",
    "before",
    "launch",
    "migration",
    "staging",
    "finance",
    "margin",
    "confirm",
    "thursday",
    "roadmap",
    "quarter",
    "customers",
    "onboarding",
    "support",
    "costs",
    "timeline",
    "agreed",
    "next",
    "week",
    "design",
    "review",
    "budget",
    "hiring",
    "engineer",
    "release",
    "bug",
    "incident",
    "checkout",
    "retro",
    "metrics",
    "growth",
];

/// The same deterministic generator as `runola-cli/examples/bench.rs`, so libraries match.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn sentence(&mut self, words: usize) -> String {
        let mut s: Vec<String> = (0..words).map(|_| WORDS[self.below(WORDS.len())].to_string()).collect();
        s[0] = s[0][..1].to_uppercase() + &s[0][1..];
        s.join(" ") + "."
    }
}

fn make_library(root: &Path, meetings: usize, lines: usize) -> Library {
    let library = Library::open(root).unwrap();
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let start: jiff::Timestamp = "2025-01-06T09:00:00Z".parse().unwrap();
    for i in 0..meetings {
        let at = start.checked_add(jiff::SignedDuration::from_hours(i as i64 * 15)).unwrap();
        let title =
            format!("{} {}", ["Weekly sync", "Pricing call", "1:1", "Design crit", "Standup", "Retro"][i % 6], i);
        let mut m = library.create(&title, at.to_zoned(jiff::tz::TimeZone::UTC)).unwrap();
        let notes: Vec<String> = (0..8).map(|_| format!("- {}", rng.sentence(6))).collect();
        m.set_notes(&notes.join("\n")).unwrap();
        let segments: Vec<Segment> = (0..lines)
            .map(|n| {
                let speaker = match rng.below(4) {
                    0 => "you".to_string(),
                    s => format!("s{s}"),
                };
                let start_ms = n as u64 * 6_000;
                let words = 8 + rng.below(14);
                Segment { speaker, start_ms, end_ms: start_ms + 5_000, text: rng.sentence(words) }
            })
            .collect();
        m.set_transcript(&Transcript { engine: "soniox:stt-async-v6".into(), segments }).unwrap();
        m.rename_speaker("s1", "Priya").unwrap();
        let enhanced: Vec<String> = (0..4)
            .map(|h| format!("## Topic {h}\n- **{}**\n- {}\n- {}", rng.sentence(5), rng.sentence(10), rng.sentence(9)))
            .collect();
        m.set_enhanced(&enhanced.join("\n\n"), "glm-5.3").unwrap();
        m.modify(|meta| meta.duration_ms = lines as u64 * 6_000).unwrap();
    }
    library
}

// MARK: Measuring

fn stats(samples_ms: &[f64]) -> Value {
    let mut sorted = samples_ms.to_vec();
    sorted.sort_by(f64::total_cmp);
    let at = |q: f64| sorted[((sorted.len() - 1) as f64 * q).round() as usize];
    json!({
        "n": sorted.len(),
        "median": at(0.5),
        "p10": at(0.1),
        "p90": at(0.9),
        "p99": at(0.99),
        "min": sorted[0],
        "max": sorted[sorted.len() - 1],
        "samples": samples_ms,
    })
}

/// Runs `f` `warmup` times unmeasured, then `reps` times measured; milliseconds each.
fn measure<T>(warmup: usize, reps: usize, mut f: impl FnMut() -> T) -> Vec<f64> {
    for _ in 0..warmup {
        std::hint::black_box(f());
    }
    (0..reps)
        .map(|_| {
            let started = Instant::now();
            std::hint::black_box(f());
            started.elapsed().as_secs_f64() * 1000.0
        })
        .collect()
}

fn emit(scenario: &str, name: &str, mut value: Value) {
    value["scenario"] = json!(scenario);
    value["name"] = json!(name);
    println!("{value}");
}

/// A line of `/proc/self/status`, in kilobytes or as a count.
fn proc_status(key: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    status
        .lines()
        .find_map(|l| l.strip_prefix(key))
        .and_then(|rest| rest.trim().trim_end_matches(" kB").trim().parse().ok())
        .unwrap_or(0)
}

/// Samples `/proc/self/status` every millisecond while alive, keeping the highest values.
struct Watch {
    stop: Arc<std::sync::atomic::AtomicBool>,
    peak_threads: Arc<AtomicUsize>,
    peak_rss_kb: Arc<AtomicUsize>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Watch {
    fn start() -> Watch {
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let peak_threads = Arc::new(AtomicUsize::new(0));
        let peak_rss_kb = Arc::new(AtomicUsize::new(0));
        let thread = {
            let (stop, threads, rss) = (stop.clone(), peak_threads.clone(), peak_rss_kb.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    threads.fetch_max(proc_status("Threads:") as usize, Ordering::Relaxed);
                    rss.fetch_max(proc_status("VmRSS:") as usize, Ordering::Relaxed);
                    std::thread::sleep(Duration::from_millis(1));
                }
            })
        };
        Watch { stop, peak_threads, peak_rss_kb, thread: Some(thread) }
    }

    fn finish(mut self) -> (usize, usize) {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take().unwrap().join().unwrap();
        (self.peak_threads.load(Ordering::Relaxed), self.peak_rss_kb.load(Ordering::Relaxed))
    }
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn num(args: &[String], name: &str, default: usize) -> usize {
    flag(args, name).map_or(default, |v| v.parse().unwrap())
}

// MARK: Scenarios

fn library(args: &[String]) {
    let meetings = num(args, "--meetings", 600);
    let lines = num(args, "--lines", 600);
    let reps = num(args, "--reps", 15);
    let root = PathBuf::from(flag(args, "--root").expect("--root <dir>: the library, made there if missing"));
    let marker = root.join(format!(".bench-{meetings}x{lines}"));
    if !marker.exists() {
        let _ = std::fs::remove_dir_all(&root);
        let made = Instant::now();
        make_library(&root, meetings, lines);
        std::fs::write(&marker, "").unwrap();
        eprintln!("made {meetings} meetings in {:.1}s", made.elapsed().as_secs_f64());
    }
    let library = Library::open(&root).unwrap();
    let all = library.meetings().unwrap();
    assert_eq!(all.len(), meetings, "the library at {} isn't the one asked for", root.display());
    let uid = all[all.len() / 2].uid();
    let fragment = all[all.len() / 2].meta.title.clone();
    let row = |name: &str, samples: Vec<f64>| emit("library", name, stats(&samples));
    row("list every meeting (Library::meetings)", measure(2, reps, || library.meetings().unwrap()));
    row("find by uid", measure(2, reps, || library.find(&uid).unwrap()));
    row("find by title fragment", measure(2, reps, || library.find(&fragment).unwrap()));
    row("find last", measure(2, reps, || library.find("last").unwrap()));
    row(
        "list then search, common word, 30 hits",
        measure(2, reps, || {
            let all = library.meetings().unwrap();
            runola_core::search::find_in_all(&all, "pricing", 30, 30).unwrap().len()
        }),
    );
    row(
        "list then search, word in none",
        measure(2, reps, || {
            let all = library.meetings().unwrap();
            runola_core::search::find_in_all(&all, "zebra", 30, 30).unwrap().len()
        }),
    );
    row(
        "search only, word in none (meetings in hand)",
        measure(2, reps, || runola_core::search::find_in_all(&all, "zebra", 30, 30).unwrap().len()),
    );
    row(
        "prefilter every meeting (might_contain zebra)",
        measure(2, reps, || all.iter().filter(|m| runola_core::search::might_contain(m, "zebra")).count()),
    );
    // Correctness alongside: a phrase, in no other meeting, whose second word is in bold.
    let probe = &all[0];
    let notes = probe.notes().unwrap();
    let marked = format!("{notes}\n- ship **Zanzibar** morning");
    probe.set_notes(&marked).unwrap();
    let found =
        !runola_core::search::find_in_all(std::slice::from_ref(probe), "ship zanzibar", 5, 5).unwrap().is_empty();
    probe.set_notes(&notes).unwrap();
    emit("library", "bold phrase found by search (correctness)", json!({"found": found}));
}

fn save(args: &[String]) {
    let threads = num(args, "--threads", 1);
    let ops = num(args, "--ops", 200);
    let bytes = num(args, "--bytes", 1000);
    let tmp = tempfile::tempdir().unwrap();
    let library = Library::open(tmp.path()).unwrap();
    let m = library.create("Planning", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
    let payloads: Vec<String> = (0..threads)
        .map(|i| {
            let line = format!("writer {i} says hello\n");
            line.repeat(bytes.div_ceil(line.len())).chars().take(bytes).collect()
        })
        .collect();
    let failures = AtomicUsize::new(0);
    let latencies = Mutex::new(Vec::with_capacity(threads * ops));
    let gate = Barrier::new(threads);
    let started = Instant::now();
    let mut first_error = Mutex::new(None::<String>);
    std::thread::scope(|scope| {
        for payload in &payloads {
            let (m, gate, failures, latencies, first_error) = (&m, &gate, &failures, &latencies, &first_error);
            scope.spawn(move || {
                let mut mine = Vec::with_capacity(ops);
                gate.wait();
                for _ in 0..ops {
                    let at = Instant::now();
                    if let Err(e) = m.set_notes(payload) {
                        failures.fetch_add(1, Ordering::Relaxed);
                        first_error.lock().unwrap().get_or_insert(format!("{e:#}"));
                    }
                    mine.push(at.elapsed().as_secs_f64() * 1000.0);
                }
                latencies.lock().unwrap().extend(mine);
            });
        }
    });
    let wall = started.elapsed().as_secs_f64();
    let on_disk = m.notes().unwrap_or_default();
    let intact = payloads.contains(&on_disk);
    let leftovers = std::fs::read_dir(m.dir()).unwrap().filter_map(|e| e.ok()).filter(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        name != "meeting.json" && name != "notes.md"
    });
    let mut value = stats(&latencies.into_inner().unwrap());
    value["samples"] = json!(null);
    value["threads"] = json!(threads);
    value["ops_per_thread"] = json!(ops);
    value["bytes"] = json!(bytes);
    value["failures"] = json!(failures.load(Ordering::Relaxed));
    value["first_error"] = json!(first_error.get_mut().unwrap().clone());
    value["ops_per_second"] = json!((threads * ops) as f64 / wall);
    value["final_file_is_one_whole_payload"] = json!(intact);
    value["files_left_behind"] = json!(leftovers.count());
    emit("save", &format!("set_notes {threads}x{ops} of {bytes} B"), value);
}

/// A loopback server playing Soniox: drains uploads without keeping them, and counts how many
/// transcriptions are under way at once (from creation to deletion).
struct FakeSoniox {
    base: String,
    active: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
    uploaded: Arc<AtomicUsize>,
}

fn fake_soniox(processing: Duration) -> FakeSoniox {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", server.server_addr());
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let uploaded = Arc::new(AtomicUsize::new(0));
    let next = Arc::new(AtomicUsize::new(0));
    let started: Arc<Mutex<std::collections::HashMap<String, Instant>>> = Arc::default();
    let server = Arc::new(server);
    for _ in 0..16 {
        let (server, active, peak, uploaded, next, started) =
            (server.clone(), active.clone(), peak.clone(), uploaded.clone(), next.clone(), started.clone());
        std::thread::spawn(move || {
            for mut request in server.incoming_requests() {
                let mut sink = [0u8; 64 * 1024];
                let mut body = Vec::new();
                let mut total = 0;
                let reader = request.as_reader();
                loop {
                    match reader.read(&mut sink) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            total += n;
                            if body.len() < 4096 {
                                body.extend_from_slice(&sink[..n.min(4096)]);
                            }
                        }
                    }
                }
                let line = format!("{} {}", request.method(), request.url());
                let (code, reply) = if line == "POST /v1/files" {
                    uploaded.fetch_add(total, Ordering::Relaxed);
                    (201, json!({"id": format!("f{}", next.fetch_add(1, Ordering::Relaxed))}))
                } else if line == "POST /v1/transcriptions" {
                    let id = format!("t{}", next.fetch_add(1, Ordering::Relaxed));
                    let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(now, Ordering::SeqCst);
                    started.lock().unwrap().insert(id.clone(), Instant::now());
                    (201, json!({"id": id, "status": "queued"}))
                } else if let Some(id) = line.strip_prefix("GET /v1/transcriptions/") {
                    if let Some(id) = id.strip_suffix("/transcript") {
                        let _ = id;
                        (
                            200,
                            json!({"text": "Ship it.", "tokens": [
                                {"text": "Ship", "start_ms": 100, "end_ms": 300, "speaker": "1"},
                                {"text": " it.", "start_ms": 310, "end_ms": 500, "speaker": "1"}]}),
                        )
                    } else {
                        let done = started.lock().unwrap().get(id).is_none_or(|at| at.elapsed() >= processing);
                        (200, json!({"id": id, "status": if done { "completed" } else { "processing" }}))
                    }
                } else if let Some(id) = line.strip_prefix("DELETE /v1/transcriptions/") {
                    if started.lock().unwrap().remove(id).is_some() {
                        active.fetch_sub(1, Ordering::SeqCst);
                    }
                    (204, json!(null))
                } else if line.starts_with("DELETE ") {
                    (204, json!(null))
                } else if line == "POST /v1/chat/completions" {
                    (200, json!({"choices": [{"message": {"content": "## Notes\n- ship it"}}]}))
                } else {
                    (404, json!({"message": line}))
                };
                let text = if code == 204 { String::new() } else { reply.to_string() };
                let _ = request.respond(tiny_http::Response::from_string(text).with_status_code(code));
            }
        });
    }
    FakeSoniox { base, active, peak, uploaded }
}

fn upload(args: &[String]) {
    let mb = num(args, "--mb", 128);
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("system.ogg");
    {
        let mut file = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
        let mut rng = Rng(42);
        let mut block = vec![0u8; 1 << 20];
        file.write_all(b"OggS").unwrap();
        for _ in 0..mb {
            for chunk in block.chunks_mut(8) {
                chunk.copy_from_slice(&rng.next().to_le_bytes()[..chunk.len()]);
            }
            file.write_all(&block).unwrap();
        }
    }
    let fake = fake_soniox(Duration::ZERO);
    let engine = runola_core::stt::soniox::Soniox::new("bench-key")
        .base_url(&fake.base)
        .poll_every(Duration::from_millis(5))
        .first_wait(Duration::ZERO);
    let before_kb = proc_status("VmRSS:");
    let watch = Watch::start();
    let started = Instant::now();
    let outcome = engine.transcribe_track(&path, false);
    let wall = started.elapsed().as_secs_f64() * 1000.0;
    let (_, peak_kb) = watch.finish();
    emit(
        "upload",
        &format!("soniox transcribe_track, {mb} MB track"),
        json!({
            "ok": outcome.is_ok(),
            "error": outcome.err().map(|e| format!("{e:#}")),
            "wall_ms": wall,
            "rss_before_kb": before_kb,
            "peak_rss_kb": peak_kb,
            "peak_rss_over_start_mb": (peak_kb.saturating_sub(before_kb as usize)) as f64 / 1024.0,
            "vm_hwm_kb": proc_status("VmHWM:"),
            "server_received_mb": fake.uploaded.load(Ordering::Relaxed) as f64 / (1 << 20) as f64,
            "track_mb": mb,
        }),
    );
}

fn meeting_with_transcript(library: &Library, title: &str, minute: u32) -> Meeting {
    let mut m = library.create(title, format!("2026-11-10T09:{minute:02}:00[UTC]").parse().unwrap()).unwrap();
    let said = Segment { speaker: "s1".into(), start_ms: 0, end_ms: 900, text: "Ship it on Friday.".into() };
    m.set_transcript(&Transcript { engine: "test".into(), segments: vec![said] }).unwrap();
    m
}

fn sse(args: &[String]) {
    let mb = num(args, "--mb", 64);
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", server.server_addr());
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let _ = request.as_reader().read_to_end(&mut Vec::new());
            // One event line far longer than any answer, then the end. Made as it is sent, so
            // the server itself holds none of it.
            let body = std::io::Read::chain(
                std::io::Read::chain(&b"data: "[..], std::io::Read::take(std::io::repeat(b'x'), (mb << 20) as u64)),
                &b"\n\ndata: [DONE]\n\n"[..],
            );
            let response = tiny_http::Response::new(
                tiny_http::StatusCode(200),
                vec![tiny_http::Header::from_bytes("Content-Type", "text/event-stream").unwrap()],
                body,
                None,
                None,
            );
            let _ = request.respond(response);
        }
    });
    let tmp = tempfile::tempdir().unwrap();
    let library = Library::open(tmp.path()).unwrap();
    let m = meeting_with_transcript(&library, "Planning", 0);
    let writer = runola_core::notes::Writer::new(base, "", "bench");
    let before_kb = proc_status("VmRSS:");
    let watch = Watch::start();
    let started = Instant::now();
    let outcome = writer.enhance(&m);
    let wall = started.elapsed().as_secs_f64() * 1000.0;
    let (peak_threads, peak_kb) = watch.finish();
    std::thread::sleep(Duration::from_millis(100));
    emit(
        "sse",
        &format!("notes stream with one {mb} MB event line"),
        json!({
            "ok": outcome.is_ok(),
            "error": outcome.err().map(|e| format!("{e:#}").chars().take(160).collect::<String>()),
            "wall_ms": wall,
            "peak_rss_over_start_mb": (peak_kb.saturating_sub(before_kb as usize)) as f64 / 1024.0,
            "peak_threads": peak_threads,
            "threads_after": proc_status("Threads:"),
        }),
    );
}

fn scheduler(args: &[String]) {
    let jobs = num(args, "--jobs", 6);
    let procs = num(args, "--procs", 1);
    let processing_ms = num(args, "--processing-ms", 400);
    let fake = fake_soniox(Duration::from_millis(processing_ms as u64));
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Runola");
    let library = Library::open(&root).unwrap();
    for i in 0..jobs * procs {
        recorded(&library, i);
    }
    let started = Instant::now();
    let failures = if procs == 1 {
        run_write_ups(&root, &fake.base, (0..jobs).collect())
    } else {
        // Several processes at once, as the window, the command line and an assistant would be.
        let exe = std::env::current_exe().unwrap();
        let children: Vec<_> = (0..procs)
            .map(|p| {
                std::process::Command::new(&exe)
                    .args(["scheduler-worker", "--root"])
                    .arg(&root)
                    .args(["--base", &fake.base, "--from", &(p * jobs).to_string(), "--jobs", &jobs.to_string()])
                    .stdout(std::process::Stdio::piped())
                    .spawn()
                    .unwrap()
            })
            .collect();
        children
            .into_iter()
            .map(|c| {
                let out = c.wait_with_output().unwrap();
                String::from_utf8_lossy(&out.stdout).trim().parse::<usize>().unwrap_or(jobs)
            })
            .sum()
    };
    let wall = started.elapsed().as_secs_f64() * 1000.0;
    emit(
        "scheduler",
        &format!("{procs} process(es) x {jobs} cloud write-ups started at once"),
        json!({
            "jobs": jobs * procs,
            "processes": procs,
            "failures": failures,
            "peak_concurrent_transcriptions": fake.peak.load(Ordering::SeqCst),
            "still_active": fake.active.load(Ordering::SeqCst),
            "wall_ms": wall,
            "processing_ms_each": processing_ms,
        }),
    );
}

fn scheduler_worker(args: &[String]) {
    let root = PathBuf::from(flag(args, "--root").unwrap());
    let base = flag(args, "--base").unwrap();
    let from = num(args, "--from", 0);
    let jobs = num(args, "--jobs", 1);
    println!("{}", run_write_ups(&root, &base, (from..from + jobs).collect()));
}

/// A meeting recorded with sound on both tracks, ready to be written up.
fn recorded(library: &Library, i: usize) -> Meeting {
    let at = format!("2026-11-10T{:02}:{:02}:00[UTC]", 8 + i / 60, i % 60);
    let mut m = library.create(&format!("Job {i}"), at.parse().unwrap()).unwrap();
    for name in [runola_core::store::MIC_TRACK, runola_core::store::SYSTEM_TRACK] {
        let file = std::fs::File::create(m.dir().join(name)).unwrap();
        let mut writer = runola_core::audio::OggOpusWriter::new(file, 32_000).unwrap();
        writer.push(&(0..48_000).map(|n| (n as f32 * 0.05).sin() * 0.4).collect::<Vec<_>>()).unwrap();
        writer.finish().unwrap();
    }
    (m.meta.mic, m.meta.system, m.meta.status) = (TrackStats { peak: 0.4 }, TrackStats { peak: 0.4 }, Status::Recorded);
    m.save().unwrap();
    m
}

fn run_write_ups(root: &Path, base: &str, which: Vec<usize>) -> usize {
    let mut config = Config::default();
    config.stt.soniox.api_key = "bench-key".into();
    config.stt.soniox.base_url = base.into();
    config.notes.api_key = "bench-key".into();
    config.notes.base_url = base.into();
    config.notes.provider = Some(runola_core::config::NotesProvider::Endpoint);
    let library = Library::open(root).unwrap();
    let failures = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for i in which {
            let (library, config, failures) = (&library, &config, &failures);
            scope.spawn(move || {
                let mut m = library.find(&format!("Job {i}")).unwrap();
                if let Err(e) = runola_core::pipeline::write_up(config, &mut m, &mut |_| {}) {
                    eprintln!("job {i}: {e:#}");
                    failures.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
    });
    failures.load(Ordering::Relaxed)
}

/// Local-inference admission across processes: each holder notes when it held the slot, and
/// the most that overlapped is counted. Only after the change: the baseline had no slot.
fn local_slots(args: &[String]) {
    let procs = num(args, "--procs", 3);
    let jobs = num(args, "--jobs", 3);
    let hold_ms = num(args, "--hold-ms", 150);
    let tmp = tempfile::tempdir().unwrap();
    let log = tmp.path().join("held.log");
    let exe = std::env::current_exe().unwrap();
    let started = Instant::now();
    let children: Vec<_> = (0..procs)
        .map(|_| {
            std::process::Command::new(&exe)
                .args(["local-slots-worker", "--log"])
                .arg(&log)
                .args(["--jobs", &jobs.to_string(), "--hold-ms", &hold_ms.to_string()])
                .spawn()
                .unwrap()
        })
        .collect();
    for mut child in children {
        assert!(child.wait().unwrap().success());
    }
    let wall = started.elapsed().as_secs_f64() * 1000.0;
    let mut events: Vec<(u128, i32)> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(|l| {
            let (kind, at) = l.split_once(' ').unwrap();
            (at.parse().unwrap(), if kind == "start" { 1 } else { -1 })
        })
        .collect();
    // Ends sort before starts at the same instant: touching is not overlapping.
    events.sort();
    let (mut now, mut most) = (0, 0);
    for (_, change) in &events {
        now += change;
        most = most.max(now);
    }
    emit(
        "scheduler",
        &format!("{procs} processes x {jobs} local jobs holding the slot {hold_ms} ms"),
        json!({"jobs": procs * jobs, "processes": procs, "peak_concurrent_local_jobs": most,
               "holds_recorded": events.len() / 2, "wall_ms": wall,
               "serial_minimum_ms": (procs * jobs * hold_ms) as f64}),
    );
}

fn local_slots_worker(args: &[String]) {
    let log = PathBuf::from(flag(args, "--log").unwrap());
    let jobs = num(args, "--jobs", 3);
    let hold = Duration::from_millis(num(args, "--hold-ms", 150) as u64);
    let note = |kind: &str| {
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&log).unwrap();
        file.write_all(format!("{kind} {at}\n").as_bytes()).unwrap();
    };
    std::thread::scope(|scope| {
        for _ in 0..jobs {
            scope.spawn(|| {
                let cancel = runola_core::jobs::Cancel::never();
                let _slot = runola_core::jobs::admit(runola_core::jobs::Kind::Local, &cancel).unwrap();
                note("start");
                std::thread::sleep(hold);
                note("end");
            });
        }
    });
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("library") => library(&args),
        Some("save") => save(&args),
        Some("upload") => upload(&args),
        Some("sse") => sse(&args),
        Some("scheduler") => scheduler(&args),
        Some("scheduler-worker") => scheduler_worker(&args),
        Some("local-slots") => local_slots(&args),
        Some("local-slots-worker") => local_slots_worker(&args),
        _ => {
            eprintln!("usage: backend_bench library|save|upload|sse|scheduler|local-slots [options]");
            std::process::exit(2);
        }
    }
}
