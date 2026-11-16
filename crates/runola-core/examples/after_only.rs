//! Scenarios for what exists only after the changes, so they are apart from `backend_bench.rs`,
//! which builds at the baseline (866eb73) too:
//!
//! - `local-slots`: local-inference admission across processes. It starts `--procs` processes
//!   of itself, each starting `--jobs` jobs that hold the local slot for `--hold-ms`; each holder
//!   notes when it held it, and the most that overlapped is counted. The baseline has no slots.
//! - `fingerprint`: what fingerprinting a track for kept transcripts costs, and whether a
//!   same-size edit in its middle is seen. The baseline kept transcripts without checking the
//!   audio at all; the first and last megabyte only (an earlier version of this branch) is
//!   measured beside it for comparison.
//!
//! ```sh
//! cargo build --release -p runola-core --no-default-features --example after_only
//! target/release/examples/after_only local-slots --procs 3 --jobs 3 --hold-ms 150
//! target/release/examples/after_only fingerprint --mb 15
//! ```

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

fn emit(scenario: &str, name: &str, mut value: Value) {
    value["scenario"] = json!(scenario);
    value["name"] = json!(name);
    println!("{value}");
}

fn stats(samples_ms: &[f64]) -> Value {
    let mut sorted = samples_ms.to_vec();
    sorted.sort_by(f64::total_cmp);
    let at = |q: f64| sorted[((sorted.len() - 1) as f64 * q).round() as usize];
    json!({"n": sorted.len(), "median": at(0.5), "p10": at(0.1), "p90": at(0.9), "min": sorted[0],
           "max": sorted[sorted.len() - 1]})
}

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

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn num(args: &[String], name: &str, default: usize) -> usize {
    flag(args, name).map_or(default, |v| v.parse().unwrap())
}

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

/// What fingerprinting a track costs, and whether an edit in its middle (the same size) is
/// seen, now and by the first-and-last-megabyte hash it replaced. The track is bytes that don't
/// compress, like Opus; the page cache is hot.
fn fingerprint(args: &[String]) {
    let mb = num(args, "--mb", 15);
    let reps = num(args, "--reps", 15);
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("mic.ogg");
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut bytes: Vec<u8> = (0..mb << 20)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect();
    std::fs::write(&path, &bytes).unwrap();
    let whole = |path: &Path| runola_core::stt::fingerprint(path).unwrap();
    type Print<'a> = &'a dyn Fn(&Path) -> String;
    let ways: [(&str, Print<'_>); 2] =
        [("whole file, SHA-256", &whole), ("first and last MB only, FNV-1a (replaced)", &edges)];
    let mut rows = Vec::new();
    for (way, print) in ways {
        let samples = measure(2, reps, || print(&path));
        rows.push((way, stats(&samples), print(&path)));
    }
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    std::fs::write(&path, &bytes).unwrap();
    for ((way, mut row, before), (_, print)) in rows.into_iter().zip(ways) {
        row["mb"] = json!(mb);
        row["middle_edit_seen"] = json!(print(&path) != before);
        emit("fingerprint", &format!("{mb} MB track, {way}"), row);
    }
}

/// The fingerprint as 5543ea8 took it: the size, and a hash of the first and last megabyte.
fn edges(audio: &Path) -> String {
    use std::io::{Read, Seek, SeekFrom};
    const EDGE: u64 = 1 << 20;
    let mut file = std::fs::File::open(audio).unwrap();
    let size = file.metadata().unwrap().len();
    let mut buffer = Vec::new();
    (&mut file).take(EDGE).read_to_end(&mut buffer).unwrap();
    let mut hash = runola_core::fsx::fnv1a(&buffer);
    if size > EDGE {
        file.seek(SeekFrom::Start(size.saturating_sub(EDGE).max(EDGE))).unwrap();
        buffer.clear();
        file.read_to_end(&mut buffer).unwrap();
        hash = runola_core::fsx::fnv1a_more(hash, &buffer);
    }
    format!("{size}:{hash:016x}")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("local-slots") => local_slots(&args),
        Some("local-slots-worker") => local_slots_worker(&args),
        Some("fingerprint") => fingerprint(&args),
        _ => {
            eprintln!("usage: after_only local-slots [--procs 3] [--jobs 3] [--hold-ms 150] | fingerprint [--mb 15]");
            std::process::exit(2);
        }
    }
}
