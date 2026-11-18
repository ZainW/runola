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
    // Ready before launch ends, so a button pressed while Runola wasn't running still lands.
    #[cfg(target_os = "macos")]
    notifications::setup();
}

/// Takes back an offer to run `command` that no longer applies, such as Record once the call
/// has ended. Only macOS keeps notifications around to take back.
pub fn withdraw(command: Command) {
    #[cfg(target_os = "macos")]
    notifications::withdraw(command);
    #[cfg(not(target_os = "macos"))]
    let _ = command;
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

/// Posts a desktop notification, with one button if `action` is given. Pressing the button runs
/// the command; on Linux so does pressing the notification, and on macOS that opens Runola.
/// Does nothing where `notify-send` is missing, or macOS isn't allowed to show them.
pub fn notify(summary: &str, body: &str, action: Option<(&str, Command)>) {
    // Only a running app posts notifications; tests and headless renders have no handle.
    if HANDLE.get().is_none() {
        return;
    }
    if cfg!(target_os = "macos") {
        #[cfg(target_os = "macos")]
        notifications::post(summary, body, action);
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

/// What the tray icon (Linux) or the menu bar item (macOS) shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayState {
    /// The meeting being recorded: its folder and title.
    pub recording: Option<(String, String)>,
    /// The titles of meetings being written up.
    pub writing: Vec<String>,
    /// The app on a call that could be recorded.
    pub offer: Option<String>,
    /// The latest few meetings, by folder and title.
    pub recent: Vec<(String, String)>,
    /// A new version downloaded and waiting for a restart.
    pub update: Option<String>,
}

/// How many recent meetings the menu lists.
const RECENT: usize = 3;

impl TrayState {
    pub fn of(s: &App) -> TrayState {
        let live = s.live.as_ref().map(|l| l.id.as_str());
        let recording = live.map(|id| (id.to_string(), s.meeting(id).map_or_else(String::new, |m| m.title.clone())));
        TrayState {
            recording,
            writing: s.meetings.iter().filter(|m| m.working()).map(|m| m.title.clone()).collect(),
            offer: s.offer.clone().filter(|_| live.is_none()),
            recent: s
                .meetings
                .iter()
                .filter(|m| Some(m.id.as_str()) != live)
                .take(RECENT)
                .map(|m| (m.id.clone(), m.title.clone()))
                .collect(),
            update: s.updater.ready().map(|staged| staged.version.clone()),
        }
    }

    /// The menu, the same on every platform.
    pub fn menu(&self) -> Vec<TrayItem> {
        use TrayItem::{Action, Note, Separator};
        let mut items = Vec::new();
        match &self.recording {
            Some((id, title)) => {
                items.push(Note(format!("Recording {}", quoted(title))));
                items.push(Action("Stop and Write Notes".into(), TrayAction::Stop));
                items.push(Action("Open Notepad".into(), TrayAction::Open(id.clone())));
            }
            None => {
                if let Some(app) = &self.offer {
                    items.push(Action(format!("Record the {app} Call"), TrayAction::Start));
                    items.push(Separator);
                }
                items.push(Action("New Meeting".into(), TrayAction::Start));
                items.push(Action("Open Runola".into(), TrayAction::Show));
            }
        }
        if !self.writing.is_empty() {
            items.push(Separator);
            items.extend(self.writing.iter().map(|title| Note(format!("Writing up {}…", quoted(title)))));
        }
        if !self.recent.is_empty() {
            items.push(Separator);
            items.push(Note("Recent".into()));
            items.extend(self.recent.iter().map(|(id, title)| Action(short(title), TrayAction::Open(id.clone()))));
        }
        items.push(Separator);
        if let Some(version) = &self.update {
            items.push(Action(format!("Restart to Update to {version}"), TrayAction::Update));
        }
        items.push(Action("Settings…".into(), TrayAction::Settings));
        items.push(Action("Quit Runola".into(), TrayAction::Quit));
        items
    }
}

/// A title in curly quotes, cut short to fit a menu.
fn quoted(title: &str) -> String {
    format!("“{}”", short(title))
}

fn short(title: &str) -> String {
    const LONGEST: usize = 40;
    match title.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", title[..end].trim_end()),
        None => title.to_string(),
    }
}

/// A line in the tray's menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayItem {
    Action(String, TrayAction),
    /// Says something; can't be picked.
    Note(String),
    Separator,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayAction {
    /// Start recording and show the notepad.
    Start,
    Stop,
    Show,
    /// Show this meeting.
    Open(String),
    Settings,
    /// Put the downloaded version in place and restart.
    Update,
    Quit,
}

/// Does what was picked in the tray's menu.
pub fn perform(action: TrayAction) {
    let Some(handle) = HANDLE.get() else { return };
    match action {
        TrayAction::Start => {
            run(Command::Start);
            handle.open();
        }
        TrayAction::Stop => run(Command::Stop),
        TrayAction::Show => run(Command::Show),
        TrayAction::Open(id) => {
            handle.update(move |s: &mut App, _| {
                let _ = s.service_show(&id);
            });
            handle.open();
        }
        TrayAction::Settings => {
            handle.update(|s: &mut App, tx| {
                if s.settings.is_none() {
                    crate::ui::actions::open_settings(s, tx);
                }
            });
            handle.open();
        }
        TrayAction::Update => handle.update(crate::ui::actions::restart_to_update),
        TrayAction::Quit => run(Command::Quit),
    }
}

/// Runola's mark, `px` pixels square, as premultiplied RGBA rows: a ring around a dot, in
/// black for macOS to tint (a template image), or a red dot while recording.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn mark(px: usize, recording: bool) -> Vec<u8> {
    let centre = (px as f32 - 1.0) / 2.0;
    let size = px as f32;
    // How much of the pixel at `distance` from the centre lies inside radius `r`.
    let inside = |r: f32, distance: f32| (r - distance + 0.5).clamp(0.0, 1.0);
    let mut rgba = Vec::with_capacity(px * px * 4);
    for y in 0..px {
        for x in 0..px {
            let distance = ((x as f32 - centre).powi(2) + (y as f32 - centre).powi(2)).sqrt();
            let (alpha, [r, g, b]) = if recording {
                (inside(size * 0.3, distance), [0xD2, 0x37, 0x2A])
            } else {
                let ring = inside(size * 0.44, distance) - inside(size * 0.32, distance);
                (ring + inside(size * 0.19, distance), [0, 0, 0])
            };
            let premultiply = |c: u8| (c as f32 * alpha).round() as u8;
            rgba.extend_from_slice(&[premultiply(r), premultiply(g), premultiply(b), (alpha * 255.0).round() as u8]);
        }
    }
    rgba
}

#[cfg(target_os = "linux")]
pub use tray::Tray;

#[cfg(target_os = "linux")]
mod tray {
    use ksni::blocking::TrayMethods;
    use ksni::menu::{MenuItem, StandardItem};

    use super::{Command, TrayItem, TrayState, perform, run};

    struct Icon {
        state: TrayState,
    }

    impl Icon {
        fn recording(&self) -> bool {
            self.state.recording.is_some()
        }
    }

    impl ksni::Tray for Icon {
        fn id(&self) -> String {
            "com.zain.runola".into()
        }

        fn title(&self) -> String {
            "Runola".into()
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            vec![disc(22, self.recording()), disc(44, self.recording())]
        }

        fn tool_tip(&self) -> ksni::ToolTip {
            let title = if self.recording() { "Runola is recording" } else { "Runola" };
            ksni::ToolTip { title: title.into(), ..Default::default() }
        }

        /// A click shows the window.
        fn activate(&mut self, _x: i32, _y: i32) {
            run(Command::Show);
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            self.state
                .menu()
                .into_iter()
                .map(|item| match item {
                    TrayItem::Action(label, action) => StandardItem {
                        label,
                        activate: Box::new(move |_| perform(action.clone())),
                        ..Default::default()
                    }
                    .into(),
                    TrayItem::Note(label) => StandardItem { label, enabled: false, ..Default::default() }.into(),
                    TrayItem::Separator => MenuItem::Separator,
                })
                .collect()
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

    /// The tray icon, and what it shows. Dropping it removes the icon.
    pub struct Tray {
        handle: ksni::blocking::Handle<Icon>,
        shown: TrayState,
    }

    impl Tray {
        /// `None` where the desktop has no tray, which is fine: the window and the hotkey remain.
        pub fn start() -> Option<Tray> {
            let handle = Icon { state: TrayState::default() }.spawn().ok()?;
            Some(Tray { handle, shown: TrayState::default() })
        }

        /// Shows `state`, telling the desktop only when something changed.
        pub fn show(&mut self, state: TrayState) {
            if state != self.shown {
                self.shown = state.clone();
                self.handle.update(|icon| icon.state = state);
            }
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            self.handle.shutdown();
        }
    }

    #[cfg(test)]
    mod tests {
        /// Registers a real tray icon for a moment and asks the desktop whether it sees it.
        #[test]
        #[ignore = "puts an icon in the real tray for a second; run scripts/real-test.sh"]
        fn the_desktop_tray_accepts_the_icon() {
            let mut tray = super::Tray::start().expect("this desktop has a tray");
            tray.show(super::super::TrayState {
                recording: Some(("now".into(), "Weekly sync".into())),
                ..Default::default()
            });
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

/// Notifications on macOS, through the User Notifications framework, so they come from Runola
/// and can carry a button. macOS asks once whether Runola may show them, the first time one is
/// posted.
#[cfg(target_os = "macos")]
mod notifications {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};

    use block2::{DynBlock, RcBlock};
    use objc2::rc::Retained;
    use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{AnyThread, define_class, msg_send};
    use objc2_foundation::{NSArray, NSBundle, NSError, NSSet, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationAction,
        UNNotificationActionOptions, UNNotificationCategory, UNNotificationCategoryOptions,
        UNNotificationDefaultActionIdentifier, UNNotificationPresentationOptions, UNNotificationRequest,
        UNNotificationResponse, UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };

    use super::{Command, run};

    define_class!(
        /// Hears which notification was pressed, and lets them show while Runola is in front.
        #[unsafe(super(NSObject))]
        #[name = "RunolaNotificationDelegate"]
        struct Delegate;

        unsafe impl NSObjectProtocol for Delegate {}

        unsafe impl UNUserNotificationCenterDelegate for Delegate {
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn will_present(
                &self,
                _center: &UNUserNotificationCenter,
                _notification: &UNNotification,
                done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                done.call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List
                    | UNNotificationPresentationOptions::Sound,));
            }

            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn did_receive(
                &self,
                _center: &UNUserNotificationCenter,
                response: &UNNotificationResponse,
                done: &DynBlock<dyn Fn()>,
            ) {
                // A button's identifier is its command's name; anything else is the notification
                // itself being pressed, which opens Runola. Dismissing it is told too, and ignored.
                let pressed = response.actionIdentifier().to_string();
                if let Some(command) = Command::parse(&pressed) {
                    run(command);
                // SAFETY: a constant the framework defines.
                } else if pressed == unsafe { UNNotificationDefaultActionIdentifier }.to_string() {
                    run(Command::Show);
                }
                done.call(());
            }
        }
    );

    /// The buttons registered so far, by the command each runs.
    static BUTTONS: Mutex<Vec<(Command, String)>> = Mutex::new(Vec::new());
    static POSTED: AtomicU64 = AtomicU64::new(0);

    /// The buttons there are, so their categories are registered before anything is posted:
    /// one registered just before posting can arrive too late, and the button is missing.
    const BUTTONS_AT_LAUNCH: [(Command, &str); 3] =
        [(Command::Start, "Record"), (Command::Stop, "Stop"), (Command::Show, "Show")];

    fn center() -> Option<Retained<UNUserNotificationCenter>> {
        // Outside an app bundle (`cargo run`) the framework throws, so don't ask it.
        NSBundle::mainBundle().bundleIdentifier()?;
        Some(UNUserNotificationCenter::currentNotificationCenter())
    }

    pub(super) fn setup() {
        let Some(center) = center() else { return };
        let delegate: Retained<Delegate> = {
            let this = Delegate::alloc().set_ivars(());
            // SAFETY: NSObject's plain initializer.
            unsafe { msg_send![super(this), init] }
        };
        center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // The center holds its delegate weakly, and this one is wanted for good.
        std::mem::forget(delegate);
        for (command, label) in BUTTONS_AT_LAUNCH {
            register(&center, command, label);
        }
    }

    pub(super) fn withdraw(command: Command) {
        if let Some(center) = center() {
            let id = NSString::from_str(&offer_id(command));
            center.removeDeliveredNotificationsWithIdentifiers(&NSArray::from_retained_slice(&[id]));
        }
    }

    /// Offers to start or stop are one of a kind: a newer one replaces the one before, and
    /// one that no longer applies can be taken back.
    fn offer_id(command: Command) -> String {
        format!("offer-{}", command.name())
    }

    /// Makes sure macOS knows the button for `command`, which lives in a category of its name.
    fn register(center: &UNUserNotificationCenter, command: Command, label: &str) {
        let mut buttons = BUTTONS.lock().unwrap_or_else(|e| e.into_inner());
        if buttons.iter().any(|(known, shown)| *known == command && shown == label) {
            return;
        }
        buttons.retain(|(known, _)| *known != command);
        buttons.push((command, label.to_string()));
        let categories: Vec<_> = buttons
            .iter()
            .map(|(command, label)| {
                let name = NSString::from_str(command.name());
                let button = UNNotificationAction::actionWithIdentifier_title_options(
                    &name,
                    &NSString::from_str(label),
                    UNNotificationActionOptions::empty(),
                );
                UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
                    &name,
                    &NSArray::from_retained_slice(&[button]),
                    &NSArray::new(),
                    UNNotificationCategoryOptions::empty(),
                )
            })
            .collect();
        center.setNotificationCategories(&NSSet::from_retained_slice(&categories));
    }

    pub(super) fn post(summary: &str, body: &str, action: Option<(&str, Command)>) {
        let Some(center) = center() else {
            log::info!("not in an app bundle, so no notification: {summary}");
            return;
        };
        if let Some((label, command)) = action {
            register(&center, command, label);
        }
        let (summary, body) = (summary.to_string(), body.to_string());
        let category = action.map(|(_, command)| command.name());
        let offer = action.map(|(_, command)| command).filter(|c| matches!(c, Command::Start | Command::Stop));
        let poster = center.clone();
        // Asking again once decided returns at once, without asking the person.
        let then = RcBlock::new(move |allowed: Bool, _error: *mut NSError| {
            if !allowed.as_bool() {
                return;
            }
            let content = UNMutableNotificationContent::new();
            content.setTitle(&NSString::from_str(&summary));
            content.setBody(&NSString::from_str(&body));
            content.setSound(Some(&UNNotificationSound::defaultSound()));
            if let Some(category) = category {
                content.setCategoryIdentifier(&NSString::from_str(category));
            }
            let id = match offer {
                Some(command) => offer_id(command),
                None => format!("note-{}", POSTED.fetch_add(1, Ordering::Relaxed)),
            };
            let request =
                UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(&id), &content, None);
            poster.addNotificationRequest_withCompletionHandler(&request, None);
        });
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
            &then,
        );
    }
}

/// The menu bar item on macOS: Runola's mark, which turns into a red dot and the time while
/// recording, and the same menu as the Linux tray. AppKit wants it on the main thread, which
/// is where the app's `poll` runs.
#[cfg(target_os = "macos")]
pub mod menu_bar {
    use std::cell::RefCell;

    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
    use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
    use objc2_app_kit::{
        NSBitmapImageRep, NSCellImagePosition, NSDeviceRGBColorSpace, NSFont, NSFontWeightRegular, NSImage, NSMenu,
        NSMenuItem, NSStatusBar, NSStatusItem, NSVariableStatusItemLength,
    };
    use objc2_foundation::{NSSize, NSString};

    use super::{TrayAction, TrayItem, TrayState, mark, perform};

    /// The mark's size in points, drawn at twice that for Retina screens.
    const POINTS: f64 = 18.0;

    struct Bar {
        item: Retained<NSStatusItem>,
        target: Retained<Target>,
        idle: Retained<NSImage>,
        recording: Retained<NSImage>,
        /// What each menu item does, by its tag.
        actions: Vec<TrayAction>,
        shown: Option<TrayState>,
        clock: Option<u32>,
    }

    thread_local! {
        static BAR: RefCell<Option<Bar>> = const { RefCell::new(None) };
    }

    define_class!(
        /// Receives the menu's picks.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "RunolaMenuBarTarget"]
        struct Target;

        unsafe impl NSObjectProtocol for Target {}

        impl Target {
            #[unsafe(method(pick:))]
            fn pick(&self, sender: &NSMenuItem) {
                let tag = sender.tag();
                // Let go of the bar before acting: nothing here should hold it while the app runs.
                let action = BAR.with_borrow(|bar| {
                    bar.as_ref().and_then(|bar| usize::try_from(tag).ok().and_then(|i| bar.actions.get(i).cloned()))
                });
                if let Some(action) = action {
                    perform(action);
                }
            }
        }
    );

    impl Target {
        fn new(mtm: MainThreadMarker) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(());
            // SAFETY: NSObject's plain initializer.
            unsafe { msg_send![super(this), init] }
        }
    }

    /// Whether the item is in the menu bar, so closing the window leaves Runola running there.
    pub fn showing() -> bool {
        BAR.with_borrow(Option::is_some)
    }

    /// Puts the item in the menu bar if it isn't there yet, and shows `state` and, while
    /// recording, `seconds` recorded. Only what changed is touched.
    pub fn show(state: &TrayState, seconds: u32) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        BAR.with_borrow_mut(|bar| {
            let bar = bar.get_or_insert_with(|| create(mtm));
            let recording = state.recording.is_some();
            let clock = recording.then_some(seconds);
            if bar.shown.as_ref() != Some(state) {
                let was_recording = bar.shown.as_ref().is_some_and(|s| s.recording.is_some());
                if bar.shown.is_none() || was_recording != recording {
                    if let Some(button) = bar.item.button(mtm) {
                        button.setImage(Some(if recording { &bar.recording } else { &bar.idle }));
                        let tip = if recording { "Runola is recording" } else { "Runola" };
                        button.setToolTip(Some(&NSString::from_str(tip)));
                    }
                }
                let (menu, actions) = menu(mtm, &bar.target, &state.menu());
                bar.item.setMenu(Some(&menu));
                bar.actions = actions;
                bar.shown = Some(state.clone());
            }
            if bar.clock != clock {
                bar.clock = clock;
                if let Some(button) = bar.item.button(mtm) {
                    let title = clock.map_or_else(String::new, |seconds| format!(" {}", time(seconds)));
                    button.setTitle(&NSString::from_str(&title));
                }
            }
        });
    }

    fn create(mtm: MainThreadMarker) -> Bar {
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        if let Some(button) = item.button(mtm) {
            button.setImagePosition(NSCellImagePosition::ImageLeading);
            // Digits of one width, so the time doesn't shuffle the menu bar every second.
            // SAFETY: a system font constant.
            let font = NSFont::monospacedDigitSystemFontOfSize_weight(0.0, unsafe { NSFontWeightRegular });
            button.setFont(Some(&font));
        }
        Bar {
            item,
            target: Target::new(mtm),
            idle: image(false),
            recording: image(true),
            actions: Vec::new(),
            shown: None,
            clock: None,
        }
    }

    fn menu(mtm: MainThreadMarker, target: &Target, items: &[TrayItem]) -> (Retained<NSMenu>, Vec<TrayAction>) {
        let menu = NSMenu::new(mtm);
        // Notes stay greyed out; AppKit would otherwise enable every item with a target.
        menu.setAutoenablesItems(false);
        let target: &AnyObject = target;
        let mut actions = Vec::new();
        for item in items {
            let entry = match item {
                TrayItem::Separator => NSMenuItem::separatorItem(mtm),
                TrayItem::Note(label) => {
                    let entry = new_item(mtm, label);
                    entry.setEnabled(false);
                    entry
                }
                TrayItem::Action(label, action) => {
                    let entry = new_item(mtm, label);
                    // SAFETY: the target lives as long as the bar, which holds it.
                    unsafe {
                        entry.setTarget(Some(target));
                        entry.setAction(Some(sel!(pick:)));
                    }
                    entry.setTag(actions.len() as isize);
                    actions.push(action.clone());
                    entry
                }
            };
            menu.addItem(&entry);
        }
        (menu, actions)
    }

    fn new_item(mtm: MainThreadMarker, label: &str) -> Retained<NSMenuItem> {
        // SAFETY: a plain item with no action yet and no key equivalent.
        unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(label),
                None,
                &NSString::from_str(""),
            )
        }
    }

    /// The mark as an image: a template that macOS tints for the menu bar, or the red dot.
    fn image(recording: bool) -> Retained<NSImage> {
        let px = (POINTS * 2.0) as usize;
        let pixels = mark(px, recording);
        let size = NSSize::new(POINTS, POINTS);
        // SAFETY: with no planes given, the rep allocates its own buffer of exactly
        // `px * px * 4` bytes (8 bits, 4 samples, no padding), which is what is copied in.
        let rep = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(),
                std::ptr::null_mut(),
                px as isize,
                px as isize,
                8,
                4,
                true,
                false,
                NSDeviceRGBColorSpace,
                (px * 4) as isize,
                32,
            )
        };
        let image = NSImage::initWithSize(NSImage::alloc(), size);
        if let Some(rep) = rep {
            let data = rep.bitmapData();
            if !data.is_null() {
                // SAFETY: see above; the buffer is the rep's own and this size.
                unsafe { std::ptr::copy_nonoverlapping(pixels.as_ptr(), data, pixels.len()) };
            }
            rep.setSize(size);
            image.addRepresentation(&rep);
        }
        image.setTemplate(!recording);
        let about = if recording { "Runola, recording" } else { "Runola" };
        image.setAccessibilityDescription(Some(&NSString::from_str(about)));
        image
    }

    /// "4:05", or "1:02:05" past the hour.
    fn time(seconds: u32) -> String {
        let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
        if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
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

    fn labels(state: &TrayState) -> Vec<String> {
        state
            .menu()
            .into_iter()
            .map(|item| match item {
                TrayItem::Action(label, _) => label,
                TrayItem::Note(label) => format!("({label})"),
                TrayItem::Separator => "-".into(),
            })
            .collect()
    }

    #[test]
    fn the_menu_offers_what_makes_sense_now() {
        let recent = vec![("a".into(), "Weekly sync".into()), ("b".into(), "A".repeat(60))];
        let idle = TrayState { offer: Some("Zoom".into()), recent, ..Default::default() };
        assert_eq!(
            labels(&idle),
            [
                "Record the Zoom Call",
                "-",
                "New Meeting",
                "Open Runola",
                "-",
                "(Recent)",
                "Weekly sync",
                &format!("{}…", "A".repeat(40)),
                "-",
                "Settings…",
                "Quit Runola"
            ]
        );
        let recording = TrayState {
            recording: Some(("now".into(), "Pricing".into())),
            writing: vec!["Standup".into()],
            ..Default::default()
        };
        assert_eq!(
            labels(&recording),
            [
                "(Recording “Pricing”)",
                "Stop and Write Notes",
                "Open Notepad",
                "-",
                "(Writing up “Standup”…)",
                "-",
                "Settings…",
                "Quit Runola"
            ]
        );
        assert!(recording.menu().contains(&TrayItem::Action("Open Notepad".into(), TrayAction::Open("now".into()))));
    }

    #[test]
    fn the_mark_has_clear_corners_and_a_solid_middle() {
        let idle = mark(36, false);
        assert_eq!(idle.len(), 36 * 36 * 4);
        assert_eq!(idle[3], 0, "the corner is clear");
        let middle = (18 * 36 + 18) * 4;
        assert_eq!(idle[middle..middle + 4], [0, 0, 0, 255], "the dot is solid black, for macOS to tint");
        let gap = (18 * 36 + 18 + 9) * 4;
        assert!(idle[gap + 3] < 40, "there is a gap between the dot and the ring");
        assert_eq!(mark(36, true)[middle..middle + 4], [0xD2, 0x37, 0x2A, 255], "red while recording");
    }
}
