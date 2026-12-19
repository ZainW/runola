use std::cell::RefCell;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::path::PathBuf;

use rune::{Tx, WindowGeometry, WindowHandle};
use runola_core::paths::WindowState;

use crate::app::{App, View};

pub const DEFAULT_SIZE: (f32, f32) = (1240.0, 820.0);
pub const MIN_SIZE: (f32, f32) = (760.0, 460.0);
pub const SIDEBAR_MIN_WIDTH: f32 = 240.0;
pub const SIDEBAR_MAX_WIDTH: f32 = 440.0;
const SAVE_DELAY: f64 = 0.5;
const MAX_STATE_BYTES: usize = 4096;

thread_local! {
    static WINDOW: RefCell<Option<WindowHandle>> = const { RefCell::new(None) };
}

pub fn opened(window: &WindowHandle) {
    WINDOW.with(|slot| slot.replace(Some(window.clone())));
}

pub fn released(_: &WindowHandle) {
    WINDOW.with(|slot| slot.replace(None));
}

fn checked(mut state: WindowState) -> Option<WindowState> {
    if !sensible(state.size) || !(240.0..=740.0).contains(&state.transcript_width) {
        return None;
    }
    state.size = fit(state.size, None);
    Some(state)
}

fn load(path: &Path) -> Option<WindowState> {
    let mut bytes = Vec::new();
    File::open(path).ok()?.take(MAX_STATE_BYTES as u64 + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() > MAX_STATE_BYTES {
        return None;
    }
    WindowState::decode(&bytes).and_then(checked)
}

pub fn restore(app: &mut App, state: &WindowState) {
    app.sidebar_visible = state.sidebar_visible;
    app.sidebar_width = state.sidebar_width.clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH);
    app.transcript_visible = state.transcript_visible;
    app.transcript_width = state.transcript_width;
    if let Some(uid) = state.meeting_uid.as_deref() {
        let mut matching = app.meetings.iter().filter(|m| m.uid == uid);
        if let Some(meeting) = matching.next()
            && matching.next().is_none()
            && !app.engine.as_ref().is_some_and(|engine| engine.busy_elsewhere(&meeting.id))
        {
            app.select(&meeting.id.clone());
        }
    }
}

fn current(app: &App, size: (f32, f32)) -> WindowState {
    WindowState {
        size,
        sidebar_visible: app.sidebar_visible,
        sidebar_width: app.sidebar_width,
        transcript_visible: app.transcript_visible,
        transcript_width: app.transcript_width,
        meeting_uid: app.open().filter(|_| app.view == View::Meetings).map(|meeting| meeting.uid.clone()),
    }
}

fn sensible((w, h): (f32, f32)) -> bool {
    w > 0.0 && h > 0.0 && w <= 16_384.0 && h <= 16_384.0
}

fn fit(size: (f32, f32), area: Option<(f32, f32)>) -> (f32, f32) {
    let (width, height) = area.unwrap_or((f32::INFINITY, f32::INFINITY));
    (size.0.clamp(MIN_SIZE.0, width.max(MIN_SIZE.0)), size.1.clamp(MIN_SIZE.1, height.max(MIN_SIZE.1)))
}

/// Only a native launch supplies a path. A service that has never opened a window saves nothing.
#[derive(Default)]
pub struct WindowMemory {
    path: Option<PathBuf>,
    pub restored: Option<WindowState>,
    size: Option<(f32, f32)>,
    fitting: bool,
    pending: Option<(WindowState, f64)>,
    last_write: Option<WindowState>,
}

impl WindowMemory {
    pub fn open(path: Option<PathBuf>) -> Self {
        let restored = path.as_deref().and_then(load);
        Self { path, fitting: restored.is_some(), last_write: restored.clone(), restored, ..Self::default() }
    }

    fn observe(&mut self, state: WindowState, clock: f64) -> Option<f64> {
        if self.last_write.as_ref() == Some(&state) {
            self.pending = None;
            return None;
        }
        let (next, due) = self.pending.get_or_insert_with(|| (state.clone(), clock + SAVE_DELAY));
        if *next != state {
            (*next, *due) = (state, clock + SAVE_DELAY);
        }
        Some(*due)
    }

    fn write(&mut self, state: WindowState) {
        let Some(path) = &self.path else { return };
        let _ = state.save(path);
        self.last_write = Some(state);
    }
}

/// Rune reports the applied logical size on every desktop, including Wayland.
pub fn geometry(app: &mut App, native: WindowGeometry, tx: &mut Tx) -> bool {
    let memory = &mut app.window_memory;
    if memory.path.is_none() || !native.has_output || native.maximized || native.full_screen {
        return false;
    }
    let (w, h) = native.physical_size;
    let mut size = ((f64::from(w) / native.scale_factor) as f32, (f64::from(h) / native.scale_factor) as f32);
    if !sensible(size) {
        return false;
    }
    if memory.fitting
        && let Some(display) = WINDOW.with(|slot| slot.borrow().as_ref().and_then(WindowHandle::display))
    {
        memory.fitting = false;
        let (_, (w, h)) = display.work_area();
        // Allow room for native decorations, and for panels on Wayland where only the
        // full output size is known.
        let area = ((f64::from(w) / display.scale) as f32 - 32.0, (f64::from(h) / display.scale) as f32 - 64.0);
        let fitted = fit(size, Some(area));
        if fitted != size {
            tx.resize_window_instant(fitted);
            size = fitted;
        }
    }
    memory.size = Some(size);
    tx.request_poll();
    false
}

pub fn poll(app: &mut App, clock: f64, tx: &mut Tx) {
    let Some(size) = app.window_memory.size else { return };
    let state = current(app, size);
    let memory = &mut app.window_memory;
    if let Some(due) = memory.observe(state, clock) {
        if clock < due {
            tx.wake_at(due);
        } else if let Some((state, _)) = memory.pending.take() {
            memory.write(state);
        }
    }
}

pub fn save(app: &mut App) {
    let Some(size) = app.window_memory.size else { return };
    let state = current(app, size);
    app.window_memory.pending = None;
    app.window_memory.write(state);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved() -> WindowState {
        WindowState {
            size: (1340.0, 980.0),
            sidebar_visible: false,
            sidebar_width: 330.0,
            transcript_visible: true,
            transcript_width: 290.0,
            meeting_uid: Some("roadmap".into()),
        }
    }

    #[test]
    fn the_window_saves_its_layout_to_disk_and_reopens_with_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("window.json");
        let original = saved();
        let mut first = App {
            meetings: crate::fixtures::library(),
            window_memory: WindowMemory::open(Some(path.clone())),
            ..App::default()
        };
        assert!(first.window_memory.restored.is_none());
        first.window_memory.size = Some(original.size);
        restore(&mut first, &original);
        save(&mut first);

        let memory = WindowMemory::open(Some(path));
        let from_disk = memory.restored.expect("the layout was saved on quit");
        let mut reopened = App { meetings: crate::fixtures::library(), ..App::default() };
        restore(&mut reopened, &from_disk);
        assert_eq!(current(&reopened, from_disk.size), original);
        assert_eq!(reopened.open().unwrap().id, "roadmap");
    }

    #[test]
    fn the_sidebar_restores_at_its_saved_width_and_older_layouts_keep_the_default() {
        let old = br#"{"version":1,"size":[1240,820],"sidebar_visible":true,"transcript_visible":true,"transcript_width":380}"#;
        let mut app = App::default();
        restore(&mut app, &WindowState::decode(old).unwrap());
        assert_eq!(app.sidebar_width, 300.0);
        restore(&mut app, &saved());
        assert_eq!(current(&app, DEFAULT_SIZE).sidebar_width, 330.0);
        restore(&mut app, &WindowState { sidebar_width: 600.0, ..saved() });
        assert_eq!(app.sidebar_width, SIDEBAR_MAX_WIDTH);
        restore(&mut app, &WindowState { sidebar_width: 80.0, ..saved() });
        assert_eq!(app.sidebar_width, SIDEBAR_MIN_WIDTH);
    }

    #[test]
    fn a_missing_meeting_opens_home() {
        let mut app = App::default();
        restore(&mut app, &saved());
        assert_eq!(app.view, View::Meetings);
        assert!(app.selected.is_none());
    }

    #[test]
    fn a_meeting_recording_in_another_process_opens_home() {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};

        // The child holds the real recording claim until the parent closes its stdin.
        const CHILD_MEETING: &str = "RUNOLA_RESTORE_TEST_CHILD_MEETING";
        if let Some(path) = std::env::var_os(CHILD_MEETING) {
            let meeting = runola_core::store::Meeting::load(PathBuf::from(path)).unwrap();
            let _claim = meeting.claim().unwrap();
            println!("claim held");
            std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).unwrap();
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let library = runola_core::store::Library::open(folder.path()).unwrap();
        let meeting = library.create("Busy recording", "2026-11-10T14:00:00[UTC]".parse().unwrap()).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "window_state::tests::a_meeting_recording_in_another_process_opens_home", "--nocapture"])
            .env(CHILD_MEETING, meeting.dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        assert!((&mut stdout).lines().any(|line| line.is_ok_and(|line| line.contains("claim held"))));
        let engine = crate::engine::Engine::on_library(library, std::sync::Arc::new(|| {}));
        assert!(engine.busy_elsewhere(&meeting.id()));
        let mut app = App { meetings: engine.meetings().unwrap(), engine: Some(engine), ..App::default() };
        restore(&mut app, &WindowState { meeting_uid: Some(meeting.uid()), ..saved() });
        assert!(app.selected.is_none());
        drop(child.stdin.take());
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn the_window_opens_the_same_meeting_after_its_folder_is_renamed() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("roadmap");
        let state = current(&app, DEFAULT_SIZE);
        assert_eq!(state.meeting_uid.as_deref(), Some("roadmap"));
        app.meeting_mut("roadmap").unwrap().id = "renamed roadmap".into();
        app.selected = None;
        restore(&mut app, &state);
        assert_eq!(app.selected.as_deref(), Some("renamed roadmap"));
        assert_eq!(current(&app, DEFAULT_SIZE), state);
    }

    #[test]
    fn an_old_or_unreadable_file_is_ignored_and_a_valid_size_fits_the_display() {
        assert!(WindowState::decode(b"corrupt").is_none());
        let json = r#"{"version":0,"size":[1240,820],"sidebar_visible":true,"transcript_visible":true,"transcript_width":380,"meeting":null}"#;
        assert!(WindowState::decode(json.as_bytes()).is_none());
        assert!(checked(WindowState { size: (400_000.0, 200_000.0), ..saved() }).is_none());
        assert_eq!(checked(WindowState { size: (300.0, 400.0), ..saved() }).unwrap().size, MIN_SIZE);
        assert_eq!(fit(saved().size, Some((960.0, 560.0))), (960.0, 560.0));
        assert_eq!(fit(saved().size, Some((700.0, 420.0))), MIN_SIZE);
    }

    #[test]
    fn changes_wait_until_the_window_has_stopped_changing() {
        let original = saved();
        let mut memory = WindowMemory { last_write: Some(original.clone()), ..WindowMemory::default() };
        let moving = WindowState { size: (1300.0, 700.0), ..original.clone() };
        assert_eq!(memory.observe(moving.clone(), 1.0), Some(1.5));
        assert_eq!(memory.observe(moving, 1.25), Some(1.5));
        let final_size = WindowState { size: (1280.0, 700.0), ..original.clone() };
        assert_eq!(memory.observe(final_size, 1.375), Some(1.875));
        assert_eq!(memory.observe(original, 1.5), None);
        assert!(memory.pending.is_none(), "returning to the saved size needs no write");
    }

    #[test]
    fn even_valid_json_is_ignored_if_the_state_file_is_too_large() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("window.json");
        saved().save(&path).unwrap();
        let mut json = std::fs::read(&path).unwrap();
        json.resize(MAX_STATE_BYTES, b' ');
        std::fs::write(&path, &json).unwrap();
        assert!(WindowMemory::open(Some(path.clone())).restored.is_some());
        json.push(b' ');
        std::fs::write(&path, &json).unwrap();
        assert!(WindowMemory::open(Some(path)).restored.is_none());
    }
}
