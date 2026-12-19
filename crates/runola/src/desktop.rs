//! Life outside the window: a control socket (so a hotkey can start and stop recording), a tray
//! icon, and desktop notifications.

use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use rune::AppHandle;
use runola_core::control::{self, Origin, Reply, Request};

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
    // On macOS a button pressed while Runola wasn't running can launch it.
    #[cfg(target_os = "macos")]
    notifications::setup();
}

#[cfg(target_os = "linux")]
pub enum TrayRegistration {
    Absent,
    Pending { closed: bool },
    Ready(Tray),
}

#[cfg(target_os = "linux")]
pub fn start_tray(s: &mut App) {
    // Rune connects on its own thread. The tray waits for D-Bus to answer.
    notifications::setup();
    if let Some(now) = in_background(Tray::start, |s, tray| {
        let closed = matches!(s.tray, TrayRegistration::Pending { closed: true });
        s.tray = tray.map_or(TrayRegistration::Absent, TrayRegistration::Ready);
        // A Show or a new recording may have arrived while the desktop was deciding.
        if closed && !window_showing() && !s.outlives_its_window() {
            run(Command::Quit);
        }
    }) {
        now(s);
    }
}

/// Takes back an offer to run `command` that no longer applies, such as Record once the call
/// has ended.
pub fn withdraw(command: Command) {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if HANDLE.get().is_some() {
        notifications::withdraw(command);
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let _ = command;
}

pub fn finish_notifications() {
    #[cfg(target_os = "linux")]
    if HANDLE.get().is_some() && rune_notify::available() {
        // Rune processes requests in order. Give the worker time to send the withdrawals.
        let (done, ready) = std::sync::mpsc::channel();
        rune_notify::delivered(move |_| {
            let _ = done.send(());
        });
        let _ = ready.recv_timeout(Duration::from_millis(250));
    }
}

/// Carries a command out in the running app.
pub fn run(command: Command) {
    let Some(handle) = HANDLE.get() else { return };
    match command {
        Command::Show => handle.open(),
        Command::Quit => handle.request_quit(),
        Command::Toggle | Command::Start | Command::Stop => handle.update(move |s: &mut App, _| {
            let recording = s.recording_or_starting();
            match command {
                Command::Start | Command::Toggle if !recording => s.request_recording(None, None, |_| true),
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

/// The other process has the lock, but may not have bound its socket yet. Only retry
/// a failed connection: once a toggle reaches the socket, repeating it could stop it.
pub fn forward_to_winner(command: Command) -> Result<Reply, control::CallError> {
    let request = command.request();
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        match control::call(&request) {
            Err(control::CallError::NotRunning) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(2));
            }
            result => return result,
        }
    }
}

/// How long a request may wait for the app to get to it.
const ANSWER_WITHIN: Duration = Duration::from_secs(15);

/// Carries out a request from outside, on the app's own thread, and says how it went.
fn answer(request: Request) -> Reply {
    let Some(handle) = HANDLE.get() else { return Reply::error("Runola is still starting") };
    match request {
        Request::Ping => Reply::ok(),
        Request::Quit => {
            handle.request_quit();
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
        Request::Toggle { origin } => ask_with_reply(handle, move |s, reply| {
            if s.recording_or_starting() {
                reply.send(s.service_stop(origin));
            } else {
                s.request_recording(None, origin, |answer| reply.send(answer));
            }
        }),
        Request::Start { title, origin } => {
            ask_with_reply(handle, move |s, reply| s.request_recording(title, origin, |answer| reply.send(answer)))
        }
        Request::Stop { origin } => ask(handle, move |s| s.service_stop(origin)),
        Request::WriteUp { meeting, uid, again } => {
            ask(handle, move |s| s.service_write_up_request(&meeting, &uid, again, None))
        }
        Request::RewriteNotes { meeting, uid } => ask(handle, move |s| s.service_rewrite_request(&meeting, &uid, None)),
        Request::WriteUpForAssistant { meeting, uid, again, origin } => {
            let origin = Some(assistant_origin(origin));
            ask(handle, move |s| s.service_write_up_request(&meeting, &uid, again, origin))
        }
        Request::RewriteNotesForAssistant { meeting, uid, origin } => {
            let origin = Some(assistant_origin(origin));
            ask(handle, move |s| s.service_rewrite_request(&meeting, &uid, origin))
        }
        Request::SetTitle { meeting, uid, title } => {
            ask(handle, move |s| s.service_retitle_request(&meeting, &uid, &title))
        }
        Request::Changed { meeting } => ask(handle, move |s| s.service_changed(&meeting)),
        Request::Trash { meeting, uid } => ask(handle, move |s| s.service_trash_request(&meeting, &uid)),
    }
}

/// The assistant variant is always an assistant's job, whatever an old client put in origin.
fn assistant_origin(origin: Option<Origin>) -> Origin {
    match origin {
        Some(origin) => Origin { by: origin.by, assistant: true },
        None => Origin::assistant("an assistant"),
    }
}

/// Acceptance and timeout use the same lock. Once the reply is accepted, the waiter must
/// return that reply even if it only wakes after the deadline.
struct ReplyBy {
    deadline: Instant,
    reply: Mutex<Option<Reply>>,
    ready: Condvar,
}

impl ReplyBy {
    fn new(deadline: Instant) -> Self {
        Self { deadline, reply: Default::default(), ready: Default::default() }
    }

    fn send(&self, answer: Reply) -> bool {
        let mut reply = self.reply.lock().unwrap_or_else(|e| e.into_inner());
        if Instant::now() >= self.deadline {
            return false;
        }
        *reply = Some(answer);
        self.ready.notify_one();
        true
    }

    fn wait(&self) -> Reply {
        let reply = self.reply.lock().unwrap_or_else(|e| e.into_inner());
        let (mut reply, _) = self
            .ready
            .wait_timeout_while(reply, self.deadline.saturating_duration_since(Instant::now()), |r| r.is_none())
            .unwrap_or_else(|e| e.into_inner());
        reply.take().unwrap_or_else(|| Reply::error(control::NO_ANSWER))
    }
}

fn ask_with_reply(handle: &AppHandle<App>, f: impl FnOnce(&mut App, &ReplyBy) + Send + 'static) -> Reply {
    let answer = Arc::new(ReplyBy::new(Instant::now() + ANSWER_WITHIN));
    let waiting = answer.clone();
    handle.update(move |s: &mut App, _| {
        if Instant::now() < waiting.deadline {
            f(s, &waiting);
        }
    });
    answer.wait()
}

fn ask(handle: &AppHandle<App>, f: impl FnOnce(&mut App) -> Reply + Send + 'static) -> Reply {
    ask_with_reply(handle, move |s, reply| {
        let _ = reply.send(f(s));
    })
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

/// Posts a desktop notice with an optional Show button. Start and Stop need a current target.
pub fn notify(summary: &str, body: &str, action: Option<(&str, Command)>) {
    // Only a running app posts notifications; tests and headless renders have no handle.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if HANDLE.get().is_some() {
        let button = action
            .filter(|(_, command)| *command == Command::Show)
            .map(|(label, _)| notifications::Button::Show(label));
        notifications::post(summary, body, button);
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let _ = (summary, body, action);
}

pub fn notify_call(app: &str, offer: u64) {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if HANDLE.get().is_some() {
        notifications::post(
            &format!("{app} is on a call"),
            "Record it with Runola?",
            Some(notifications::Button::Record(offer)),
        );
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let _ = (app, offer);
}

pub fn notify_stop(summary: &str, body: &str, uid: &str) {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if HANDLE.get().is_some() {
        notifications::post(summary, body, Some(notifications::Button::Stop(uid)));
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let _ = (summary, body, uid);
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

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod notifications {
    use std::hash::{BuildHasher, RandomState};
    #[cfg(target_os = "linux")]
    use std::sync::Mutex;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU64, Ordering};
    #[cfg(target_os = "linux")]
    use std::time::{Duration, Instant};

    use rune_notify::Notification;

    use super::{App, Command, HANDLE};

    static POSTED: AtomicU64 = AtomicU64::new(0);

    #[cfg(target_os = "linux")]
    static PENDING: Mutex<Pending> = Mutex::new(Pending { offer: None, alert: None, timer_running: false });
    #[cfg(target_os = "linux")]
    const WAIT_FOR_DAEMON: Duration = Duration::from_secs(3);

    #[cfg(target_os = "linux")]
    struct Pending {
        offer: Option<QueuedNote>,
        alert: Option<QueuedNote>,
        timer_running: bool,
    }

    #[cfg(target_os = "linux")]
    struct QueuedNote {
        note: Notification,
        offer: Option<Command>,
        deadline: Instant,
    }

    #[cfg(target_os = "linux")]
    impl Pending {
        fn expire(&mut self, now: Instant) -> Option<Instant> {
            for slot in [&mut self.offer, &mut self.alert] {
                slot.take_if(|queued| queued.deadline <= now);
            }
            self.offer.iter().chain(self.alert.iter()).map(|queued| queued.deadline).min()
        }

        fn flush(&mut self) {
            self.expire(Instant::now());
            for slot in [&mut self.offer, &mut self.alert] {
                slot.take_if(|queued| rune_notify::post(&queued.note));
            }
        }
    }

    pub(super) enum Button<'a> {
        Show(&'a str),
        Record(u64),
        Stop(&'a str),
    }

    fn session() -> &'static str {
        static SESSION: OnceLock<String> = OnceLock::new();
        SESSION.get_or_init(|| format!("{:016x}", RandomState::new().hash_one(())))
    }

    pub(super) fn setup() {
        #[cfg(target_os = "linux")]
        {
            let id = "com.zain.runola";
            let _ = rune_notify::register(&rune_notify::Identity::new(id, "Runola").icon_name(id));
            rune_notify::on_permission_change(permission_changed);
        }
        rune_notify::on_click(clicked);
    }

    #[cfg(target_os = "linux")]
    pub(super) fn permission_changed(permission: rune_notify::Permission) {
        if permission == rune_notify::Permission::Allowed {
            PENDING.lock().unwrap().flush();
        }
    }

    #[cfg(target_os = "linux")]
    fn expire_pending() {
        loop {
            let deadline = {
                let mut pending = PENDING.lock().unwrap();
                let Some(deadline) = pending.expire(Instant::now()) else {
                    pending.timer_running = false;
                    return;
                };
                deadline
            };
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
        }
    }

    fn clicked(click: rune_notify::Click) {
        let Some(handle) = HANDLE.get() else { return };
        let token = click.activation_token().map(str::to_owned);
        let show = move || match token {
            Some(token) => handle.activate(token),
            None => handle.open(),
        };
        if let Some((session_id, action)) = click.action().and_then(|id| id.split_once(':'))
            && session_id == session()
        {
            let action = action.to_owned();
            handle.update(move |app: &mut App, _| match action.split_once(':') {
                Some(("start", offer))
                    if !app.recording_or_starting() && offer.parse().is_ok_and(|number| app.matches_offer(number)) =>
                {
                    app.request_recording(None, None, |_| true);
                }
                Some(("stop", uid))
                    if app.live.as_ref().and_then(|live| app.meeting(&live.id)).is_some_and(|m| m.uid == uid) =>
                {
                    app.stop();
                }
                _ => show(),
            });
        } else {
            show();
        }
    }

    pub(super) fn withdraw(command: Command) {
        let id = offer_id(command);
        #[cfg(target_os = "linux")]
        {
            let mut pending = PENDING.lock().unwrap();
            pending.offer.take_if(|queued| queued.offer == Some(command));
            rune_notify::remove(&[&id]);
        }
        #[cfg(target_os = "macos")]
        rune_notify::remove(&[&id]);
    }

    /// Offers to start or stop are one of a kind: a newer one replaces the one before, and
    /// one that no longer applies can be taken back.
    fn offer_id(command: Command) -> String {
        format!("offer-{}", command.name())
    }

    pub(super) fn post(summary: &str, body: &str, button: Option<Button<'_>>) {
        let (action, offer) = match button {
            Some(Button::Show(label)) => (Some((label, "show".into())), None),
            Some(Button::Record(number)) => {
                (Some(("Record", format!("{}:start:{number}", session()))), Some(Command::Start))
            }
            Some(Button::Stop(uid)) => (Some(("Stop", format!("{}:stop:{uid}", session()))), Some(Command::Stop)),
            None => (None, None),
        };
        let id = offer
            .map(offer_id)
            .unwrap_or_else(|| format!("note-{}-{}", std::process::id(), POSTED.fetch_add(1, Ordering::Relaxed)));
        let mut note = Notification::new(id, summary).body(body).sound(true);
        if let Some((label, id)) = action {
            note = note.action(id, label);
            #[cfg(target_os = "linux")]
            {
                note = note.expires_after(Duration::from_secs(20));
            }
        }
        #[cfg(target_os = "macos")]
        let _ = rune_notify::post(&note);
        #[cfg(target_os = "linux")]
        {
            let mut pending = PENDING.lock().unwrap();
            let slot = if offer.is_some() { &mut pending.offer } else { &mut pending.alert };
            *slot = Some(QueuedNote { note, offer, deadline: Instant::now() + WAIT_FOR_DAEMON });
            pending.flush();
            if !pending.timer_running && (pending.offer.is_some() || pending.alert.is_some()) {
                pending.timer_running =
                    std::thread::Builder::new().name("runola-notification-expiry".into()).spawn(expire_pending).is_ok();
            }
        }
    }

    #[cfg(all(test, target_os = "linux"))]
    #[test]
    fn waiting_notifications_expire_on_their_own_deadlines() {
        let first = Instant::now() + WAIT_FOR_DAEMON;
        let second = first + Duration::from_secs(1);
        let mut pending = Pending {
            offer: Some(QueuedNote {
                note: Notification::new("offer-start", "Call started"),
                offer: Some(Command::Start),
                deadline: first,
            }),
            alert: Some(QueuedNote { note: Notification::new("alert", "Alert"), offer: None, deadline: second }),
            timer_running: false,
        };
        assert_eq!(pending.expire(first), Some(second));
        assert!(pending.offer.is_none() && pending.alert.is_some());
        assert_eq!(pending.expire(second), None);
        assert!(pending.alert.is_none());
    }
}

#[cfg(all(test, target_os = "linux"))]
mod notification_tests {
    use std::sync::Arc;
    use std::sync::mpsc::{Sender, channel};
    use std::time::Instant;

    use rune_dbus::{
        CallContext, Connection, DbusDecode, Decoder, EncodedBody, Interface, MethodError, PollSource, VarDict,
    };
    use rune_notify::Permission;

    use super::*;

    const NAME: &str = "org.freedesktop.Notifications";
    const PATH: &str = "/org/freedesktop/Notifications";
    const WAIT: Duration = Duration::from_secs(5);
    const ID: u32 = 42;
    const ALERT_ID: u32 = 43;

    #[derive(Debug, PartialEq)]
    enum Call {
        Capabilities,
        Notify { replaces: u32, title: String, body: String, actions: Vec<String>, expires: i32 },
        Close(u32),
    }

    struct Daemon(Sender<Call>);

    impl Interface for Daemon {
        fn name(&self) -> &'static str {
            NAME
        }

        fn call(&self, _: &CallContext<'_>, member: &str, args: &mut Decoder<'_>) -> Result<EncodedBody, MethodError> {
            match member {
                "GetCapabilities" => {
                    self.0.send(Call::Capabilities).unwrap();
                    Ok(EncodedBody::encode(&(vec!["actions", "body"],))?)
                }
                "Notify" => {
                    assert_eq!(args.read_str()?, "Runola");
                    let replaces = args.read_u32()?;
                    assert_eq!(args.read_str()?, "com.zain.runola");
                    let title = args.read_str()?.to_owned();
                    let body = args.read_str()?.to_owned();
                    let actions = Vec::<String>::decode(args)?;
                    let hints = VarDict::decode(args)?;
                    assert_eq!(hints.get("desktop-entry").and_then(|value| value.as_str()), Some("com.zain.runola"));
                    assert_eq!(hints.get("urgency"), Some(&1u8.into()));
                    let expires = args.read_i32()?;
                    let id = if actions.len() == 2 { ALERT_ID } else { ID };
                    self.0.send(Call::Notify { replaces, title, body, actions, expires }).unwrap();
                    Ok(EncodedBody::encode(&(id,))?)
                }
                "CloseNotification" => {
                    self.0.send(Call::Close(args.read_u32()?)).unwrap();
                    Ok(EncodedBody::encode(&())?)
                }
                _ => Err(MethodError::unknown_method(member)),
            }
        }
    }

    #[test]
    #[ignore = "needs a private D-Bus session: scripts/real-test.sh --notifications-only"]
    fn notifications_use_the_private_session() {
        let private = std::env::var("RUNOLA_TEST_NOTIFY_BUS").expect("run scripts/real-test.sh --notifications-only");
        let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap();
        assert!(private.starts_with("unix:abstract=runola-notify-") && address.split(',').next() == Some(&private));
        let bus = Connection::session().unwrap();
        assert!(!bus.name_has_owner(NAME, WAIT).unwrap());

        let spec = rune::AppSpec::new("Runola", (400.0, 400.0), App::default, crate::ui::view);
        let handle = rune::App::new(spec).handle();
        let (wake, woken) = channel();
        handle.shared.core.connect(Arc::new(move || {
            let _ = wake.send(());
        }));
        install(handle.clone());
        woken.recv_timeout(WAIT).unwrap();

        let (ready, permission) = channel();
        rune_notify::permission(move |status| ready.send(status).unwrap());
        assert_eq!(permission.recv_timeout(WAIT).unwrap(), Permission::Unavailable);

        let mut app = App::default();
        app.offer_call("Dismissed call".into());
        app.take_offer();
        app.offer_call("Earlier call".into());
        app.offer_call("Firefox".into());
        notify("Earlier alert", "Example body", None);
        notify("Latest alert", "Example body", None);

        let (sent, calls) = channel();
        assert!(bus.serve_at(PATH, Daemon(sent)));
        let pump = |deadline| {
            assert!(
                rune_dbus::poll_until(&mut [PollSource::read(bus.as_fd())], Some(deadline)).unwrap(),
                "timed out waiting for a notification daemon call"
            );
            bus.pump_incoming().unwrap();
        };
        let (ready, permission) = channel();
        rune_notify::on_permission_change(move |status| {
            notifications::permission_changed(status);
            let _ = ready.send(status);
        });
        let next_call = || {
            let deadline = Instant::now() + WAIT;
            loop {
                if let Ok(call) = calls.try_recv() {
                    return call;
                }
                pump(deadline);
            }
        };
        let deadline = Instant::now() + WAIT;
        assert_eq!(bus.request_name(NAME, 0, WAIT).unwrap(), 1);
        assert_eq!(next_call(), Call::Capabilities);
        while permission.recv_timeout(deadline.saturating_duration_since(Instant::now())).unwrap()
            != Permission::Allowed
        {}

        let button = |title: &str, body: &str, label: &str, replacement| {
            let Call::Notify { replaces, title: posted, body: message, actions, expires } = next_call() else {
                panic!("expected a notification for {title}");
            };
            assert_eq!((replaces, posted.as_str(), message.as_str(), expires), (replacement, title, body, 20_000));
            assert_eq!((&actions[..2], actions[3].as_str()), (&["default".to_string(), String::new()][..], label));
            actions[2].clone()
        };
        let invoke = |action: &str| {
            bus.emit_signal(None, PATH, NAME, "ActionInvoked", &(ID, action)).unwrap();
            woken.recv_timeout(WAIT).unwrap();
        };
        let updates = |app: &mut App| {
            for update in handle.shared.take_updates() {
                update(app, &mut rune::Tx::default());
            }
            while woken.try_recv().is_ok() {}
            handle.shared.core.take_window().window.is_some()
        };
        let offer = |app: &mut App, caller: &str, replaces| {
            app.offer_call(caller.into());
            button(&format!("{caller} is on a call"), "Record it with Runola?", "Record", replaces)
        };
        let first = button("Firefox is on a call", "Record it with Runola?", "Record", 0);
        assert_eq!(
            next_call(),
            Call::Notify {
                replaces: 0,
                title: "Latest alert".into(),
                body: "Example body".into(),
                actions: vec!["default".into(), String::new()],
                expires: -1,
            },
        );
        let current = offer(&mut app, "Firefox", ID);
        assert_ne!(first, current, "a new call gets a new button even for the same app");
        invoke(&first);
        assert!(updates(&mut app) && app.live.is_none(), "the previous call's button only shows the window");
        invoke(&current.replacen(':', "-previous:", 1));
        assert!(updates(&mut app) && app.live.is_none(), "a previous launch's button only shows the window");
        invoke(&current);
        updates(&mut app);
        assert!(app.live.is_some(), "Record runs the Start command");
        assert_eq!(next_call(), Call::Close(ID));

        let uid = app.meeting(&app.live.as_ref().unwrap().id).unwrap().uid.clone();
        notify_stop("Stop the first recording", "Example body", &uid);
        let stop = button("Stop the first recording", "Example body", "Stop", 0);
        invoke(&stop);
        app.stop();
        app.start();
        assert!(updates(&mut app) && app.live.is_some(), "a delayed Stop must not stop the next recording");
        assert_eq!(next_call(), Call::Close(ID));

        let uid = app.meeting(&app.live.as_ref().unwrap().id).unwrap().uid.clone();
        notify_stop("Stop the live recording", "Example body", &uid);
        let stop = button("Stop the live recording", "Example body", "Stop", 0);
        invoke(&stop);
        updates(&mut app);
        assert!(app.live.is_none(), "Stop runs for the recording it names");
        assert_eq!(next_call(), Call::Close(ID));

        let dismissed = offer(&mut app, "Teams", 0);
        invoke(&dismissed);
        crate::ui::actions::dismiss_offer(&mut app, &mut rune::Tx::default());
        assert!(updates(&mut app) && app.live.is_none(), "a dismissed call's button only shows the window");
        assert_eq!(next_call(), Call::Close(ID));

        notify("Recording alert", "Example body", None);
        assert_eq!(
            next_call(),
            Call::Notify {
                replaces: 0,
                title: "Recording alert".into(),
                body: "Example body".into(),
                actions: vec!["default".into(), String::new()],
                expires: -1
            },
        );
        bus.emit_signal(None, PATH, NAME, "ActionInvoked", &(ALERT_ID, "default")).unwrap();
        woken.recv_timeout(WAIT).unwrap();
        assert!(handle.shared.core.take_window().window.is_some(), "clicking the body requests the window");

        let file = std::path::Path::new("/private/folder/meeting.wav");
        app.import = Some(crate::app::Import::of(file));
        let error = format!("reading {}: permission denied", file.display());
        app.apply(crate::engine::Update::Imported(Err(error.clone())));
        assert_eq!(
            next_call(),
            Call::Notify {
                replaces: 0,
                title: "meeting.wav wasn’t imported".into(),
                body: "Open Runola for details.".into(),
                actions: ["default", "", "show", "Show"].map(String::from).into(),
                expires: 20_000,
            },
        );
        assert_eq!(app.import.unwrap().failed.as_deref(), Some(error.as_str()));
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
    fn a_start_waiting_past_its_deadline_never_connects() {
        let folder = tempfile::tempdir().unwrap();
        let library = runola_core::store::Library::open(folder.path()).unwrap();
        let engine = crate::engine::Engine::on_library(library, Arc::new(|| {}));
        let mut app = App { engine: Some(engine), ..App::default() };
        let answer = ReplyBy::new(Instant::now());
        assert_eq!(answer.wait().error.as_deref(), Some(control::NO_ANSWER));
        app.request_recording(None, None, |reply| answer.send(reply));
        assert!(!app.recording_or_starting());
        assert!(app.engine.unwrap().meetings().unwrap().is_empty());
    }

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
