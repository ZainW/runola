//! The command line driven as a person does, in a sandbox of its own, so its output and exit
//! codes are what a terminal sees.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

use runola_core::store::Library;
use tempfile::TempDir;

struct Sandbox {
    tmp: TempDir,
    home: PathBuf,
    config: PathBuf,
    state: PathBuf,
    data: PathBuf,
    cache: PathBuf,
    run: PathBuf,
    library: PathBuf,
}

impl Sandbox {
    fn new() -> Sandbox {
        let tmp = tempfile::tempdir().unwrap();
        let dir = |name: &str| tmp.path().join(name);
        let sandbox = Sandbox {
            home: dir("home"),
            config: dir("config"),
            state: dir("state"),
            data: dir("data"),
            cache: dir("cache"),
            run: dir("run"),
            library: dir("library"),
            tmp,
        };
        for path in [&sandbox.home, &sandbox.config, &sandbox.state, &sandbox.data, &sandbox.cache, &sandbox.run] {
            std::fs::create_dir_all(path).unwrap();
        }
        std::fs::create_dir_all(&sandbox.library).unwrap();
        sandbox
    }

    fn sandbox_env(&self, command: &mut Command) {
        command
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.config)
            .env("XDG_STATE_HOME", &self.state)
            .env("XDG_DATA_HOME", &self.data)
            .env("XDG_CACHE_HOME", &self.cache)
            .env("XDG_RUNTIME_DIR", &self.run)
            .env("RUNOLA_LIBRARY", &self.library)
            .env("RUNOLA_KEYRING", "off");
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_runola-cli"));
        command.args(args);
        self.sandbox_env(&mut command);
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn library(&self) -> Library {
        Library::open(&self.library).unwrap()
    }

    fn config_file(&self) -> PathBuf {
        self.config.join("runola/config.toml")
    }
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn assert_success(out: &Output) {
    assert!(out.status.success(), "exit {:?}\nstdout: {}\nstderr: {}", out.status.code(), stdout(out), stderr(out));
}

fn create_meeting(library: &Library, title: &str, at: &str) -> runola_core::store::Meeting {
    let mut meeting = library.create(title, at.parse().unwrap()).unwrap();
    meeting.set_notes("- my notes").unwrap();
    meeting.set_enhanced("## Notes\n\n## Action items\n- Priya: do the thing\n", "model").unwrap();
    meeting
}

fn dir_exists(path: &Path) -> bool {
    path.exists()
}

fn shell_word(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// Runs the command line on a pseudo-terminal, so it asks its questions as it would for a
/// person, and calls `on_prompt` once the question is waiting for an answer.
fn interactive(sandbox: &Sandbox, args: &[&str], on_prompt: impl FnOnce()) -> (ExitStatus, String) {
    let command = format!(
        "{} {}",
        shell_word(env!("CARGO_BIN_EXE_runola-cli")),
        args.iter().map(|a| shell_word(a)).collect::<Vec<_>>().join(" ")
    );
    let mut child_command = Command::new("script");
    child_command.args(["-qec", &command, "/dev/null"]);
    sandbox.sandbox_env(&mut child_command);
    let mut child = child_command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let reader = std::thread::spawn(move || {
        let mut bytes = [0u8; 256];
        loop {
            match stdout.read(&mut bytes) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(String::from_utf8_lossy(&bytes[..n]).into_owned()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let mut seen = String::new();
    let until = Instant::now() + Duration::from_secs(10);
    while !(seen.contains("to the trash?") && seen.contains("[y/N]")) {
        let left = until.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(chunk) => seen.push_str(&chunk),
            Err(_) => {
                let _ = child.kill();
                panic!("the question never came: {seen:?}");
            }
        }
    }
    on_prompt();
    writeln!(stdin, "y").unwrap();
    let _ = stdin.flush();
    drop(stdin);
    let status = child.wait().unwrap();
    let mut err = String::new();
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_string(&mut err);
    }
    let _ = reader.join();
    for chunk in rx.try_iter() {
        seen.push_str(&chunk);
    }
    seen.push_str(&err);
    (status, seen)
}

#[test]
fn trash_refuses_without_a_real_cross_process_lock() {
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let meeting = create_meeting(&library, "Pricing call", "2026-11-10T09:00:00[UTC]");
    let unusable = sandbox.tmp.path().join("not a runtime folder");
    std::fs::write(&unusable, "not a folder").unwrap();
    let mut command = sandbox.command(&["trash", &meeting.id(), "--yes"]);
    command.env("XDG_RUNTIME_DIR", &unusable);
    let out = command.output().unwrap();
    assert!(!out.status.success(), "no real lock, no move: {out:?}");
    let said = stderr(&out);
    assert!(said.contains("lock") && said.contains("wasn't moved"), "{said}");
    assert!(meeting.dir().join("meeting.json").is_file(), "the meeting is still there");
}

#[test]
fn trash_refuses_when_the_folder_changed_while_deciding() {
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let first = create_meeting(&library, "Pricing call", "2026-11-10T09:00:00[UTC]");
    let second = create_meeting(&library, "Design crit", "2026-11-11T09:00:00[UTC]");
    let first_dir = first.dir().to_path_buf();
    let second_dir = second.dir().to_path_buf();
    let held = sandbox.tmp.path().join("held");
    let swap_first = first_dir.clone();
    let swap_second = second_dir.clone();
    let swap_held = held.clone();
    let (status, said) = interactive(&sandbox, &["trash", &first.id()], move || {
        // Someone moves the meeting just shown away and puts another one in its folder.
        std::fs::rename(&swap_first, &swap_held).unwrap();
        std::fs::rename(&swap_second, &swap_first).unwrap();
    });
    assert!(!status.success(), "refused: {said}");
    assert!(said.contains("the meeting changed while you were deciding; nothing was moved"), "{said}");
    assert!(held.is_dir(), "the meeting first shown is still there");
    assert!(first_dir.join("meeting.json").is_file(), "the meeting swapped in wasn't moved either");
}

#[test]
fn trash_refuses_a_symlinked_meeting_folder() {
    let sandbox = Sandbox::new();
    let library = sandbox.library();
    let outside = Library::open(sandbox.tmp.path().join("outside")).unwrap();
    let target = create_meeting(&outside, "Outside", "2026-11-10T09:00:00[UTC]");
    let link = library.root().join("alias");
    std::os::unix::fs::symlink(target.dir(), &link).unwrap();

    let out = sandbox.run(&["trash", "alias", "--yes"]);
    assert!(!out.status.success(), "a symlink isn't moved: {out:?}");
    let said = stderr(&out);
    assert!(said.contains("link") && said.contains("wasn't moved"), "{said}");
    assert!(dir_exists(target.dir()), "the folder it pointed at is still there");
    assert!(std::fs::symlink_metadata(&link).is_ok(), "and the link is still there");
}
