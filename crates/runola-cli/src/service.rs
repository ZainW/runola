//! Reaching the Runola that is running (the service), and starting it with no window when it
//! isn't. Recording and writing up belong to the service, so the window, a hotkey, the command
//! line and assistants never fight over the microphone.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use runola_core::control::{self, CallError, Reply, Request};

use crate::{Coded, exit};

/// Sends a request to the service. Fails with [`exit::NO_SERVICE`] if none is running.
pub fn call(request: &Request) -> Result<Reply> {
    match control::call(request) {
        Ok(reply) => reply.into_result(),
        Err(CallError::NotRunning) => Err(Coded::new(exit::NO_SERVICE, "Runola isn't running").into()),
        Err(e) => Err(e.into()),
    }
}

/// The service's status, or `None` if it isn't running.
pub fn status() -> Option<control::Status> {
    control::call(&Request::Status).ok().and_then(|reply| reply.status)
}

/// Tells the service a meeting changed on disk, so the window shows it as it is. Does nothing
/// when the service isn't running.
pub fn changed(folder: &str) {
    let _ = control::call(&Request::Changed { meeting: folder.to_string() });
}

/// Makes sure the service is running, starting it with no window if needed.
pub fn ensure() -> Result<()> {
    if control::running() {
        return Ok(());
    }
    launch()?;
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(150));
        if control::running() {
            return Ok(());
        }
    }
    Err(Coded::new(exit::NO_SERVICE, "Runola didn't start. It needs a desktop session; try opening it from your apps.")
        .into())
}

/// The program that runs the service: this one, if it is `runola`, else the `runola` beside it
/// or on the PATH.
pub fn app_binary() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    let name = me.file_name()?.to_string_lossy().to_lowercase();
    if name == "runola" {
        return Some(me);
    }
    let beside = me.with_file_name("runola");
    if beside.is_file() {
        return Some(beside);
    }
    crate::clients::on_path("runola")
}

/// What the desktop session knows that this process may not: an assistant can start its MCP
/// server with little more than HOME and PATH, and Runola needs the display, the audio
/// server and the session bus. Asked of systemd's user manager, which the session told.
fn session_environment() -> Vec<(String, String)> {
    const WANTED: [&str; 6] = [
        "WAYLAND_DISPLAY",
        "DISPLAY",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
        "XDG_CURRENT_DESKTOP",
        "XAUTHORITY",
    ];
    if !cfg!(target_os = "linux") || WANTED[..2].iter().any(|name| std::env::var_os(name).is_some()) {
        return Vec::new();
    }
    let Ok(output) = std::process::Command::new("systemctl").args(["--user", "show-environment"]).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(name, _)| WANTED.contains(name) && std::env::var_os(name).is_none())
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

fn launch() -> Result<()> {
    let binary = app_binary().context("can't find the Runola app to start; is it installed?")?;
    let mut command = match crate::system::bundle(&binary).filter(|_| cfg!(target_os = "macos")) {
        // Through Launch Services, so macOS asks for the microphone on Runola's behalf rather
        // than the terminal's.
        Some(app) => {
            let mut open = std::process::Command::new("/usr/bin/open");
            open.arg("-g").arg("-a").arg(app).arg("--args").arg("service");
            open
        }
        None => {
            let mut direct = std::process::Command::new(&binary);
            direct.arg("service");
            direct
        }
    };
    command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Its own session, so closing this terminal doesn't take it down.
        // SAFETY: setsid is async-signal-safe and touches nothing in this process.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    for (name, value) in session_environment() {
        command.env(name, value);
    }
    let mut child = command.spawn().with_context(|| format!("starting {}", binary.display()))?;
    // A service that can't start (no display) exits at once; say so rather than wait.
    std::thread::sleep(Duration::from_millis(300));
    if let Ok(Some(status)) = child.try_wait()
        && !status.success()
        && !cfg!(target_os = "macos")
    {
        bail!("Runola couldn't start here ({status}). It needs a desktop session.");
    }
    Ok(())
}
