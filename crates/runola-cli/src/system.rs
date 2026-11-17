//! Runola's place in the system: starting at login, and `runola` on the PATH. Both are off
//! until you turn them on, from Settings or from here.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// The program to run for the service and the command line: the app, not the old
/// `runola-cli` alias.
fn app() -> Result<PathBuf> {
    let binary = crate::service::app_binary().context("can't find the Runola app")?;
    Ok(std::fs::canonicalize(&binary).unwrap_or(binary))
}

/// The app bundle a program is in, on macOS.
pub fn bundle(binary: &Path) -> Option<PathBuf> {
    binary.ancestors().find(|dir| dir.extension().is_some_and(|ext| ext == "app")).map(PathBuf::from)
}

/// Where the login item lives: the XDG autostart entry, or on macOS the launch agent an
/// unbundled Runola writes. A bundled Runola on macOS registers with the system instead, and
/// keeps its agent inside the app (`Contents/Library/LaunchAgents`).
pub fn autostart_file() -> Result<PathBuf> {
    if cfg!(target_os = "macos") {
        Ok(dirs::home_dir().context("no home folder")?.join("Library/LaunchAgents/com.zain.runola.plist"))
    } else {
        let config = match std::env::var_os("XDG_CONFIG_HOME").filter(|dir| !dir.is_empty()) {
            Some(dir) => PathBuf::from(dir),
            None => dirs::home_dir().context("no home folder")?.join(".config"),
        };
        Ok(config.join("autostart/com.zain.runola.desktop"))
    }
}

pub fn autostart_enabled() -> bool {
    #[cfg(target_os = "macos")]
    if let Some(on) = login_item::enabled() {
        return on;
    }
    autostart_file().is_ok_and(|file| file.is_file())
}

/// Whether starting at login is turned on but waits for you to allow it, in System Settings,
/// Login Items. Only macOS asks.
pub fn autostart_needs_approval() -> bool {
    #[cfg(target_os = "macos")]
    return login_item::needs_approval();
    #[cfg(not(target_os = "macos"))]
    false
}

/// Opens the system's list of login items, where starting at login is allowed. macOS only.
pub fn open_login_items() {
    #[cfg(target_os = "macos")]
    login_item::open_settings();
}

/// Starts Runola with no window at login, or stops doing so.
pub fn set_autostart(on: bool) -> Result<()> {
    #[cfg(target_os = "macos")]
    if login_item::available() {
        // The launch agent earlier versions wrote would start a second Runola.
        remove_old_launch_agent()?;
        return login_item::set(on);
    }
    let file = autostart_file()?;
    if !on {
        match std::fs::remove_file(&file) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e).with_context(|| format!("removing {}", file.display())),
        }
    }
    let binary = app()?;
    let text = if cfg!(target_os = "macos") { launch_agent(&binary) } else { desktop_entry(&binary) };
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::write(&file, text).with_context(|| format!("writing {}", file.display()))
}

/// Takes away the launch agent an earlier Runola wrote into `~/Library/LaunchAgents`, if it is
/// Runola's. One someone else wrote under that name is left alone.
#[cfg(target_os = "macos")]
fn remove_old_launch_agent() -> Result<()> {
    let file = autostart_file()?;
    let Ok(text) = std::fs::read_to_string(&file) else { return Ok(()) };
    if !text.contains("<string>com.zain.runola</string>") {
        return Ok(());
    }
    std::fs::remove_file(&file).with_context(|| format!("removing {}", file.display()))
}

/// Starting at login on macOS, through ServiceManagement: a launch agent that ships inside the
/// app and runs `Runola service`, so it starts with no window. Registering shows Runola in
/// System Settings, Login Items, where it can be turned off again.
#[cfg(target_os = "macos")]
mod login_item {
    use anyhow::{Result, anyhow, bail};
    use objc2::rc::Retained;
    use objc2_foundation::NSString;
    use objc2_service_management::{SMAppService, SMAppServiceStatus};

    /// The agent's file name in `Runola.app/Contents/Library/LaunchAgents`.
    pub const PLIST: &str = "com.zain.runola.agent.plist";

    /// Only an app bundle can register; `runola` run from a build folder can't.
    pub fn available() -> bool {
        std::env::current_exe()
            .ok()
            .and_then(|exe| std::fs::canonicalize(exe).ok())
            .and_then(|exe| super::bundle(&exe))
            .is_some_and(|app| app.join("Contents/Library/LaunchAgents").join(PLIST).is_file())
    }

    fn service() -> Retained<SMAppService> {
        // SAFETY: a plain class method taking a string, callable from any thread.
        unsafe { SMAppService::agentServiceWithPlistName(&NSString::from_str(PLIST)) }
    }

    fn status() -> SMAppServiceStatus {
        // SAFETY: reads the service's registration; callable from any thread.
        unsafe { service().status() }
    }

    /// `None` where this Runola can't register, so the file-based answer counts.
    pub fn enabled() -> Option<bool> {
        if !available() {
            return None;
        }
        let status = status();
        Some(status == SMAppServiceStatus::Enabled || status == SMAppServiceStatus::RequiresApproval)
    }

    pub fn needs_approval() -> bool {
        available() && status() == SMAppServiceStatus::RequiresApproval
    }

    pub fn set(on: bool) -> Result<()> {
        let service = service();
        // SAFETY: registering and unregistering are synchronous and thread-safe.
        let result = unsafe {
            match on {
                true if service.status() == SMAppServiceStatus::Enabled => return Ok(()),
                true => service.registerAndReturnError(),
                false if service.status() == SMAppServiceStatus::NotRegistered => return Ok(()),
                false => service.unregisterAndReturnError(),
            }
        };
        if let Err(error) = result {
            // Turned off in System Settings: registering again leaves it waiting for approval,
            // which is not a failure.
            if on && unsafe { service.status() } == SMAppServiceStatus::RequiresApproval {
                return Ok(());
            }
            bail!("{}", error.localizedDescription());
        }
        if unsafe { service.status() } == SMAppServiceStatus::NotFound {
            return Err(anyhow!("macOS can't find Runola's login item; move Runola to Applications and try again"));
        }
        Ok(())
    }

    pub fn open_settings() {
        // SAFETY: opens System Settings; no arguments.
        unsafe { SMAppService::openSystemSettingsLoginItems() }
    }
}

/// An XDG autostart entry. `Exec` quotes the path as the desktop entry spec asks.
fn desktop_entry(binary: &Path) -> String {
    let path = binary.display().to_string();
    let quoted = if path.contains([' ', '"', '\\', '`', '$']) {
        format!("\"{}\"", path.replace('\\', "\\\\").replace('"', "\\\"").replace('`', "\\`").replace('$', "\\$"))
    } else {
        path
    };
    format!(
        "[Desktop Entry]\nType=Application\nName=Runola\nComment=Runola in the background, for hotkeys, the tray and assistants\nExec={quoted} service\nIcon=com.zain.runola\nTerminal=false\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n"
    )
}

/// A launch agent that opens the app through Launch Services, so macOS treats it as Runola
/// when it asks for the microphone.
fn launch_agent(binary: &Path) -> String {
    let arguments: Vec<String> = match bundle(binary) {
        Some(app) => vec![
            "/usr/bin/open".into(),
            "-g".into(),
            "-a".into(),
            app.display().to_string(),
            "--args".into(),
            "service".into(),
        ],
        None => vec![binary.display().to_string(), "service".into()],
    };
    let escape = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let arguments: String = arguments.iter().map(|a| format!("\t\t<string>{}</string>\n", escape(a))).collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\t<key>Label</key>\n\t<string>com.zain.runola</string>\n\t<key>ProgramArguments</key>\n\t<array>\n{arguments}\t</array>\n\t<key>RunAtLoad</key>\n\t<true/>\n</dict>\n</plist>\n"
    )
}

/// Where `runola` goes on the PATH.
pub fn cli_link() -> Result<PathBuf> {
    Ok(dirs::home_dir().context("no home folder")?.join(".local/bin/runola"))
}

/// Whether `runola` on the PATH is this Runola.
pub fn cli_installed() -> bool {
    let (Ok(link), Ok(app)) = (cli_link(), app()) else { return false };
    std::fs::canonicalize(&link).is_ok_and(|target| target == app)
}

/// Whether Runola may put `runola` on the PATH, or take it off: nothing is there yet, or what
/// is there is Runola's own link. A program the installer put there is left to the installer.
pub fn cli_offered() -> bool {
    let Ok(link) = cli_link() else { return false };
    match std::fs::symlink_metadata(&link) {
        Err(_) => true,
        Ok(meta) => meta.file_type().is_symlink() && cli_installed(),
    }
}

/// Whether the folder `runola` goes in is on the PATH.
pub fn cli_dir_on_path() -> bool {
    let Ok(link) = cli_link() else { return false };
    let dir = link.parent().map(Path::to_path_buf).unwrap_or_default();
    std::env::var_os("PATH").is_some_and(|paths| std::env::split_paths(&paths).any(|p| p == dir))
}

/// Links `runola` in `~/.local/bin` to this Runola, or takes the link away. Never touches a
/// `runola` there that is something else.
pub fn set_cli(on: bool) -> Result<()> {
    let link = cli_link()?;
    let app = app()?;
    let existing = std::fs::symlink_metadata(&link).ok();
    if !on {
        return match existing {
            None => Ok(()),
            Some(meta) if meta.file_type().is_symlink() && std::fs::canonicalize(&link).is_ok_and(|t| t == app) => {
                std::fs::remove_file(&link).with_context(|| format!("removing {}", link.display()))
            }
            Some(_) => bail!("{} isn't a link Runola made, so it's left alone", crate::term::tilde(&link)),
        };
    }
    match existing {
        Some(_) if std::fs::canonicalize(&link).is_ok_and(|t| t == app) => return Ok(()),
        Some(meta) if !meta.file_type().is_symlink() => {
            bail!("{} is already there and isn't a link to this Runola; move it first", crate::term::tilde(&link))
        }
        // A link to another Runola, or to anything else, is someone's choice.
        Some(_) if std::fs::metadata(&link).is_ok() => {
            bail!("{} links to something else already; move it first", crate::term::tilde(&link))
        }
        // A link to nothing any more is left over.
        Some(_) => std::fs::remove_file(&link).with_context(|| format!("replacing {}", link.display()))?,
        None => {}
    }
    if let Some(dir) = link.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&app, &link).with_context(|| format!("linking {}", link.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_with_spaces_is_quoted_for_autostart() {
        let entry = desktop_entry(Path::new("/home/me/My Apps/runola"));
        assert!(entry.contains("Exec=\"/home/me/My Apps/runola\" service\n"), "{entry}");
        assert!(desktop_entry(Path::new("/usr/bin/runola")).contains("Exec=/usr/bin/runola service\n"));
    }

    #[test]
    fn a_launch_agent_goes_through_launch_services_for_a_bundle() {
        let plist = launch_agent(Path::new("/Applications/Runola.app/Contents/MacOS/Runola"));
        assert!(
            plist.contains("<string>/usr/bin/open</string>")
                && plist.contains("<string>/Applications/Runola.app</string>")
        );
        assert!(plist.contains("<string>service</string>") && plist.contains("<key>RunAtLoad</key>"));
        let bare = launch_agent(Path::new("/opt/a&b/runola"));
        assert!(bare.contains("<string>/opt/a&amp;b/runola</string>"), "{bare}");
    }
}
