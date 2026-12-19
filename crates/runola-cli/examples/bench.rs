//! Benchmarks the library, the command line and the MCP server against a made-up library large
//! enough to show where time goes: by default 600 meetings, each an hour long.
//!
//! ```sh
//! cargo build --release -p runola -p runola-cli
//! cargo run --release -p runola-cli --example bench -- --meetings 600 --json out.json
//! ```
//!
//! Everything happens in a temporary folder: its own library, settings and runtime folder.
//! Nothing touches your meetings or settings, and nothing reaches a running Runola.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use runola_core::api;
use runola_core::store::Library;
use runola_core::stt::{Segment, Transcript};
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

/// A tiny deterministic generator, so every run benchmarks the same library.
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
        let mut s: Vec<&str> = (0..words).map(|_| WORDS[self.below(WORDS.len())]).collect();
        let first = s[0].to_string();
        let capital = first[..1].to_uppercase() + &first[1..];
        s[0] = Box::leak(capital.into_boxed_str());
        s.join(" ") + "."
    }
}

fn make_library(root: &Path, meetings: usize, lines: usize, long_last: bool) -> Library {
    let library = Library::open(root).unwrap();
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let start: jiff::Timestamp = "2025-01-06T09:00:00Z".parse().unwrap();
    for i in 0..meetings {
        let lines = if long_last && i + 1 == meetings { 1200 } else { lines };
        let at = start.checked_add(jiff::SignedDuration::from_hours(i as i64 * 15)).unwrap();
        let title =
            format!("{} {}", ["Weekly sync", "Pricing call", "1:1", "Design crit", "Standup", "Retro"][i % 6], i);
        let mut m = library.create(&title, at.to_zoned_datetime(jiff::tz::TimeZone::UTC)).unwrap();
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
        let items =
            format!("## Action items\n- Priya: {}\n- Me: {}\n- {}", rng.sentence(7), rng.sentence(6), rng.sentence(8));
        m.set_enhanced(&format!("{}\n\n{items}", enhanced.join("\n\n")), "glm-5.3").unwrap();
        m.modify(|meta| meta.duration_ms = lines as u64 * 6_000).unwrap();
    }
    library
}

/// Runs `f` a few times and reports the median.
fn time<T>(runs: usize, mut f: impl FnMut() -> T) -> Duration {
    let mut all: Vec<Duration> = (0..runs)
        .map(|_| {
            let started = Instant::now();
            std::hint::black_box(f());
            started.elapsed()
        })
        .collect();
    all.sort();
    all[all.len() / 2]
}

struct Report {
    rows: Vec<(String, String, f64)>,
}

impl Report {
    fn add(&mut self, group: &str, name: &str, took: Duration) {
        let ms = took.as_secs_f64() * 1000.0;
        println!("{group:<10} {name:<44} {ms:>10.2} ms");
        self.rows.push((group.into(), name.into(), ms));
    }
}

struct Sandbox {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl Sandbox {
    fn env(&self, command: &mut Command) {
        let r = &self.root;
        command
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", r.join("home"))
            .env("XDG_CONFIG_HOME", r.join("config"))
            .env("XDG_STATE_HOME", r.join("state"))
            .env("XDG_DATA_HOME", r.join("data"))
            .env("XDG_CACHE_HOME", r.join("cache"))
            .env("TMPDIR", r)
            .env("RUNOLA_KEYRING", "off")
            .env("XDG_RUNTIME_DIR", r.join("run"))
            .env("RUNOLA_LIBRARY", r.join("library"));
    }
}

fn run(bin: &Path, sandbox: &Sandbox, args: &[&str]) -> Duration {
    time(7, || {
        let mut command = Command::new(bin);
        sandbox.env(&mut command);
        let out = command.args(args).stdout(Stdio::null()).stderr(Stdio::piped()).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    })
}

/// One MCP session: requests answered one at a time, each timed from send to reply.
struct Session {
    child: std::process::Child,
    out: BufReader<std::process::ChildStdout>,
    id: u64,
}

impl Session {
    fn start(bin: &Path, sandbox: &Sandbox) -> Session {
        let mut command = Command::new(bin);
        sandbox.env(&mut command);
        let mut child =
            command.arg("mcp").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        Session { child, out, id: 0 }
    }

    fn ask(&mut self, method: &str, params: Value) -> (Duration, Value) {
        self.id += 1;
        let line = json!({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params}).to_string() + "\n";
        let started = Instant::now();
        self.child.stdin.as_mut().unwrap().write_all(line.as_bytes()).unwrap();
        loop {
            let mut reply = String::new();
            self.out.read_line(&mut reply).unwrap();
            let reply: Value = serde_json::from_str(&reply).unwrap();
            if reply["id"] == self.id {
                assert!(reply.get("result").is_some(), "{method}: {reply}");
                return (started.elapsed(), reply);
            }
        }
    }

    fn tool(&mut self, name: &str, args: Value) -> Duration {
        let mut all: Vec<Duration> = (0..7)
            .map(|_| {
                let (took, reply) = self.ask("tools/call", json!({"name": name, "arguments": args}));
                assert!(reply["result"]["isError"] != true, "{name}: {reply}");
                took
            })
            .collect();
        all.sort();
        all[3]
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // Fork from a small process: Linux charges the parent's resident pages at fork to the
    // child's peak too. In particular Python's JSON buffers can dwarf `runola --version`.
    #[cfg(target_os = "linux")]
    if args.get(1).is_some_and(|arg| arg == "--measure") {
        assert!(Path::new(".runola-perf").is_file());
        let start = Instant::now();
        let status = Command::new(&args[2]).args(&args[3..]).status().unwrap();
        let elapsed = start.elapsed();
        assert!(status.success(), "{status}");
        let mut usage = std::mem::MaybeUninit::uninit();
        // SAFETY: a successful getrusage initializes the supplied rusage.
        let usage = unsafe {
            assert_eq!(libc::getrusage(libc::RUSAGE_CHILDREN, usage.as_mut_ptr()), 0);
            usage.assume_init()
        };
        let seconds = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
        let cpu = seconds(usage.ru_utime) + seconds(usage.ru_stime);
        let stats = json!({"peak MiB":usage.ru_maxrss as f64 / 1024., "CPU s":cpu, "wall s":elapsed.as_secs_f64()});
        std::fs::write("usage.json", stats.to_string()).unwrap();
        return;
    }
    let flag = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let meetings: usize = flag("--meetings").map_or(600, |n| n.parse().unwrap());
    let lines: usize = flag("--lines").map_or(600, |n| n.parse().unwrap());
    let bin = flag("--bin")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_exe().unwrap().parent().unwrap().parent().unwrap().to_path_buf());

    // `--make <dir>` only writes the library there, for benchmarking the window against it.
    if let Some(dir) = flag("--make") {
        make_library(Path::new(&dir), meetings, lines, args.iter().any(|a| a == "--long-last"));
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    for dir in ["home", "config/runola", "state", "data", "run"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(root.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::fs::write(
        root.join("config/runola/config.toml"),
        "[assistants]\nenabled = true\naccess = [\"read\", \"edit\"]\n",
    )
    .unwrap();
    let sandbox = Sandbox { _tmp: tmp, root: root.clone() };
    // This process's own locks go in the sandbox too.
    // SAFETY: set before any other thread starts.
    unsafe {
        std::env::set_var("XDG_RUNTIME_DIR", root.join("run"));
    }

    let made = Instant::now();
    let library = make_library(&root.join("library"), meetings, lines, false);
    let bytes: u64 = walk(&root.join("library"));
    println!(
        "library: {meetings} meetings, {lines} lines each, {:.1} MB, made in {:.1}s\n",
        bytes as f64 / 1e6,
        made.elapsed().as_secs_f64()
    );
    let mut report = Report { rows: Vec::new() };

    // MARK: In the process
    let all = library.meetings().unwrap();
    let last = all[0].clone();
    let uid = all[all.len() / 2].uid();
    report.add("core", "list every meeting (Library::meetings)", time(9, || library.meetings().unwrap()));
    report.add("core", "summaries of every meeting", time(9, || all.iter().map(api::summary).count()));
    report.add("core", "find by uid", time(9, || library.find(&uid).unwrap()));
    report.add("core", "find by fragment", time(9, || library.find("Pricing call 301").unwrap()));
    report.add("core", "find last", time(9, || library.find("last").unwrap()));
    report.add("core", "search every meeting, common word, 30 hits", time(5, || search(&all, "pricing", 30)));
    report.add("core", "search every meeting, word in none", time(5, || search(&all, "zebra", 30)));
    report.add("core", "detail of one meeting", time(9, || api::detail(&last).unwrap()));
    report.add("core", "parse one transcript", time(9, || last.transcript().unwrap()));
    let said = last.transcript().unwrap().unwrap().segments;
    report.add(
        "core",
        "guess speaker names for one meeting",
        time(9, || runola_core::speakers::guess_names(&said, &last.meta.speakers)),
    );
    // What the window's first sidebar search does: read every meeting in full.
    report.add(
        "core",
        "read every meeting in full (window's first search)",
        time(3, || {
            all.iter()
                .map(|m| {
                    let t = m.transcript().unwrap().unwrap();
                    let _ = (m.notes().unwrap(), m.enhanced().unwrap());
                    runola_core::speakers::guess_names(&t.segments, &m.meta.speakers).len()
                })
                .sum::<usize>()
        }),
    );
    let transcript = last.transcript().unwrap().unwrap();
    let range = api::Range { max_chars: 20_000, ..api::Range::default() };
    report.add("core", "first transcript page", time(9, || api::transcript_page(&last, &transcript, &range)));
    let mut m = last.clone();
    report.add(
        "core",
        "rename a speaker (locked read-modify-write)",
        time(9, || m.rename_speaker("s2", "Marcus").unwrap()),
    );
    report.add("core", "claim and let go", time(9, || drop(last.claim().unwrap())));
    let overview = runola_core::overview::Overview::scan(library.root(), None).unwrap();
    report.add(
        "core",
        "action items and people, first read",
        time(3, || runola_core::overview::Overview::scan(library.root(), None).unwrap()),
    );
    report.add(
        "core",
        "action items and people, read again unchanged",
        time(9, || runola_core::overview::Overview::scan(library.root(), Some(&overview)).unwrap()),
    );
    report.add("core", "every person, from the overview", time(9, || overview.people().len()));
    report.add(
        "core",
        "open action items, from the overview",
        time(9, || overview.items(runola_core::overview::Show::Open, false).len()),
    );
    report.add("core", "open and mine counts, from the overview", time(9, || overview.open_count()));
    report.add("process", "runola todo", run(&bin.join("runola"), &sandbox, &["todo"]));

    // MARK: The command line
    let runola = bin.join("runola");
    report.add("process", "runola --version", run(&runola, &sandbox, &["--version"]));
    report.add("process", "runola-cli --version", run(&bin.join("runola-cli"), &sandbox, &["--version"]));
    report.add("process", "runola list", run(&runola, &sandbox, &["list", "--limit", "1000"]));
    report.add("process", "runola search pricing", run(&runola, &sandbox, &["search", "pricing"]));
    report.add("process", "runola search zebra (no hits)", run(&runola, &sandbox, &["search", "zebra"]));
    report.add("process", "runola show last", run(&runola, &sandbox, &["show", "last"]));
    report.add("process", "runola status", run(&runola, &sandbox, &["status"]));

    // MARK: The MCP server
    let init =
        json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "bench", "version": "1"}});
    report.add(
        "mcp",
        "start and initialize",
        time(7, || {
            let mut s = Session::start(&runola, &sandbox);
            s.ask("initialize", init.clone()).0
        }),
    );
    let mut s = Session::start(&runola, &sandbox);
    s.ask("initialize", init.clone());
    report.add("mcp", "tools/list", time(7, || s.ask("tools/list", json!({})).0));
    report.add("mcp", "list_meetings (20)", s.tool("list_meetings", json!({})));
    report.add("mcp", "list_meetings since 30d", s.tool("list_meetings", json!({"since": "2026-01-01"})));
    report.add("mcp", "search_meetings pricing", s.tool("search_meetings", json!({"query": "pricing"})));
    report.add("mcp", "search_meetings zebra (no hits)", s.tool("search_meetings", json!({"query": "zebra"})));
    report.add("mcp", "read_meeting last", s.tool("read_meeting", json!({"meeting": "last"})));
    report.add("mcp", "read_meeting by id", s.tool("read_meeting", json!({"meeting": uid})));
    report.add("mcp", "read_transcript first page", s.tool("read_transcript", json!({"meeting": "last"})));
    report.add("mcp", "runola_status", s.tool("runola_status", json!({})));
    drop(s.child.stdin.take());
    let _ = s.child.wait();

    if let Some(path) = flag("--json") {
        let rows: Vec<Value> = report.rows.iter().map(|(g, n, ms)| json!({"group": g, "name": n, "ms": ms})).collect();
        let out = json!({"meetings": meetings, "lines": lines, "bytes": bytes, "rows": rows});
        std::fs::write(path, serde_json::to_string_pretty(&out).unwrap()).unwrap();
    }
}

fn search(all: &[runola_core::store::Meeting], query: &str, limit: usize) -> usize {
    runola_core::search::find_in_all(all, query, limit, limit).unwrap().len()
}

fn walk(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| if e.file_type().unwrap().is_dir() { walk(&e.path()) } else { e.metadata().unwrap().len() })
        .sum()
}
