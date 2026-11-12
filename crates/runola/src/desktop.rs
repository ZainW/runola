//! Life outside the window: a control socket (so a hotkey can start and stop recording), a tray
//! icon, and desktop notifications.

use std::sync::OnceLock;
use std::time::Duration;

use rune::AppHandle;
use runola_core::control::{self, Reply, Request};

use crate::app::App;

/// What can be asked of a running Runola from outside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Start recording, or stop and write up if already recording.
    Toggle,
    Start,
    Stop,
    Show,
    Quit,
}

impl Command {
    pub const ALL: [Command; 5] = [Command::Toggle, Command::Start, Command::Stop, Command::Show, Command::Quit];

    pub fn name(self) -> &'static str {
        match self {
            Command::Toggle => "toggle",
            Command::Start => "start",
            Command::Stop => "stop",
            Command::Show => "show",
            Command::Quit => "quit",
        }
    }

    pub fn parse(name: &str) -> Option<Command> {
        Command::ALL.into_iter().find(|c| c.name() == name.trim())
    }

    /// The command a `--flag` on the command line stands for.
    pub fn from_flag(arg: &str) -> Option<Command> {
        arg.strip_prefix("--").and_then(Command::parse)
    }

    /// The request that carries it to a Runola that is already running.
    pub fn request(self) -> Request {
        match self {
            Command::Toggle => Request::Toggle { origin: None },
            Command::Start => Request::Start { title: None, origin: None },
            Command::Stop => Request::Stop { origin: None },
            Command::Show => Request::Show { meeting: None },
            Command::Quit => Request::Quit,
        }
    }
}

static HANDLE: OnceLock<AppHandle<App>> = OnceLock::new();

/// Remembers the app, so commands from outside can reach it.
pub fn install(handle: AppHandle<App>) {
    let _ = HANDLE.set(handle);
}

/// Carries a command out in the running app.
pub fn run(command: Command) {
    let Some(handle) = HANDLE.get() else { return };
    match command {
        Command::Show => handle.open(),
        Command::Quit => handle.quit(),
        Command::Toggle | Command::Start | Command::Stop => handle.update(move |s: &mut App, _| {
            let recording = s.live.is_some();
            match command {
                Command::Start | Command::Toggle if !recording => s.start(),
                Command::Stop | Command::Toggle if recording => s.stop(),
                _ => {}
            }
        }),
    }
}

/// Starts answering the command line, hotkeys and assistants. Call once, after checking no
/// other Runola answers.
pub fn listen() -> anyhow::Result<()> {
    control::serve(answer)?;
    Ok(())
}

/// Whether `listen` failed because another Runola already answers.
pub fn another_is_running(e: &anyhow::Error) -> bool {
    e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::AddrInUse)
}

/// How long a request may wait for the app to get to it.
const ANSWER_WITHIN: Duration = Duration::from_secs(15);

/// Carries out a request from outside, on the app's own thread, and says how it went.
fn answer(request: Request) -> Reply {
    let Some(handle) = HANDLE.get() else { return Reply::error("Runola is still starting") };
    match request {
        Request::Ping => Reply::ok(),
        Request::Quit => {
            handle.quit();
            Reply::ok()
        }
        Request::Show { meeting } => {
            let reply = ask(handle, move |s| match meeting {
                Some(query) => s.service_show(&query),
                None => Reply::ok(),
            });
            handle.open();
            reply
        }
        Request::Status => ask(handle, |s| Reply { status: Some(s.service_status()), ..Reply::ok() }),
        Request::Toggle { origin } => ask(handle, move |s| match s.live.is_some() {
            true => s.service_stop(origin),
            false => s.service_start(None, origin),
        }),
        Request::Start { title, origin } => ask(handle, move |s| s.service_start(title, origin)),
        Request::Stop { origin } => ask(handle, move |s| s.service_stop(origin)),
        Request::WriteUp { meeting, again } => ask(handle, move |s| s.service_write_up(&meeting, again)),
        Request::RewriteNotes { meeting } => ask(handle, move |s| s.service_rewrite(&meeting)),
        Request::SetTitle { meeting, title } => ask(handle, move |s| s.service_retitle(&meeting, &title)),
        Request::Changed { meeting } => ask(handle, move |s| s.service_changed(&meeting)),
    }
}

/// Runs `f` on the app's thread and waits for what it says.
fn ask(handle: &AppHandle<App>, f: impl FnOnce(&mut App) -> Reply + Send + 'static) -> Reply {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    handle.update(move |s: &mut App, _| {
        let _ = tx.send(f(s));
    });
    rx.recv_timeout(ANSWER_WITHIN).unwrap_or_else(|_| Reply::error("Runola didn't answer in time"))
}

/// Does slow work (running another program, say) off the app's thread, then lands its result on
/// the app's thread. Without a running app (tests, headless scenes) it all happens at once.
pub fn in_background<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    land: impl FnOnce(&mut App, T) + Send + 'static,
) -> Option<impl FnOnce(&mut App)> {
    let Some(handle) = HANDLE.get().cloned() else {
        let done = work();
        return Some(move |s: &mut App| land(s, done));
    };
    std::thread::spawn(move || {
        let done = work();
        handle.update(move |s: &mut App, _| land(s, done));
    });
    None
}

/// Whether the window is on screen.
pub fn window_showing() -> bool {
    HANDLE.get().is_some_and(|handle| handle.is_visible())
}

/// Posts a desktop notification, with one button if `action` is given. Pressing the button (or
/// the notification itself) runs the command. Does nothing where `notify-send` is missing.
pub fn notify(summary: &str, body: &str, action: Option<(&str, Command)>) {
    // Only a running app posts notifications; tests and headless renders have no handle.
    if HANDLE.get().is_none() {
        return;
    }
    if cfg!(target_os = "macos") {
        // No button here: the words reach AppleScript as arguments, never as script text.
        let script = [
            "-e",
            "on run argv",
            "-e",
            "display notification (item 2 of argv) with title (item 1 of argv)",
            "-e",
            "end run",
        ];
        let _ = std::process::Command::new("osascript").args(script).arg(summary).arg(body).spawn();
        return;
    }
    if !cfg!(target_os = "linux") {
        return;
    }
    let (summary, body) = (summary.to_string(), body.to_string());
    let action = action.map(|(label, command)| (label.to_string(), command));
    let _ = std::thread::Builder::new().name("runola-notify".into()).spawn(move || {
        let mut send = std::process::Command::new("notify-send");
        send.args(["--app-name=Runola", "--icon=audio-input-microphone"]);
        if let Some((label, _)) = &action {
            // With an action, notify-send waits and prints which one was chosen.
            send.arg(format!("--action=default={label}")).arg("--expire-time=20000");
        }
        let Ok(output) = send.arg(&summary).arg(&body).output() else { return };
        if let Some((_, command)) = action
            && String::from_utf8_lossy(&output.stdout).trim() == "default"
        {
            run(command);
        }
    });
}

#[cfg(target_os = "linux")]
pub use tray::Tray;

#[cfg(target_os = "linux")]
mod tray {
    use ksni::blocking::TrayMethods;
    use ksni::menu::{MenuItem, StandardItem};

    use super::{Command, run};

    struct Icon {
        recording: bool,
    }

    impl ksni::Tray for Icon {
        fn id(&self) -> String {
            "com.zain.runola".into()
        }

        fn title(&self) -> String {
            "Runola".into()
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            vec![disc(22, self.recording), disc(44, self.recording)]
        }

        fn tool_tip(&self) -> ksni::ToolTip {
            let title = if self.recording { "Runola is recording" } else { "Runola" };
            ksni::ToolTip { title: title.into(), ..Default::default() }
        }

        /// A click shows the window.
        fn activate(&mut self, _x: i32, _y: i32) {
            run(Command::Show);
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            let item = |label: &str, command: Command| -> MenuItem<Self> {
                StandardItem { label: label.into(), activate: Box::new(move |_| run(command)), ..Default::default() }
                    .into()
            };
            vec![
                if self.recording {
                    item("Stop and Write Notes", Command::Stop)
                } else {
                    item("New Meeting", Command::Start)
                },
                MenuItem::Separator,
                item("Show Runola", Command::Show),
                item("Quit Runola", Command::Quit),
            ]
        }
    }

    /// A filled disc on a clear background, as ARGB32 in network byte order: clay normally,
    /// red with a paper ring while recording.
    fn disc(size: i32, recording: bool) -> ksni::Icon {
        let (clay, red, paper) = ([0xB9, 0x5A, 0x33], [0xD2, 0x37, 0x2A], [0xFD, 0xFC, 0xF9]);
        let centre = (size as f32 - 1.0) / 2.0;
        let radius = size as f32 * 0.42;
        let mut data = Vec::with_capacity((size * size * 4) as usize);
        for y in 0..size {
            for x in 0..size {
                let distance = ((x as f32 - centre).powi(2) + (y as f32 - centre).powi(2)).sqrt();
                // One pixel of falloff at the rim keeps the edge smooth.
                let alpha = ((radius - distance + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
                let ring = recording && distance > radius * 0.52 && distance < radius * 0.72;
                let [r, g, b] = if ring {
                    paper
                } else if recording {
                    red
                } else {
                    clay
                };
                data.extend_from_slice(&[alpha, r, g, b]);
            }
        }
        ksni::Icon { width: size, height: size, data }
    }

    /// The tray icon. Dropping it removes the icon.
    pub struct Tray(ksni::blocking::Handle<Icon>);

    impl Tray {
        /// `None` where the desktop has no tray, which is fine: the window and the hotkey remain.
        pub fn start() -> Option<Tray> {
            Icon { recording: false }.spawn().ok().map(Tray)
        }

        pub fn set_recording(&self, recording: bool) {
            self.0.update(|icon| icon.recording = recording);
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            self.0.shutdown();
        }
    }

    #[cfg(test)]
    mod tests {
        /// Registers a real tray icon for a moment and asks the desktop whether it sees it.
        #[test]
        #[ignore = "puts an icon in the real tray for a second; run scripts/real-test.sh"]
        fn the_desktop_tray_accepts_the_icon() {
            let tray = super::Tray::start().expect("this desktop has a tray");
            tray.set_recording(true);
            std::thread::sleep(std::time::Duration::from_millis(500));
            let listed = std::process::Command::new("busctl")
                .args(["--user", "get-property", "org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher"])
                .args(["org.kde.StatusNotifierWatcher", "RegisteredStatusNotifierItems"])
                .output()
                .unwrap();
            let items = String::from_utf8_lossy(&listed.stdout);
            let ours = format!("StatusNotifierItem-{}-", std::process::id());
            assert!(items.contains(&ours), "the tray lists our icon: {items}");
        }

        #[test]
        fn the_icon_is_a_disc_with_clear_corners() {
            let icon = super::disc(22, false);
            assert_eq!(icon.data.len(), 22 * 22 * 4);
            assert_eq!(icon.data[0], 0, "the corner is transparent");
            let middle = (11 * 22 + 11) * 4;
            assert_eq!(icon.data[middle..middle + 4], [255, 0xB9, 0x5A, 0x33], "the middle is solid clay");
            assert_eq!(super::disc(22, true).data[middle + 1], 0xD2, "and red while recording");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_round_trip_through_their_names_and_flags() {
        for command in Command::ALL {
            assert_eq!(Command::parse(command.name()), Some(command));
            assert_eq!(Command::from_flag(&format!("--{}", command.name())), Some(command));
        }
        assert_eq!(Command::parse("toggle\n"), Some(Command::Toggle));
        assert_eq!(Command::parse("rm -rf"), None);
        assert_eq!(Command::from_flag("--snap"), None);
        assert_eq!(Command::from_flag("toggle"), None);
        assert_eq!(Command::Toggle.request(), Request::Toggle { origin: None });
    }
}
