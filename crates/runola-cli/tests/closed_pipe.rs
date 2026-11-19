//! A reader that goes away early, as `runola todo | head` does, ends a command quietly.

use std::process::{Command, Stdio};

/// Runs the command line with its output going into a pipe nobody reads any more, against an
/// empty library of its own.
fn into_a_closed_pipe(args: &[&str]) -> std::process::Output {
    let home = tempfile::tempdir().unwrap();
    let library = home.path().join("library");
    std::fs::create_dir(&library).unwrap();
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    Command::new(env!("CARGO_BIN_EXE_runola-cli"))
        .args(args)
        .env("RUNOLA_LIBRARY", &library)
        .env("RUNOLA_KEYRING", "off")
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_DATA_HOME", home.path().join("data"))
        .env("HOME", home.path())
        .stdout(writer)
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

#[test]
fn printing_into_a_closed_pipe_ends_quietly() {
    for args in [&["todo"][..], &["list"], &["completions", "bash"]] {
        let out = into_a_closed_pipe(args);
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?}: {:?} {said}", out.status);
        assert!(!said.contains("panicked"), "{args:?}: {said}");
    }
}
