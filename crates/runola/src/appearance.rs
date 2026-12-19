//! Whether the desktop is light or dark, kept from one run to the next. On Linux that answer
//! comes from the settings portal over D-Bus, and without the last run's answer the window
//! waits for it, up to a tenth of a second, before it can draw anything. With it the first
//! frame is drawn at once in the colours the window had when it closed. If the desktop changed
//! its mind in between, the portal's answer redraws the window when it comes.

use std::io::Read;
use std::path::{Path, PathBuf};

use rune::Appearance;
use serde_json::{Value, json};

const MAX_BYTES: u64 = 256;
const VERSION: u64 = 1;

fn load(path: &Path) -> Option<Appearance> {
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    let kept: Value = serde_json::from_slice(&bytes).ok()?;
    if kept["version"].as_u64() != Some(VERSION) {
        return None;
    }
    // Neither light nor dark is an answer too: some desktops give none.
    let dark = match &kept["dark"] {
        Value::Null => None,
        Value::Bool(dark) => Some(*dark),
        _ => return None,
    };
    Some(Appearance { dark, reduced_motion: kept["reduced_motion"].as_bool()? })
}

fn save(path: &Path, seen: Appearance) {
    let kept = json!({ "version": VERSION, "dark": seen.dark, "reduced_motion": seen.reduced_motion });
    if let Err(e) = runola_core::fsx::write_atomic(path, kept.to_string().as_bytes(), true) {
        // The next launch waits for the portal as a first launch does.
        log::warn!("couldn't keep the desktop's appearance for the next launch: {e:#}");
    }
}

/// Tells Rune what the last run saw, and keeps what this one sees. Call before the window is
/// made. Without a path (a headless render, a test) nothing is read or written.
pub fn remember(path: Option<PathBuf>) {
    let Some(path) = path else { return };
    rune::last_appearance(load(&path), move |seen| save(&path, seen));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_one_run_saw_the_next_starts_with() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("appearance.json");
        assert_eq!(load(&path), None, "a first launch has nothing to go on");
        for seen in [
            Appearance { dark: Some(true), reduced_motion: false },
            Appearance { dark: Some(false), reduced_motion: true },
            Appearance { dark: None, reduced_motion: false },
        ] {
            save(&path, seen);
            assert_eq!(load(&path), Some(seen));
        }
    }

    #[test]
    fn a_file_that_makes_no_sense_is_a_first_launch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("appearance.json");
        for junk in [&b"{"[..], br#"{"version":2,"dark":true,"reduced_motion":false}"#, &[b' '; 4096][..]] {
            std::fs::write(&path, junk).unwrap();
            assert_eq!(load(&path), None);
        }
    }
}
