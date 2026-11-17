//! Looking for a new version while Runola runs: a check a little after launch and every few
//! hours after (unless turned off in Settings), or when asked. A newer release is downloaded in
//! the background and waits, unpacked, for a restart. The work is `runola_core::update`'s.

use std::sync::{Arc, Mutex};

use rune::Waker;
use runola_core::update::{self, Staged};

/// Seconds after launch before the first check, then between checks.
const FIRST_CHECK: f64 = 20.0;
const CHECK_EVERY: f64 = 6.0 * 3600.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Idle,
    Checking,
    Current,
    Downloading(String),
    Ready(Staged),
    Failed(String),
}

pub struct Updater {
    /// The worker's latest phase, and a count that moves when it changes.
    shared: Arc<Mutex<(u64, Phase)>>,
    seen: u64,
    waker: Option<Waker>,
    pub phase: Phase,
    /// When the next automatic check runs, on the frame clock (0 before the first poll).
    next_check: f64,
    /// Whether the running check was asked for, so its outcome is told either way.
    manual: bool,
    /// Whether to check by itself, as the settings say.
    pub automatic: bool,
    /// Headless runs and made-up libraries never check.
    pub offline: bool,
}

impl Default for Updater {
    fn default() -> Self {
        Updater {
            shared: Arc::new(Mutex::new((0, Phase::Idle))),
            seen: 0,
            waker: None,
            phase: Phase::Idle,
            next_check: 0.0,
            manual: false,
            automatic: true,
            offline: true,
        }
    }
}

impl Updater {
    /// Ready to check, waking the app with news.
    pub fn start(&mut self, waker: Waker, automatic: bool) {
        self.waker = Some(waker);
        self.automatic = automatic;
        self.offline = false;
    }

    pub fn busy(&self) -> bool {
        matches!(self.phase, Phase::Checking | Phase::Downloading(_))
    }

    pub fn ready(&self) -> Option<&Staged> {
        match &self.phase {
            Phase::Ready(staged) => Some(staged),
            _ => None,
        }
    }

    /// Takes the worker's news and runs the automatic checks. Returns whether anything changed,
    /// a line to tell, and when to look again on the frame clock.
    pub fn poll(&mut self, clock: f64) -> (bool, Option<String>, Option<f64>) {
        if !update::ENABLED || self.offline {
            return (false, None, None);
        }
        if self.next_check == 0.0 {
            self.next_check = clock + FIRST_CHECK;
            update::clear_staged();
        }
        let mut changed = false;
        let mut say = None;
        let (count, phase) = self.shared.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if count != self.seen {
            self.seen = count;
            changed = true;
            say = match &phase {
                Phase::Ready(staged) if self.ready().is_none() => {
                    Some(format!("Runola {} is ready. Restart to update.", staged.version))
                }
                Phase::Current if self.manual => Some(format!("Runola {} is the latest version.", update::VERSION)),
                Phase::Failed(e) if self.manual => Some(format!("Couldn’t check for updates: {e}")),
                _ => None,
            };
            if !matches!(phase, Phase::Checking | Phase::Downloading(_)) {
                self.manual = false;
            }
            self.phase = phase;
        }
        if self.automatic && clock >= self.next_check {
            self.next_check = clock + CHECK_EVERY;
            if !self.busy() && self.ready().is_none() {
                self.run();
                changed = true;
            }
        }
        (changed, say, self.automatic.then_some(self.next_check))
    }

    /// A check asked for. Returns a line to tell when there is no check to run.
    pub fn check_now(&mut self) -> Option<String> {
        if !update::ENABLED {
            return Some("This Runola was built from source, so it updates from git.".into());
        }
        if self.offline {
            return Some("This is a preview: nothing is checked.".into());
        }
        if let Some(staged) = self.ready() {
            return Some(format!("Runola {} is ready. Restart to update.", staged.version));
        }
        self.manual = true;
        if !self.busy() {
            self.run();
        }
        None
    }

    fn run(&mut self) {
        self.phase = Phase::Checking;
        let shared = self.shared.clone();
        let waker = self.waker.clone();
        let set = move |phase: Phase| {
            let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
            s.0 += 1;
            s.1 = phase;
            drop(s);
            if let Some(wake) = &waker {
                wake();
            }
        };
        set(Phase::Checking);
        let _ = std::thread::Builder::new().name("runola-update".into()).spawn(move || {
            let phase = match update::check() {
                Ok(None) => Phase::Current,
                Ok(Some(release)) => {
                    set(Phase::Downloading(release.version.clone()));
                    match update::download(&release) {
                        Ok(staged) => Phase::Ready(staged),
                        Err(e) => Phase::Failed(format!("{e:#}")),
                    }
                }
                Err(e) => Phase::Failed(format!("{e:#}")),
            };
            set(phase);
        });
    }

    /// For headless scenes: an update downloaded and waiting.
    pub fn made_up(&mut self, version: &str) {
        self.phase = Phase::Ready(Staged::made_up(version));
    }
}
