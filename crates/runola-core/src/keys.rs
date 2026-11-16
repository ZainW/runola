//! API keys in the system keyring: the Secret Service on Linux, the Keychain on macOS. Where
//! there is none (a headless Linux box, say), they stay in the settings file, which only you
//! can read.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// The keys Runola keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Secret {
    Soniox,
    Notes,
}

impl Secret {
    pub const ALL: [Secret; 2] = [Secret::Soniox, Secret::Notes];

    fn account(self) -> &'static str {
        match self {
            Secret::Soniox => "soniox",
            Secret::Notes => "notes",
        }
    }

    /// What people call it.
    pub fn name(self) -> &'static str {
        match self {
            Secret::Soniox => "Soniox",
            Secret::Notes => "notes",
        }
    }

    /// The environment variables that win over a saved key, in order.
    pub fn env_names(self) -> &'static [&'static str] {
        match self {
            Secret::Soniox => &["SONIOX_API_KEY"],
            Secret::Notes => &["RUNOLA_NOTES_API_KEY", "OPENCODE_API_KEY"],
        }
    }

    /// The first of [`Secret::env_names`] that is set to something.
    pub fn from_env(self) -> Option<&'static str> {
        self.env_names().iter().copied().find(|name| std::env::var(name).is_ok_and(|v| !v.trim().is_empty()))
    }
}

/// Why the keyring couldn't be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unavailable(pub String);

/// Somewhere to keep secrets by name.
pub trait Keyring: Send + Sync {
    fn get(&self, account: &str) -> Result<Option<String>, Unavailable>;
    fn set(&self, account: &str, secret: &str) -> Result<(), Unavailable>;
    fn delete(&self, account: &str) -> Result<(), Unavailable>;
    /// There is deliberately no keyring, so nothing can be in one; unlike a keyring that is
    /// locked or failing, which may still hold a key it can't be asked about.
    fn is_off(&self) -> bool {
        false
    }
}

const SERVICE: &str = "runola";

/// The system's keyring.
pub struct System;

impl Keyring for System {
    fn get(&self, account: &str) -> Result<Option<String>, Unavailable> {
        match entry(account)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(Unavailable(e.to_string())),
        }
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), Unavailable> {
        entry(account)?.set_password(secret).map_err(|e| Unavailable(e.to_string()))
    }

    fn delete(&self, account: &str) -> Result<(), Unavailable> {
        match entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(Unavailable(e.to_string())),
        }
    }
}

fn entry(account: &str) -> Result<keyring::Entry, Unavailable> {
    keyring::Entry::new(SERVICE, account).map_err(|e| Unavailable(e.to_string()))
}

/// No keyring: everything stays in the settings file. `RUNOLA_KEYRING=off` chooses this.
pub struct NoKeyring;

impl Keyring for NoKeyring {
    fn get(&self, _: &str) -> Result<Option<String>, Unavailable> {
        Err(Unavailable("RUNOLA_KEYRING is off".into()))
    }

    fn set(&self, _: &str, _: &str) -> Result<(), Unavailable> {
        Err(Unavailable("RUNOLA_KEYRING is off".into()))
    }

    fn delete(&self, _: &str) -> Result<(), Unavailable> {
        Err(Unavailable("RUNOLA_KEYRING is off".into()))
    }

    fn is_off(&self) -> bool {
        true
    }
}

/// A keyring in memory, for tests.
#[derive(Default)]
pub struct Memory {
    pub secrets: Mutex<HashMap<String, String>>,
    /// Acts like a machine with no keyring.
    pub unavailable: bool,
}

impl Keyring for Memory {
    fn get(&self, account: &str) -> Result<Option<String>, Unavailable> {
        self.check()?;
        Ok(self.secrets.lock().unwrap().get(account).cloned())
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), Unavailable> {
        self.check()?;
        self.secrets.lock().unwrap().insert(account.to_owned(), secret.to_owned());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), Unavailable> {
        self.check()?;
        self.secrets.lock().unwrap().remove(account);
        Ok(())
    }
}

impl Memory {
    fn check(&self) -> Result<(), Unavailable> {
        if self.unavailable { Err(Unavailable("no keyring".into())) } else { Ok(()) }
    }
}

/// The keyring to use: the system's, unless `RUNOLA_KEYRING=off`. Tests never touch the real one.
pub fn system() -> &'static dyn Keyring {
    let off = std::env::var("RUNOLA_KEYRING").is_ok_and(|v| matches!(v.trim(), "off" | "0" | "no" | "false"));
    if off || cfg!(test) { &NoKeyring } else { &System }
}

/// The keyring account for a secret. A settings file anywhere but the usual place (a test's,
/// or `XDG_CONFIG_HOME` pointed elsewhere) gets accounts of its own, so it never reads or
/// overwrites your real keys.
pub fn account(secret: Secret, config: &Path) -> String {
    let usual = dirs::home_dir().map(|home| {
        if cfg!(target_os = "macos") {
            home.join("Library/Application Support/runola/config.toml")
        } else {
            home.join(".config/runola/config.toml")
        }
    });
    if usual.as_deref() == Some(config) {
        secret.account().to_owned()
    } else {
        format!("{}:{}", secret.account(), config.display())
    }
}

static WARNED: AtomicBool = AtomicBool::new(false);

/// Says once per run that keys stay in the settings file.
pub(crate) fn warn_no_keyring(why: &Unavailable) {
    if !WARNED.swap(true, Ordering::Relaxed) {
        log::warn!("No system keyring ({}), so API keys stay in the settings file, readable only by you.", why.0);
    }
}

/// Where a key comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Env(&'static str),
    Keyring,
    /// The settings file, because there is no keyring.
    File,
    None,
}

/// Where each key is, never the key itself.
pub fn source(secret: Secret, config: &Path, keyring: &dyn Keyring) -> Source {
    match secret.from_env() {
        Some(name) => Source::Env(name),
        None => stored(secret, config, keyring),
    }
}

/// Where a key is saved, leaving the environment aside.
pub fn stored(secret: Secret, config: &Path, keyring: &dyn Keyring) -> Source {
    let in_file = std::fs::read_to_string(config)
        .ok()
        .and_then(|text| toml::from_str::<crate::config::Config>(&text).ok())
        .is_some_and(|file| !crate::config::key_field(&file, secret).is_empty());
    if in_file {
        return Source::File;
    }
    match keyring.get(&account(secret, config)) {
        Ok(Some(key)) if !key.is_empty() => Source::Keyring,
        _ => Source::None,
    }
}

/// Whether keys can go in a keyring here.
pub fn available(keyring: &dyn Keyring) -> Result<(), Unavailable> {
    keyring.get("runola:probe").map(|_| ())
}
