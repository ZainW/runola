//! How much heavy work runs at once, across every Runola on this computer: the window, the
//! command line and each assistant's server are separate processes, and each may start
//! write-ups of different meetings (the per-meeting [`Claim`](crate::store::Claim) only stops two
//! working on the same one).
//!
//! Work on this machine (the local transcription models, or a notes model served here by Ollama
//! or LM Studio) takes gigabytes of memory and every core, so only one such job runs at a time.
//! Work sent away (Soniox, a notes provider elsewhere) costs little here, but a few at a time is
//! plenty, so it is bounded too. A slot is a lock file in the private runtime folder, held for
//! as long as the job runs and let go when it ends, however it ends, a crash included.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::fsx::Lock;

/// The notice kept in a meeting's folder while a write-up is under way: whose job it is, so a
/// retry after a restart keeps an assistant's no-follow rule. It goes when a person starts a
/// write-up and when one finishes.
const JOB_RECORD: &str = ".write-up-job.json";

#[derive(Serialize, Deserialize)]
struct JobRecord {
    assistant: bool,
    #[serde(default)]
    uid: Option<String>,
}

/// Remembers whether the write-up starting in `dir` is an assistant's job. A person's retry
/// clears any assistant marker, which is the person's job from then on.
pub(crate) fn remember_job_origin(meeting: &crate::store::Meeting, assistant: bool) -> Result<()> {
    let path = meeting.dir().join(JOB_RECORD);
    if assistant {
        let bytes = serde_json::to_vec(&JobRecord { assistant, uid: Some(meeting.uid()) })?;
        crate::fsx::write_atomic(&path, &bytes, true)?;
    } else {
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// Whether the meeting folder has an assistant's unfinished write-up recorded. A missing or
/// unreadable record (or one that isn't a regular file) reads as a person's.
pub(crate) fn job_is_assistant(dir: &Path, uid: &str) -> bool {
    let path = dir.join(JOB_RECORD);
    #[cfg(not(unix))]
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => return false,
        Err(_) => return false,
        Ok(_) => {}
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    let Ok(file) = options.open(&path) else { return false };
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return false;
    }
    let mut text = String::new();
    if file.take(4096).read_to_string(&mut text).is_err() {
        return false;
    }
    serde_json::from_str::<JobRecord>(&text)
        .is_ok_and(|record| record.assistant && record.uid.as_deref().is_none_or(|saved| saved == uid))
}

/// What kind of work a slot is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Models running on this machine.
    Local,
    /// Requests to a service elsewhere.
    Cloud,
}

impl Kind {
    /// How many may run at once, across all Runolas.
    pub fn slots(self) -> usize {
        match self {
            Kind::Local => 1,
            Kind::Cloud => CLOUD_SLOTS,
        }
    }

    fn file(self, n: usize) -> String {
        match self {
            Kind::Local => "local-inference.slot".to_owned(),
            Kind::Cloud => format!("cloud-{n}.slot"),
        }
    }
}

/// Meetings sent away at once. Each sends both its tracks together, so Soniox sees at most
/// twice this many transcriptions from this computer.
pub const CLOUD_SLOTS: usize = 2;
/// How often a job waiting for a slot looks again.
const LOOK_EVERY: Duration = Duration::from_millis(100);

/// Asks a job to stop. Clones share one flag. A job checks it where stopping is clean: while
/// waiting for a slot, between requests, while waiting on a service.
#[derive(Clone, Default)]
pub struct Cancel(Arc<Cancellation>);

#[derive(Default)]
struct Cancellation {
    stopped: AtomicBool,
    interrupt: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl std::fmt::Debug for Cancel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cancel").field("stopped", &self.is_cancelled()).finish()
    }
}

impl Cancel {
    /// One nobody can set: the job runs to the end.
    pub fn never() -> Cancel {
        Cancel::default()
    }

    pub fn cancel(&self) {
        self.0.stopped.store(true, Ordering::SeqCst);
        if let Some(interrupt) = self.0.interrupt.lock().unwrap_or_else(|e| e.into_inner()).take() {
            interrupt();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.stopped.load(Ordering::SeqCst)
    }

    /// Fails with [`Cancelled`] once cancelled.
    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            bail!(Cancelled);
        }
        Ok(())
    }

    /// Interrupts the active stage's blocking work until the returned guard goes away.
    pub(crate) fn on_cancel(&self, interrupt: impl FnOnce() + Send + 'static) -> Result<Interrupt<'_>> {
        let mut active = self.0.interrupt.lock().unwrap_or_else(|e| e.into_inner());
        self.check()?;
        assert!(active.is_none(), "only the current stage installs an interrupt");
        *active = Some(Box::new(interrupt));
        Ok(Interrupt(self))
    }

    /// Sleeps for `wait`, or less if cancelled meanwhile; fails then.
    pub fn sleep(&self, wait: Duration) -> Result<()> {
        let until = std::time::Instant::now() + wait;
        loop {
            self.check()?;
            let left = until.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            std::thread::sleep(left.min(Duration::from_millis(50)));
        }
    }
}

pub(crate) struct Interrupt<'a>(&'a Cancel);

impl Drop for Interrupt<'_> {
    fn drop(&mut self) {
        self.0.0.interrupt.lock().unwrap_or_else(|e| e.into_inner()).take();
    }
}

/// A job was asked to stop, and did.
#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("stopped before it was done")
    }
}

impl std::error::Error for Cancelled {}

/// A slot held; let go when dropped.
pub struct Slot {
    _lock: Option<Lock>,
    _here: Option<HereSlot>,
}

/// Waits for a slot of `kind`, however long the jobs before it take, unless `cancel` is set.
pub fn admit(kind: Kind, cancel: &Cancel) -> Result<Slot> {
    match crate::store::locks_dir() {
        Some(dir) => admit_in(dir, kind, cancel),
        // No private folder for locks: the slots only hold within this process.
        None => Ok(Slot { _lock: None, _here: Some(HereSlot::wait(kind, cancel)?) }),
    }
}

/// [`admit`], with the slots in `dir`.
pub fn admit_in(dir: &Path, kind: Kind, cancel: &Cancel) -> Result<Slot> {
    let files: Vec<PathBuf> = (0..kind.slots()).map(|n| dir.join(kind.file(n))).collect();
    let mut waited = false;
    loop {
        cancel.check()?;
        for file in &files {
            if let Some(lock) = Lock::try_now(file)? {
                if waited {
                    log::info!("a {kind:?} slot came free");
                }
                return Ok(Slot { _lock: Some(lock), _here: None });
            }
        }
        if !waited {
            log::info!("waiting for one of the other {kind:?} jobs on this computer to finish");
            waited = true;
        }
        std::thread::sleep(LOOK_EVERY);
    }
}

/// The in-process stand-in for the lock files.
struct HereSlot(Kind);

fn here() -> &'static (Mutex<[usize; 2]>, Condvar) {
    static HERE: (Mutex<[usize; 2]>, Condvar) = (Mutex::new([0, 0]), Condvar::new());
    &HERE
}

impl HereSlot {
    fn wait(kind: Kind, cancel: &Cancel) -> Result<HereSlot> {
        let (counts, freed) = here();
        let mut held = counts.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while held[kind as usize] >= kind.slots() {
            cancel.check()?;
            held = freed.wait_timeout(held, LOOK_EVERY).unwrap_or_else(|poisoned| poisoned.into_inner()).0;
        }
        held[kind as usize] += 1;
        Ok(HereSlot(kind))
    }
}

impl Drop for HereSlot {
    fn drop(&mut self) {
        let (counts, freed) = here();
        counts.lock().unwrap_or_else(|poisoned| poisoned.into_inner())[self.0 as usize] -= 1;
        freed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    /// Runs `jobs` threads that each hold a slot for a moment, and says how many held one at once.
    fn most_at_once(dir: &Path, kind: Kind, jobs: usize) -> usize {
        let (now, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        std::thread::scope(|scope| {
            for _ in 0..jobs {
                scope.spawn(|| {
                    let _slot = admit_in(dir, kind, &Cancel::never()).unwrap();
                    let n = now.fetch_add(1, Ordering::SeqCst) + 1;
                    most.fetch_max(n, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(30));
                    now.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        most.load(Ordering::SeqCst)
    }

    #[test]
    fn one_local_job_at_a_time_and_a_few_cloud_ones() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(most_at_once(tmp.path(), Kind::Local, 6), 1);
        assert_eq!(most_at_once(tmp.path(), Kind::Cloud, 8), CLOUD_SLOTS);
    }

    #[test]
    fn a_slot_held_by_another_process_is_waited_for_and_a_wait_can_be_cancelled() {
        let tmp = tempfile::tempdir().unwrap();
        let held = admit_in(tmp.path(), Kind::Local, &Cancel::never()).unwrap();
        let cancel = Cancel::default();
        let waiting = {
            let (dir, cancel) = (tmp.path().to_path_buf(), cancel.clone());
            std::thread::spawn(move || admit_in(&dir, Kind::Local, &cancel).map(drop))
        };
        std::thread::sleep(Duration::from_millis(250));
        assert!(!waiting.is_finished(), "still waiting while the slot is held");
        cancel.cancel();
        let error = waiting.join().unwrap().unwrap_err();
        assert!(error.is::<Cancelled>(), "{error:#}");
        drop(held);
        // Freed, the slot is anyone's.
        drop(admit_in(tmp.path(), Kind::Local, &Cancel::never()).unwrap());
    }

    #[test]
    fn without_a_lock_folder_slots_still_hold_within_the_process() {
        let (now, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        std::thread::scope(|scope| {
            for _ in 0..5 {
                scope.spawn(|| {
                    let _slot = HereSlot::wait(Kind::Local, &Cancel::never()).unwrap();
                    most.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(20));
                    now.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        assert_eq!(most.load(Ordering::SeqCst), 1);
    }
}
