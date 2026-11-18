//! Updating Runola from its published releases.
//!
//! The website serves the releases at <https://runola.wania.app/releases/>
//! (`scripts/mirror-release.sh` copies each GitHub release there). Its `latest.json` names the
//! newest version. Beside each version's archives is the `latest.json` the release workflow
//! made, with each platform's archive and its SHA-256, and `latest.json.sig`, an Ed25519
//! signature of it. Runola reads the newest version, checks that version's manifest against the
//! key it was built with, downloads its platform's archive, checks it against the manifest and
//! unpacks it into the state folder. [`install`] then puts it in place of the running copy.
//!
//! Only builds made by the release workflow (`RUNOLA_UPDATES` set when they were built) update
//! themselves; a build from a checkout updates from git.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use sha2::Digest as _;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Whether this build updates itself: only release builds do.
pub const ENABLED: bool = option_env!("RUNOLA_UPDATES").is_some();
/// Where releases are published.
pub const FEED: &str = "https://runola.wania.app/releases";
/// The release workflow's signing key: the public half of the `UPDATE_SIGNING_KEY` secret.
const PUBLIC_KEY: &str = include_str!("../update-key.hex");
/// The largest download read: the disk image is well under this.
const LARGEST: u64 = 1 << 30;

/// A newer release, checked and ready to download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// The archive's path in the feed: `v<version>/runola-<platform>.<tar.gz|dmg>`.
    path: String,
    sha256: String,
}

/// A release downloaded and unpacked, waiting to be put in place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staged {
    pub version: String,
    /// `Runola.app` on macOS; elsewhere the folder holding `runola` and `runola-cli`.
    payload: PathBuf,
}

impl Staged {
    /// A made-up update, for headless scenes: there is nothing to put in place.
    pub fn made_up(version: &str) -> Staged {
        Staged { version: version.into(), payload: PathBuf::new() }
    }
}

/// The top of the feed: only the version is read from it.
#[derive(Deserialize)]
struct Latest {
    version: String,
}

/// A version's signed manifest, as the release workflow wrote it.
#[derive(Deserialize)]
struct Manifest {
    version: String,
    assets: BTreeMap<String, Asset>,
}

#[derive(Deserialize)]
struct Asset {
    url: String,
    sha256: String,
}

/// Looks for a newer release than this one. `None` when this is the latest.
pub fn check() -> Result<Option<Release>> {
    let latest: Latest = serde_json::from_slice(&fetch("latest.json")?).context("the list of releases didn't read")?;
    if !newer(&latest.version, VERSION) {
        return Ok(None);
    }
    // A version is digits and dots (`newer` checked), so it is safe in a path.
    let folder = format!("v{}", latest.version);
    let signed = fetch(&format!("{folder}/latest.json"))?;
    let signature = fetch(&format!("{folder}/latest.json.sig"))?;
    verify(&signed, &signature)?;
    let manifest: Manifest = serde_json::from_slice(&signed).context("the release's manifest didn't read")?;
    ensure!(manifest.version == latest.version, "the release's manifest is for another version");
    let key = platform();
    let Some(asset) = manifest.assets.get(&key) else {
        bail!("Runola {} has no build for this computer ({key})", manifest.version);
    };
    let name = asset.url.rsplit('/').next().unwrap_or_default();
    ensure!(name == archive_name(&key), "the release's archive for {key} is oddly named: {name}");
    Ok(Some(Release {
        version: manifest.version,
        path: format!("{folder}/{name}"),
        sha256: asset.sha256.to_lowercase(),
    }))
}

/// Downloads a release, checks it against its manifest and unpacks it, ready for [`install`].
pub fn download(release: &Release) -> Result<Staged> {
    let archive = fetch(&release.path)?;
    ensure!(hex(&sha2::Sha256::digest(&archive)) == release.sha256, "the download didn't match its checksum");
    let dir = staging_root()?.join(&release.version);
    remove(&dir)?;
    std::fs::create_dir_all(&dir).with_context(|| format!("couldn't make {}", dir.display()))?;
    let file = dir.join(archive_name(&platform()));
    std::fs::write(&file, &archive).context("couldn't save the download")?;
    drop(archive);
    let payload = unpack(&file, &dir)?;
    let _ = std::fs::remove_file(&file);
    Ok(Staged { version: release.version.clone(), payload })
}

#[cfg(target_os = "macos")]
fn unpack(file: &Path, dir: &Path) -> Result<PathBuf> {
    let image = dir.join("image");
    run(Command::new("/usr/bin/hdiutil")
        .args(["attach", "-quiet", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint"])
        .arg(&image)
        .arg(file))
    .context("couldn't open the disk image")?;
    let app = dir.join("Runola.app");
    let copied = run(Command::new("/usr/bin/ditto").arg(image.join("Runola.app")).arg(&app));
    let _ = Command::new("/usr/bin/hdiutil").args(["detach", "-quiet"]).arg(&image).status();
    copied.context("couldn't copy Runola out of the disk image")?;
    Ok(app)
}

#[cfg(not(target_os = "macos"))]
fn unpack(file: &Path, dir: &Path) -> Result<PathBuf> {
    run(Command::new("tar").arg("-xzf").arg(file).arg("-C").arg(dir)).context("couldn't unpack the download")?;
    let bin = dir.join(format!("runola-{}", platform())).join("bin");
    ensure!(bin.join("runola").is_file(), "the download didn't hold Runola");
    Ok(bin)
}

/// Runs a program to its end, and says what it said if it failed.
fn run(command: &mut Command) -> Result<()> {
    let out = command.output().with_context(|| format!("couldn't run {:?}", command.get_program()))?;
    ensure!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(())
}

/// Reads a file from the feed. `RUNOLA_UPDATE_FEED` points elsewhere: another address, or a
/// folder laid out the same way, to try a release before it's published. What it serves must
/// still carry a valid signature.
fn fetch(path: &str) -> Result<Vec<u8>> {
    let feed = std::env::var("RUNOLA_UPDATE_FEED").ok().filter(|f| !f.is_empty());
    let feed = feed.as_deref().unwrap_or(FEED).trim_end_matches('/');
    if !feed.starts_with("https://") && !feed.starts_with("http://") {
        let file = Path::new(feed).join(path);
        return std::fs::read(&file).with_context(|| format!("couldn't read {}", file.display()));
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .user_agent(concat!("runola/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(600)))
        .build()
        .into();
    let response = agent.get(format!("{feed}/{path}")).call().context("couldn't reach the releases")?;
    match response.status().as_u16() {
        200 => {}
        404 if path == "latest.json" => bail!("no release is published yet"),
        status => bail!("the releases answered {status} for {path}"),
    }
    let mut body = Vec::new();
    response
        .into_body()
        .into_with_config()
        .limit(LARGEST)
        .reader()
        .read_to_end(&mut body)
        .context("the download was cut short")?;
    Ok(body)
}

/// Checks a manifest against the signature the release workflow made of it.
fn verify(manifest: &[u8], signature: &[u8]) -> Result<()> {
    use ed25519_dalek::{Signature, VerifyingKey};
    const BAD: &str = "the release's signature didn't check out";
    let key: [u8; 32] =
        unhex(PUBLIC_KEY.trim()).and_then(|k| k.try_into().ok()).expect("update-key.hex holds a 32-byte key");
    let key = VerifyingKey::from_bytes(&key).map_err(|_| anyhow::anyhow!(BAD))?;
    let Some(signature) = unhex(String::from_utf8_lossy(signature).trim()).and_then(|s| <[u8; 64]>::try_from(s).ok())
    else {
        bail!(BAD);
    };
    key.verify_strict(manifest, &Signature::from_bytes(&signature)).map_err(|_| anyhow::anyhow!(BAD))
}

/// Where downloads wait to be put in place.
fn staging_root() -> Result<PathBuf> {
    Ok(crate::paths::state_dir()?.join("updates"))
}

/// Clears what an earlier run downloaded: it is either in place by now or out of date.
pub fn clear_staged() {
    if let Ok(root) = staging_root() {
        let _ = std::fs::remove_dir_all(root);
    }
}

/// The manifest's name for this build: `macos-aarch64`, `linux-x86_64`…
fn platform() -> String {
    format!("{}-{}", if cfg!(target_os = "macos") { "macos" } else { "linux" }, std::env::consts::ARCH)
}

fn archive_name(key: &str) -> String {
    format!("runola-{key}.{}", if key.starts_with("macos") { "dmg" } else { "tar.gz" })
}

/// Whether `candidate` is a later `major.minor.patch` than `current`.
pub fn newer(candidate: &str, current: &str) -> bool {
    fn parts(v: &str) -> Option<(u64, u64, u64)> {
        let v = v.trim().trim_start_matches('v');
        if !v.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            return None;
        }
        let mut it = v.split('.').map(|p| p.parse::<u64>().ok());
        let parts = (it.next()??, it.next()??, it.next()??);
        it.next().is_none().then_some(parts)
    }
    matches!((parts(candidate), parts(current)), (Some(a), Some(b)) if a > b)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

// MARK: Putting it in place

/// The running program, found at launch: once it has been replaced, Linux reports its path
/// with " (deleted)" on the end.
static EXE: LazyLock<Option<PathBuf>> =
    LazyLock::new(|| std::env::current_exe().ok().and_then(|p| p.canonicalize().ok()));

/// Notes where the running program is, before anything can replace it. Call at launch.
pub fn remember_exe() {
    LazyLock::force(&EXE);
}

fn exe() -> Result<&'static Path> {
    EXE.as_deref().context("couldn't tell where Runola is running from")
}

/// Puts a downloaded release in place of the running copy. Whatever runs keeps running, as it
/// was; the new version starts next time.
pub fn install(staged: &Staged) -> Result<()> {
    let exe = exe()?;
    #[cfg(target_os = "macos")]
    let pairs = {
        let bundle = exe
            .ancestors()
            .nth(3)
            .filter(|b| b.extension().is_some_and(|e| e == "app"))
            .context("Runola isn't running from Runola.app, so it can't update itself")?;
        vec![(staged.payload.clone(), bundle.to_path_buf())]
    };
    #[cfg(not(target_os = "macos"))]
    let pairs = {
        // Both programs, where they were installed together. The command line runs this too.
        let bin = exe.parent().context("couldn't tell where Runola is installed")?;
        let name = exe.file_name().unwrap_or_default();
        ensure!(
            name == "runola" || name == "runola-cli",
            "Runola was installed as {}, so it can't update itself",
            exe.display()
        );
        ["runola", "runola-cli"]
            .into_iter()
            .filter(|name| bin.join(name).exists() && staged.payload.join(name).is_file())
            .map(|name| (staged.payload.join(name), bin.join(name)))
            .collect::<Vec<_>>()
    };
    for (new, target) in pairs {
        replace(&new, &target).map_err(|e| {
            let folder = target.parent().unwrap_or(Path::new("/")).display().to_string();
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                anyhow::anyhow!(
                    "Runola can't write to {folder}. Install {} from https://runola.wania.app instead",
                    staged.version
                )
            } else {
                anyhow::anyhow!("couldn't put the update in place: {e}")
            }
        })?;
    }
    Ok(())
}

/// Copies `new` beside `target`, then swaps it in with renames, so a failure part-way leaves
/// the old copy where it was.
fn replace(new: &Path, target: &Path) -> std::io::Result<()> {
    let parent = target.parent().ok_or_else(|| std::io::Error::other("no parent folder"))?;
    let name = target.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let incoming = parent.join(format!(".{name}.incoming"));
    let outgoing = parent.join(format!(".{name}.outgoing"));
    remove(&incoming)?;
    remove(&outgoing)?;
    if new.is_dir() {
        // ditto keeps the bundle's links, permissions and signature.
        let copied = Command::new("/usr/bin/ditto").arg(new).arg(&incoming).status()?.success();
        if !copied {
            let _ = remove(&incoming);
            return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "copy failed"));
        }
        std::fs::rename(target, &outgoing)?;
        if let Err(e) = std::fs::rename(&incoming, target) {
            let _ = std::fs::rename(&outgoing, target);
            return Err(e);
        }
        let _ = remove(&outgoing);
    } else {
        std::fs::copy(new, &incoming)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&incoming, std::fs::Permissions::from_mode(0o755))?;
        }
        // A rename over a running program is fine: the old one lives on until it exits.
        std::fs::rename(&incoming, target)?;
    }
    Ok(())
}

fn remove(path: &Path) -> std::io::Result<()> {
    let result = if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
    match result {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The variable that tells a restarted Runola which process to wait for. Rune's relaunch uses
/// the same one, and waits on it too.
const AFTER: &str = "RUNE_RELAUNCH_AFTER";

/// Starts the copy that was just put in place, with `args`, to take over once this process
/// exits ([`wait_for_previous`]). On macOS through Launch Services, as the Finder opens it.
pub fn start_installed(args: &[OsString]) -> Result<()> {
    let exe = exe()?;
    let pid = std::process::id().to_string();
    #[cfg(target_os = "macos")]
    if let Some(bundle) = exe.ancestors().nth(3).filter(|b| b.extension().is_some_and(|e| e == "app")) {
        return run(Command::new("/usr/bin/open")
            .arg("-n")
            .arg(bundle)
            .arg("--env")
            .arg(format!("{AFTER}={pid}"))
            .arg("--args")
            .args(args));
    }
    Command::new(exe)
        .args(args)
        .env(AFTER, pid)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(drop)
        .context("couldn't start the new version")
}

/// Started by [`start_installed`], waits (for at most 15 seconds) for the old Runola to exit,
/// so this one doesn't find it still answering and leave.
pub fn wait_for_previous() {
    let Some(pid) = std::env::var(AFTER).ok().and_then(|v| v.parse::<i32>().ok()) else { return };
    if pid as u32 == std::process::id() {
        return;
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    // SAFETY: signal 0 only asks whether the process exists.
    while unsafe { libc::kill(pid, 0) } == 0 && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers() {
        assert!(newer("0.10.0", "0.9.9"));
        assert!(newer("v1.0.0", "0.99.0"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("0.1.0", "0.2.0"));
        assert!(!newer("0.2", "0.1.0"));
        assert!(!newer("0.2.0-beta", "0.1.0"));
        assert!(!newer("+1.0.0", "0.1.0"), "nothing but digits and dots goes into a path");
    }

    #[test]
    fn the_key_is_32_bytes() {
        assert_eq!(unhex(PUBLIC_KEY.trim()).map(|k| k.len()), Some(32));
    }

    #[test]
    fn a_forged_manifest_is_refused() {
        assert!(verify(b"{\"version\":\"9.9.9\"}", "00".repeat(64).as_bytes()).is_err());
        assert!(verify(b"{}", b"not hex").is_err());
    }

    /// `RUNOLA_SIGNED=<file>`, with `<file>.sig` beside it signed as the release workflow signs.
    #[test]
    #[ignore]
    fn a_signed_file_verifies() {
        let path = std::env::var("RUNOLA_SIGNED").expect("RUNOLA_SIGNED");
        let data = std::fs::read(&path).unwrap();
        let signature = std::fs::read(format!("{path}.sig")).unwrap();
        verify(&data, &signature).unwrap();
        let mut tampered = data.clone();
        tampered.push(b' ');
        assert!(verify(&tampered, &signature).is_err());
    }

    #[test]
    fn archives_are_named_as_the_release_names_them() {
        assert_eq!(archive_name("macos-aarch64"), "runola-macos-aarch64.dmg");
        assert_eq!(archive_name("linux-x86_64"), "runola-linux-x86_64.tar.gz");
    }

    #[test]
    fn hex_round_trips() {
        assert_eq!(unhex(&hex(&[0, 1, 0xab, 0xff])), Some(vec![0, 1, 0xab, 0xff]));
        assert_eq!(unhex("abc"), None);
    }

    #[test]
    fn a_file_put_in_place_replaces_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let (new, target) = (dir.path().join("new"), dir.path().join("runola"));
        std::fs::write(&new, "new").unwrap();
        std::fs::write(&target, "old").unwrap();
        replace(&new, &target).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2, "nothing is left beside it");
    }
}
