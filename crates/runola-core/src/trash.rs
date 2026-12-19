//! Moving a meeting's folder to the operating system's trash, where it can still be recovered.

use std::path::{Path, PathBuf};

use anyhow::Result;

/// Moves `dir` to the trash, returning where it went when the trash says (macOS), so it can be
/// found there again.
#[cfg(target_os = "macos")]
pub fn to_trash(dir: &Path) -> Result<Option<PathBuf>> {
    use anyhow::Context;
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let path = dir.to_str().context("the folder's name isn't UTF-8")?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    let mut put = None;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, Some(&mut put))
        .map_err(|e| anyhow::anyhow!("{}", e.localizedDescription()))?;
    Ok(put.and_then(|url| url.path()).map(|path| PathBuf::from(path.to_string())))
}

/// Moves `dir` to the trash, which keeps where it came from.
#[cfg(not(target_os = "macos"))]
pub fn to_trash(dir: &Path) -> Result<Option<PathBuf>> {
    trash::delete(dir)?;
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn a_folder_moves_to_the_trash() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        let folder = tmp.path().join("2026-11-10 09.00 Call");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("meeting.json"), "{}").unwrap();
        let old = std::env::var_os("XDG_DATA_HOME");
        // SAFETY: the trash's folder is only read by this one test, which points it at its own
        // temporary folder and puts it back afterwards.
        unsafe { std::env::set_var("XDG_DATA_HOME", &data) };
        let moved = to_trash(&folder);
        // SAFETY: the same variable as above.
        unsafe {
            match old {
                Some(old) => std::env::set_var("XDG_DATA_HOME", old),
                None => std::env::remove_var("XDG_DATA_HOME"),
            }
        }
        let moved = moved.unwrap();
        assert!(!folder.exists(), "moved out of the library");
        assert!(moved.is_none(), "Linux's trash doesn't say where");
        let trashed = data.join("Trash/files/2026-11-10 09.00 Call/meeting.json");
        assert!(trashed.is_file(), "kept whole in the trash at {}", trashed.display());
    }
}
