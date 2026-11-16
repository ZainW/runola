//! Files written so a reader only ever sees the whole old version or the whole new one, and
//! locks that keep two writers (threads or processes) from taking turns half-way.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result};

/// Replaces `path` with `contents`: written in full to a temporary file of its own beside it,
/// flushed to disk, then renamed over the old one, and the folder flushed too, so a crash or
/// power cut leaves one version or the other, never a mix. Writers at the same moment each have
/// their own temporary file, so the last rename wins whole.
///
/// `private` makes the file readable by this user only from the moment it exists, for files
/// that may hold keys. Otherwise it gets the usual permissions, like any file you save.
pub fn write_atomic(path: &Path, contents: &[u8], private: bool) -> Result<()> {
    let (tmp, mut file) = create_beside(path, private)?;
    let written = (|| -> Result<()> {
        file.write_all(contents).with_context(|| format!("writing {}", tmp.display()))?;
        file.sync_all().with_context(|| format!("flushing {} to disk", tmp.display()))?;
        drop(file);
        fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
        return written;
    }
    sync_dir(path.parent().unwrap_or(Path::new(".")));
    Ok(())
}

/// A temporary file beside `path`, hidden and named for this process and moment, made new so
/// it can't be anyone else's.
pub fn create_beside(path: &Path, private: bool) -> Result<(PathBuf, File)> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    loop {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        let tmp = dir.join(format!(
            ".{name}.{}-{}-{nanos:08x}{TEMP_SUFFIX}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if private {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        #[cfg(not(unix))]
        let _ = private;
        match options.open(&tmp) {
            Ok(file) => return Ok((tmp, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).with_context(|| format!("creating {}", tmp.display())),
        }
    }
}

/// How the temporary files [`write_atomic`] makes end, so ones left by a crash can be found.
pub const TEMP_SUFFIX: &str = ".runola-tmp";

/// Flushes a folder's list of files, so a rename in it survives a power cut. Where folders
/// can't be opened for this (not Unix), the rename is as durable as the system makes it.
pub fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(dir) = File::open(dir) {
        let _ = dir.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Removes temporary files a crashed writer left in `dir`, if they are older than `age`: a
/// younger one may still be someone's write in progress.
pub fn sweep_temp_files(dir: &Path, age: std::time::Duration) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with('.') && name.ends_with(TEMP_SUFFIX)) {
            continue;
        }
        let old = entry.metadata().and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|e| e >= age));
        if old {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// An exclusive lock on a file, let go when dropped. Separate opens of the file exclude each
/// other, between threads of one process as much as between processes.
pub struct Lock(#[allow(dead_code)] File);

impl Lock {
    fn open(path: &Path) -> Result<File> {
        let mut options = OpenOptions::new();
        options.create(true).truncate(false).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path).with_context(|| format!("opening {}", path.display()))
    }

    /// Waits for the lock.
    pub fn wait(path: &Path) -> Result<Lock> {
        let file = Self::open(path)?;
        file.lock().with_context(|| format!("locking {}", path.display()))?;
        Ok(Lock(file))
    }

    /// The lock if nobody has it, else `None` at once.
    pub fn try_now(path: &Path) -> Result<Option<Lock>> {
        let file = Self::open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Lock(file))),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(e)) => Err(e).with_context(|| format!("locking {}", path.display())),
        }
    }
}

/// A SHA-256 of `fields` under `domain`, in hex, for keys that must change whenever anything
/// that went into them does: each field is prefixed with its length, so no two lists of fields
/// run together into the same bytes, and `domain` keeps one kind of key from matching another.
pub fn digest(domain: &str, fields: &[&[u8]]) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for field in std::iter::once(domain.as_bytes()).chain(fields.iter().copied()) {
        hash.update((field.len() as u64).to_le_bytes());
        hash.update(field);
    }
    hex(&hash.finalize())
}

/// The SHA-256 of a whole file, read in pieces, in hex.
pub fn digest_file(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 16];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => hash.update(&buffer[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }
    Ok(hex(&hash.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// FNV-1a: a hash that is the same in every build and every process, for telling versions of
/// a file apart and naming locks. Not for anything an attacker chooses.
pub fn fnv1a(bytes: &[u8]) -> u64 {
    fnv1a_more(0xcbf2_9ce4_8422_2325, bytes)
}

/// [`fnv1a`] carried on from an earlier `hash`, for hashing in pieces.
pub fn fnv1a_more(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writers_at_once_never_fail_or_mix() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("notes.md");
        let payloads: Vec<String> = (0..8).map(|i| format!("writer {i}\n").repeat(10_000)).collect();
        let failures = std::sync::atomic::AtomicUsize::new(0);
        let gate = std::sync::Barrier::new(payloads.len());
        std::thread::scope(|scope| {
            for payload in &payloads {
                let (path, gate, failures, payloads) = (&path, &gate, &failures, &payloads);
                scope.spawn(move || {
                    gate.wait();
                    for _ in 0..50 {
                        if write_atomic(path, payload.as_bytes(), false).is_err() {
                            failures.fetch_add(1, Ordering::Relaxed);
                        }
                        // Whatever a reader finds is one writer's whole text.
                        let read = fs::read_to_string(path).unwrap();
                        assert!(payloads.contains(&read), "a mix of writers: {} bytes", read.len());
                    }
                });
            }
        });
        assert_eq!(failures.load(Ordering::Relaxed), 0);
        let left: Vec<_> = fs::read_dir(tmp.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["notes.md"], "no temporary files are left behind");
    }

    #[test]
    fn private_files_are_private_and_old_leftovers_are_swept() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        write_atomic(&path, b"key = 1", true).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);

        let (left, _) = create_beside(&path, false).unwrap();
        sweep_temp_files(tmp.path(), std::time::Duration::from_secs(3600));
        assert!(left.exists(), "a young one may still be being written");
        sweep_temp_files(tmp.path(), std::time::Duration::ZERO);
        assert!(!left.exists() && path.exists(), "an old one goes, and nothing else");
    }
}
