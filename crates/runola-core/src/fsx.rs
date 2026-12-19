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
/// `Ok` means the new version is on disk. An error from flushing the folder comes after the
/// rename: the new version is in place and readers see it, but it may not survive a power cut,
/// and the error says so.
///
/// `private` makes the file readable by this user only from the moment it exists, for files
/// that may hold keys. Otherwise it gets the usual permissions, like any file you save.
pub fn write_atomic(path: &Path, contents: &[u8], private: bool) -> Result<()> {
    replace_checked(path, contents, private, || Ok(()))?;
    sync_replacement(path)
}

/// Stages and flushes the contents, then verifies and replaces the destination. The caller
/// still needs to flush the directory with [`sync_replacement`].
pub(crate) fn replace_checked(
    path: &Path,
    contents: &[u8],
    private: bool,
    verify: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let (tmp, mut file) = create_beside(path, private)?;
    let written = (|| -> Result<()> {
        file.write_all(contents).with_context(|| format!("writing {}", tmp.display()))?;
        file.sync_all().with_context(|| format!("flushing {} to disk", tmp.display()))?;
        drop(file);
        verify()?;
        fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

pub(crate) fn sync_replacement(path: &Path) -> Result<()> {
    sync_dir(path.parent().unwrap_or(Path::new("."))).with_context(|| {
        format!("{} was replaced, but may not survive a power cut: its folder couldn't be flushed", path.display())
    })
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

#[cfg(all(unix, any(test, feature = "test-notes-io")))]
thread_local! {
    /// The error the next [`sync_dir`] on this thread fails with, as an OS error number.
    pub(crate) static FAIL_DIR_SYNC: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
}

#[cfg(all(unix, feature = "test-notes-io"))]
#[doc(hidden)]
pub fn fail_next_dir_sync() {
    FAIL_DIR_SYNC.with(|fail| fail.set(Some(libc::EIO)));
}

/// Flushes a folder's list of files, so a rename in it survives a power cut. A file system
/// that says it doesn't flush folders (`EINVAL`, `ENOTSUP`: some network and FUSE ones) makes
/// a rename as durable as it can, and that is not an error; anything else, `EIO` above all, is.
/// Off Unix, folders can't be opened for this, and the rename is as durable as the system
/// makes it.
pub fn sync_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        #[cfg(any(test, feature = "test-notes-io"))]
        if let Some(code) = FAIL_DIR_SYNC.with(|fail| fail.take()) {
            return unsupported_or(std::io::Error::from_raw_os_error(code), dir);
        }
        let folder = File::open(dir).with_context(|| format!("opening {} to flush it", dir.display()))?;
        match folder.sync_all() {
            Ok(()) => Ok(()),
            Err(e) => unsupported_or(e, dir),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Ok(())
    }
}

#[cfg(unix)]
fn unsupported_or(error: std::io::Error, dir: &Path) -> Result<()> {
    match error.raw_os_error() {
        Some(libc::EINVAL | libc::ENOTSUP) => Ok(()),
        #[allow(unreachable_patterns)] // The same number as ENOTSUP on Linux, not everywhere.
        Some(libc::EOPNOTSUPP) => Ok(()),
        _ => Err(error).with_context(|| format!("flushing {}", dir.display())),
    }
}

/// Removes temporary files a crashed writer left in `dir`, if they are older than `age` and
/// the process that made them (named in the file's name) is gone: an old one whose writer is
/// still running may be a slow write in progress.
pub fn sweep_temp_files(dir: &Path, age: std::time::Duration) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with('.') && name.ends_with(TEMP_SUFFIX)) {
            continue;
        }
        if writer_of(&name).is_some_and(process_alive) {
            continue;
        }
        let old = entry.metadata().and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|e| e >= age));
        if old {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// The process that made a temporary file, from its name: `.<name>.<pid>-<n>-<nanos>.runola-tmp`.
fn writer_of(temp: &str) -> Option<u32> {
    let stem = temp.strip_suffix(TEMP_SUFFIX)?;
    let (_, tail) = stem.rsplit_once('.')?;
    tail.split('-').next()?.parse().ok()
}

/// Whether a process is running, as far as this user can tell. One that can't be asked about
/// (another user's) counts as running.
pub fn process_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        let Ok(pid) = libc::pid_t::try_from(pid) else { return false };
        // SAFETY: signal 0 checks the process exists, sending nothing.
        let alive = unsafe { libc::kill(pid, 0) } == 0;
        alive || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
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
pub(crate) mod tests {
    use super::*;

    #[cfg(unix)]
    pub(crate) use super::FAIL_DIR_SYNC;

    #[test]
    fn a_folder_that_cant_be_flushed_is_an_error_after_the_new_version_is_in_place() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("notes.md");
        write_atomic(&path, b"old", false).unwrap();
        FAIL_DIR_SYNC.with(|fail| fail.set(Some(libc::EIO)));
        let error = format!("{:#}", write_atomic(&path, b"new", false).unwrap_err());
        assert!(error.contains("may not survive a power cut") && error.contains("Input/output error"), "{error}");
        assert_eq!(fs::read(&path).unwrap(), b"new", "the rename had happened; the error says so");
        // A file system that doesn't flush folders at all isn't failing.
        for unsupported in [libc::EINVAL, libc::ENOTSUP] {
            FAIL_DIR_SYNC.with(|fail| fail.set(Some(unsupported)));
            write_atomic(&path, b"newer", false).unwrap();
        }
        assert!(sync_dir(&tmp.path().join("gone")).is_err(), "a folder that can't be opened isn't flushed");
    }

    #[test]
    fn an_old_temporary_file_whose_writer_still_runs_is_left_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("notes.md");
        let (mine, _) = create_beside(&path, false).unwrap();
        assert_eq!(writer_of(&mine.file_name().unwrap().to_string_lossy()), Some(std::process::id()));
        let crashed = tmp.path().join(format!(".notes.md.999999999-0-0000beef{TEMP_SUFFIX}"));
        fs::write(&crashed, b"half").unwrap();
        sweep_temp_files(tmp.path(), std::time::Duration::ZERO);
        assert!(mine.exists(), "this process is still running, maybe still writing it");
        assert!(!crashed.exists(), "its writer is gone");
    }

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

        // Left by a writer that has gone.
        let left = tmp.path().join(format!(".config.toml.999999999-3-00000001{TEMP_SUFFIX}"));
        fs::write(&left, b"half").unwrap();
        sweep_temp_files(tmp.path(), std::time::Duration::from_secs(3600));
        assert!(left.exists(), "a young one may still be being written");
        sweep_temp_files(tmp.path(), std::time::Duration::ZERO);
        assert!(!left.exists() && path.exists(), "an old one goes, and nothing else");
    }
}
