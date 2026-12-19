//! The command line driven as a person does, in a sandbox of its own, so its output and exit
//! codes are what a terminal sees.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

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

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_runola-cli"));
        command
            .args(args)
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
