//! Local-inference admission across processes: `local-slots` starts `--procs` processes of
//! itself, each starting `--jobs` jobs that hold the local slot for `--hold-ms`; each holder
//! notes when it held it, and the most that overlapped is counted. Only after the changes: the
//! baseline (866eb73) has no slots, so this is apart from `backend_bench.rs`, which builds there.
//!
//! ```sh
//! cargo build --release -p runola-core --no-default-features --example local_slots
//! target/release/examples/local_slots local-slots --procs 3 --jobs 3 --hold-ms 150
//! ```

use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

fn emit(scenario: &str, name: &str, mut value: Value) {
    value["scenario"] = json!(scenario);
    value["name"] = json!(name);
    println!("{value}");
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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("local-slots") => local_slots(&args),
        Some("local-slots-worker") => local_slots_worker(&args),
        _ => {
            eprintln!("usage: local_slots local-slots [--procs 3] [--jobs 3] [--hold-ms 150]");
            std::process::exit(2);
        }
    }
}
