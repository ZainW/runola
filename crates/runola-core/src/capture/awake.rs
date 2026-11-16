//! Keeps the computer from going to sleep while a meeting is recorded: a laptop left alone on
//! a call would otherwise idle into suspend and cut the recording off.
//!
//! Both platforms do it with a small helper process that holds the request for as long as it
//! runs, and is made to end when Runola does, even if Runola crashes.

use std::process::{Child, Command, Stdio};

pub(super) struct Awake(Child);

impl Awake {
    /// Asks for the computer to stay awake, saying `why`. Without the helper (a system with no
    /// systemd, say) the recording goes ahead anyway.
    pub(super) fn hold(why: &str) -> Option<Self> {
        match command(why).spawn() {
            Ok(child) => Some(Self(child)),
            Err(e) => {
                log::warn!("couldn't keep the computer awake while recording: {e}");
                None
            }
        }
    }
}

/// logind holds the lock while `cat` runs, and `cat` runs until its input closes, which
/// happens when this is dropped or when Runola exits for any reason.
#[cfg(not(target_os = "macos"))]
fn command(why: &str) -> Command {
    let mut command = Command::new("systemd-inhibit");
    command
        .args(["--what=idle:sleep", "--who=Runola", "--mode=block"])
        .arg(format!("--why={why}"))
        .arg("cat")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// `caffeinate -i` stops idle sleep, and `-w` ends it when Runola's process does.
#[cfg(target_os = "macos")]
fn command(_why: &str) -> Command {
    let mut command = Command::new("caffeinate");
    command
        .arg("-i")
        .arg("-w")
        .arg(std::process::id().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

impl Drop for Awake {
    fn drop(&mut self) {
        // Closing its input lets `cat` end on its own; killing covers `caffeinate`.
        drop(self.0.stdin.take());
        if cfg!(target_os = "macos") {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn dropping_the_guard_closes_the_helpers_input_and_waits_for_it() {
        use std::io::Read;

        let mut child = Command::new("sh")
            .args(["-c", "cat >/dev/null; printf released"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id();
        let mut output = child.stdout.take().unwrap();
        drop(Awake(child));
        let mut text = String::new();
        output.read_to_string(&mut text).unwrap();
        assert_eq!(text, "released", "the helper reached EOF and finished");
        // SAFETY: waitpid with WNOHANG only checks this specific child; null discards status.
        assert_eq!(unsafe { libc::waitpid(pid as libc::pid_t, std::ptr::null_mut(), libc::WNOHANG) }, -1);
        assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(libc::ECHILD), "the helper was reaped");
    }

    #[test]
    #[ignore = "needs a real logind session with permission to inhibit sleep; run scripts/real-test.sh"]
    fn the_lock_is_held_while_recording_and_let_go_after() {
        let held = || {
            let out = Command::new("systemd-inhibit").arg("--list").output().expect("systemd-inhibit is installed");
            assert!(out.status.success(), "listing inhibitors failed: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).contains("Recording a test")
        };
        let awake = Awake::hold("Recording a test").expect("systemd-inhibit starts");
        let started = std::time::Instant::now();
        while !held() && started.elapsed() < std::time::Duration::from_secs(5) {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(held(), "logind lists the lock");
        drop(awake);
        assert!(!held(), "and lets it go");
    }
}
