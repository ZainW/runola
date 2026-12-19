//! Where Runola keeps what isn't a meeting: the control socket and locks (in a private runtime
//! folder), and the assistants' activity log and window state (in the state folder).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// A folder only this user can enter, for the control socket and locks. Never a shared `/tmp`:
/// anyone could make a socket there first and hear what was meant for Runola.
pub fn runtime_dir() -> Result<PathBuf> {
    // Linux has a runtime folder per login. Elsewhere (macOS), a folder under the state folder:
    // the same path for every process of this user, which `$TMPDIR` isn't always.
    if cfg!(target_os = "linux") {
        // The login's runtime folder, found the same way whether or not this process was told
        // about it, so a CLI started without `XDG_RUNTIME_DIR` still finds the app.
        // SAFETY: getuid has no preconditions and cannot fail.
        let standard = PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() }));
        let told = std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()).map(PathBuf::from);
        if let Some(dir) = told.or_else(|| standard.is_dir().then_some(standard)) {
            return private_dir(&dir.join("runola"));
        }
    }
    private_dir(&state_dir()?.join("run"))
}

/// Where Runola keeps records about itself: `~/.local/state/runola` on Linux,
/// `~/Library/Application Support/runola` on macOS.
pub fn state_dir() -> Result<PathBuf> {
    let base = dirs::state_dir().or_else(dirs::data_dir).context("this system has no folder for app state")?;
    private_dir(&base.join("runola"))
}

pub fn socket_path() -> Result<PathBuf> {
    Ok(runtime_dir()?.join("runola.sock"))
}

pub fn window_state_path() -> Result<PathBuf> {
    Ok(state_dir()?.join("window.json"))
}

/// Where the window keeps whether the desktop was light or dark when it last ran.
pub fn appearance_path() -> Result<PathBuf> {
    Ok(state_dir()?.join("appearance.json"))
}

pub const DEFAULT_SIDEBAR_WIDTH: f32 = 300.0;

fn default_sidebar_width() -> f32 {
    DEFAULT_SIDEBAR_WIDTH
}

/// The window's last layout, in logical points.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowState {
    pub size: (f32, f32),
    pub sidebar_visible: bool,
    #[serde(default = "default_sidebar_width")]
    pub sidebar_width: f32,
    pub transcript_visible: bool,
    pub transcript_width: f32,
    pub meeting_uid: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct WindowFile {
    version: u32,
    #[serde(flatten)]
    state: WindowState,
}

impl WindowState {
    const VERSION: u32 = 1;

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let file: WindowFile = serde_json::from_slice(bytes).ok()?;
        (file.version == Self::VERSION).then_some(file.state)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let file = WindowFile { version: Self::VERSION, state: self.clone() };
        crate::fsx::write_atomic(path, &serde_json::to_vec(&file)?, true)
    }
}

/// Creates `dir` if needed and makes sure it is this user's alone. A folder someone else owns is
/// refused rather than used.
pub fn private_dir(dir: &Path) -> Result<PathBuf> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        // Private from the moment it exists, not only once checked.
        builder.mode(0o700);
    }
    builder.create(dir).with_context(|| format!("creating {}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let meta = std::fs::symlink_metadata(dir).with_context(|| format!("reading {}", dir.display()))?;
        if !meta.is_dir() {
            bail!("{} should be a folder", dir.display());
        }
        // SAFETY: geteuid has no preconditions and cannot fail.
        if meta.uid() != unsafe { libc::geteuid() } {
            bail!("{} belongs to another user, so Runola won't use it", dir.display());
        }
        if meta.mode() & 0o077 != 0 {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
                .with_context(|| format!("making {} private", dir.display()))?;
        }
    }
    Ok(dir.to_path_buf())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_private_dir_is_made_private_even_if_it_existed_open() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("a/b");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        private_dir(&dir).unwrap();
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn a_file_or_link_in_its_place_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("file");
        std::fs::write(&file, "").unwrap();
        assert!(private_dir(&file).is_err());
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(tmp.path(), &link).unwrap();
        assert!(private_dir(&link).is_err(), "a link could point anywhere");
    }
}
