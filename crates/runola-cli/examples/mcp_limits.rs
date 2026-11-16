//! How the MCP server holds up against an assistant that sends too much: many slow calls at
//! once, one enormous line, a flood of cancellations. Prints one JSON object per scenario.
//!
//! ```sh
//! cargo build --release -p runola-cli --no-default-features --example mcp_limits
//! target/release/examples/mcp_limits calls --calls 300
//! target/release/examples/mcp_limits line --mb 64
//! target/release/examples/mcp_limits cancels --count 200000
//! ```
//!
//! The server runs in this process, over in-memory pipes, against a library in a temporary
//! folder. It never reaches a running Runola, the real settings or the real activity log.

use std::io::{BufRead, Read};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use runola_cli::mcp::{Env, serve_on};
use runola_core::assistants::{Access, AssistantsConfig};
use runola_core::config::Config;
use runola_core::store::Library;
use runola_core::stt::{Segment, Transcript};
use serde_json::{Value, json};

fn proc_status(key: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    status
        .lines()
        .find_map(|l| l.strip_prefix(key))
        .and_then(|rest| rest.trim().trim_end_matches(" kB").trim().parse().ok())
        .unwrap_or(0)
}

fn watch<T>(f: impl FnOnce() -> T) -> (T, usize, usize, f64) {
    let stop = Arc::new(AtomicBool::new(false));
    let (threads, rss) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let sampler = {
        let (stop, threads, rss) = (stop.clone(), threads.clone(), rss.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                threads.fetch_max(proc_status("Threads:") as usize, Ordering::Relaxed);
                rss.fetch_max(proc_status("VmRSS:") as usize, Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(1));
            }
        })
    };
    let started = Instant::now();
    let out = f();
    let wall = started.elapsed().as_secs_f64() * 1000.0;
    stop.store(true, Ordering::Relaxed);
    sampler.join().unwrap();
    (out, threads.load(Ordering::Relaxed), rss.load(Ordering::Relaxed), wall)
}

struct World {
    _tmp: tempfile::TempDir,
    config: Config,
    log: std::path::PathBuf,
}

fn world(meetings: usize) -> World {
    let tmp = tempfile::tempdir().unwrap();
    let library = Library::open(tmp.path().join("Runola")).unwrap();
    for i in 0..meetings {
        let at = format!("2026-11-{:02}T{:02}:{:02}:00[UTC]", 1 + i / 600, (i / 60) % 10 + 8, i % 60);
        let mut m = library.create(&format!("Sync {i}"), at.parse().unwrap()).unwrap();
        m.set_notes("- pricing and the roadmap").unwrap();
        let segments: Vec<Segment> = (0..400)
            .map(|n| Segment {
                speaker: format!("s{}", n % 3 + 1),
                start_ms: n * 6000,
                end_ms: n * 6000 + 5000,
                text: "We should ship the pilot on Friday once finance confirms the margin.".into(),
            })
            .collect();
        m.set_transcript(&Transcript { engine: "test".into(), segments }).unwrap();
    }
    let config = Config {
        library: Some(library.root().to_path_buf()),
        assistants: AssistantsConfig { enabled: true, access: [Access::Read].into_iter().collect(), max_age_days: 0 },
        ..Config::default()
    };
    let log = tmp.path().join("assistants.jsonl");
    World { _tmp: tmp, config, log }
}

fn serve(world: &World, input: impl BufRead) -> (Vec<Value>, Option<String>) {
    let out = Arc::new(Mutex::new(Vec::<u8>::new()));
    let config = world.config.clone();
    let env = Env { config: Box::new(move || Ok(config.clone())), log: Some(world.log.clone()), use_service: false };
    let outcome = serve_on(input, out.clone(), None, Arc::new(env));
    let bytes = out.lock().unwrap().clone();
    let replies = String::from_utf8_lossy(&bytes).lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    (replies, outcome.err().map(|e| format!("{e:#}")))
}

fn init() -> String {
    json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "bench", "version": "1"}}})
    .to_string()
        + "\n"
}

fn flag(args: &[String], name: &str, default: usize) -> usize {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map_or(default, |v| v.parse().unwrap())
}

/// Many search calls sent at once, as fast as the pipe takes them.
fn calls(args: &[String]) {
    let n = flag(args, "--calls", 300);
    let world = world(flag(args, "--meetings", 150));
    let mut input = init();
    for id in 1..=n {
        input.push_str(
            &(json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": {"name": "search_meetings", "arguments": {"query": "zebra"}}})
            .to_string()
                + "\n"),
        );
    }
    let ((replies, error), peak_threads, peak_rss, wall) = watch(|| serve(&world, std::io::Cursor::new(input)));
    let answered = replies.iter().filter(|r| r["id"].as_u64().is_some_and(|id| id >= 1)).count();
    let refused =
        replies.iter().filter(|r| r.get("error").is_some() && r["id"].as_u64().is_some_and(|i| i >= 1)).count();
    println!(
        "{}",
        json!({"scenario": "mcp", "name": format!("{n} search calls at once"), "calls": n, "answered": answered,
               "answered_with_error": refused, "peak_threads": peak_threads, "peak_rss_kb": peak_rss,
               "wall_ms": wall, "serve_error": error})
    );
}

/// One line of `mb` megabytes with no end, then the end of input.
fn line(args: &[String]) {
    let mb = flag(args, "--mb", 64);
    let world = world(1);
    struct Endless {
        left: usize,
        head: Vec<u8>,
    }
    impl Read for Endless {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if !self.head.is_empty() {
                let n = self.head.len().min(buf.len());
                buf[..n].copy_from_slice(&self.head[..n]);
                self.head.drain(..n);
                return Ok(n);
            }
            let n = self.left.min(buf.len());
            buf[..n].fill(b'a');
            self.left -= n;
            Ok(n)
        }
    }
    let before = proc_status("VmRSS:") as usize;
    let input = std::io::BufReader::new(Endless { left: mb << 20, head: init().into_bytes() });
    let ((replies, error), _, peak_rss, wall) = watch(|| serve(&world, input));
    println!(
        "{}",
        json!({"scenario": "mcp", "name": format!("one {mb} MB line"), "replies": replies.len(),
               "last_reply": replies.last().map(|r| r.to_string().chars().take(160).collect::<String>()),
               "peak_rss_over_start_mb": peak_rss.saturating_sub(before) as f64 / 1024.0, "wall_ms": wall,
               "serve_error": error})
    );
}

/// Cancellations for requests that were never made.
fn cancels(args: &[String]) {
    let count = flag(args, "--count", 200_000);
    let world = world(1);
    let mut input = init();
    for id in 0..count {
        input.push_str(
            &(json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
                "params": {"requestId": format!("never-sent-{id:032}")}})
            .to_string()
                + "\n"),
        );
    }
    input.push_str(&(json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}).to_string() + "\n"));
    let input_mb = input.len() as f64 / (1 << 20) as f64;
    let before = proc_status("VmRSS:") as usize;
    let ((replies, error), _, peak_rss, wall) = watch(|| serve(&world, std::io::Cursor::new(input)));
    println!(
        "{}",
        json!({"scenario": "mcp", "name": format!("{count} cancellations for unknown requests"),
               "ping_answered": replies.iter().any(|r| r["id"] == 1), "input_mb": input_mb,
               "peak_rss_over_start_mb": peak_rss.saturating_sub(before) as f64 / 1024.0, "wall_ms": wall,
               "serve_error": error})
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("calls") => calls(&args),
        Some("line") => line(&args),
        Some("cancels") => cancels(&args),
        _ => {
            eprintln!("usage: mcp_limits calls|line|cancels [options]");
            std::process::exit(2);
        }
    }
}
