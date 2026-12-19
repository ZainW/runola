//! Runola: a meeting notepad that records the call and writes it up, drawn with Rune.
//!
//! `runola` opens the window on your library and records for real. `runola service` runs the
//! same app with no window, for start at login. `runola <command>` is the command line
//! (`runola help`), and `runola mcp` the server assistants start. Rune's own flags render
//! headlessly from made-up meetings, touching nothing on disk:
//! `runola --scene after --size 1240x820 --theme light --snap out.png` (`--list-scenes` names them).

mod app;
mod appearance;
mod desktop;
mod doc;
mod engine;
mod fixtures;
mod heard;
mod overview;
mod palette;
mod recording_alerts;
mod search;
mod service;
mod ui;
mod unsaved;
mod updates;
mod window_state;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rune::{AppSpec, Chrome, TextEdit, Tx, Waker};

use app::{App, Live, NotesTab, Stage};
use engine::Engine;
use runola_core::config::{Config, SttEngine};
use runola_core::control::{self, CallError};
use runola_core::notes::Writing;
use runola_core::pipeline::Step;
use runola_core::stt::Progress;

/// Set for headless runs (snapshots, trees, scripts), which use made-up meetings and record nothing.
static HEADLESS: AtomicBool = AtomicBool::new(false);
/// Set when launched by `runola --toggle` or `--start`: record as soon as the window is up.
static START_RECORDING: AtomicBool = AtomicBool::new(false);
/// Set for `runola service`: no window to start with, and closing one never quits.
/// The button a menu scene presses on its first frame. A scene only sets state, and a menu
/// must be asked for the way a press asks, so that Rune opens it as it would in a window.
static SCENE_PRESS: std::sync::Mutex<Option<Press>> = std::sync::Mutex::new(None);

/// What a button does when it is pressed.
type Press = fn(&mut App, &mut Tx);

static SERVICE: AtomicBool = AtomicBool::new(false);

struct Startup {
    read_keys: bool,
    record: bool,
}

struct Opening {
    automatic_updates: bool,
    library: anyhow::Result<(Vec<app::Meeting>, Engine, Config)>,
    state_dir: Option<std::path::PathBuf>,
    recovered: Vec<unsaved::Recovered>,
    unreadable_recovery: usize,
}

fn open_library(waker: Waker) -> Opening {
    let config = Config::for_launch();
    let automatic_updates = config.as_ref().map_or(true, |config| config.updates.automatic);
    // Reserve startup write-ups only after we know which meetings are waiting on a draft.
    let state_dir = runola_core::paths::state_dir().ok();
    let (recovered, unreadable_recovery) = state_dir.as_deref().map(unsaved::recovered).unwrap_or_default();
    let waiting = recovered.iter().map(|draft| draft.uid.as_str()).collect();
    let library = config.and_then(|config| {
        let mut engine = Engine::from_config(waker, &config)?;
        Ok((engine.initial_meetings(&waiting)?, engine, config))
    });
    Opening { automatic_updates, library, state_dir, recovered, unreadable_recovery }
}

fn setup(s: &mut App, waker: Waker) {
    let Some(worker) = s.opening.take() else { return };
    let opening = worker.join().expect("opening the library panicked");
    s.updater.start(waker, opening.automatic_updates);
    match opening.library {
        Ok((meetings, engine, config)) => {
            s.keep_audio = config.capture.keep_audio;
            s.experimental = config.experimental.clone();
            s.meetings = meetings;
            s.speed = engine.speed();
            let record = START_RECORDING.swap(false, Ordering::Relaxed);
            if record {
                s.starting = Some(Default::default());
            }
            s.transcribes_here = config.stt.engine == SttEngine::Local;
            #[cfg(target_os = "linux")]
            {
                s.tray = desktop::TrayRegistration::Pending { closed: false };
            }
            s.startup = Some(Startup {
                // A key still in the file needs moving even when its provider isn't selected.
                read_keys: !config.onboarded
                    || (!s.transcribes_here && runola_core::keys::Secret::Soniox.from_env().is_none())
                    || !config.stt.soniox.api_key.is_empty()
                    || !config.notes.api_key.is_empty(),
                record,
            });
            s.models_here = Engine::local_models_present();
            if config.onboarded {
                s.whats_new = ui::whats_new::due();
            } else {
                let mut walk = app::Onboarding::from(&config).kept_in(engine.library_root());
                walk.loading_key = true;
                s.onboarding = Some(walk);
                ui::whats_new::seen();
            }
            s.engine = Some(engine);
        }
        Err(e) => {
            let why = format!("Couldn’t open your meetings: {e:#}");
            s.unavailable = Some(why.clone());
            s.say(why);
        }
    }
    s.state_dir = opening.state_dir;
    s.install_recovered_notes(opening.recovered, opening.unreadable_recovery);
    if let Some(state) = s.window_memory.restored.take() {
        window_state::restore(s, &state);
    }
    if SERVICE.load(Ordering::Relaxed)
        && let Some(startup) = s.startup.take()
    {
        startup.run(s);
    }
}

impl Startup {
    fn run(self, s: &mut App) {
        let Some(engine) = &mut s.engine else { return };
        engine.watch_calls();
        engine.resume();
        s.indexer = Some(overview::Indexer::start(engine.waker()));
        s.meetings_changed = true;
        s.sweep_at = Some(s.now);
        if self.record {
            s.start_from_hotkey(None, None);
        }
        #[cfg(target_os = "linux")]
        desktop::start_tray(s);
        if self.read_keys
            && let Some(now) = desktop::in_background(Config::load_file, Self::keys_loaded)
        {
            now(s);
        }
    }

    fn keys_loaded(s: &mut App, saved: anyhow::Result<Config>) {
        if let Ok(config) = &saved
            && config.stt.engine == SttEngine::Soniox
            && runola_core::keys::Secret::Soniox.from_env().is_none()
        {
            s.transcribes_here = config.stt_engine() == SttEngine::Local;
        }
        if s.onboarding.as_ref().is_some_and(|walk| walk.loading_key)
            && let Some(mut walk) = s.onboarding.take()
        {
            walk.finish_loading(saved.ok());
            s.onboarding = Some(walk.looking());
        }
    }
}

fn poll(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    if let Some(startup) = s.startup.take() {
        tx.after_presented(move |s: &mut App, _, tx| {
            startup.run(s);
            tx.request_poll();
        });
    }
    s.now = clock;
    let mut changed = ui::menu::tidy(s, tx);
    // A menu scene presses its button on its first frame; Rune opens the menu once the
    // button has been laid out.
    if let Some(press) = SCENE_PRESS.lock().ok().and_then(|mut press| press.take()) {
        press(s, tx);
        changed = true;
    }
    // Read while the pointer is on it, or while nobody can see it, it waits.
    let unseen = !HEADLESS.load(Ordering::Relaxed) && !desktop::window_showing();
    if let Some((_, until)) = &mut s.toast
        && (s.toast_held || unseen)
    {
        *until = until.max(clock + 2.0);
    }
    if matches!(&s.toast, Some((_, until)) if *until <= clock) {
        // Unprompted commits cut; the toast should leave as it came.
        tx.animated();
        s.toast = None;
        // What it offered goes with it.
        (s.undo, s.toast_held) = (None, false);
        changed = true;
    } else if let Some((_, until)) = &s.toast {
        tx.wake_at(*until);
    }
    // The line a point led to holds its light, fades, and then lets it go.
    if let Some(cited) = &mut s.cited {
        let gone = cited.until + ui::transcript::FADE;
        if gone <= clock {
            s.cited = None;
            changed = true;
        } else if cited.until <= clock && !cited.fading {
            // Nothing pressed asks for this commit, so it would land at once.
            tx.animated();
            cited.fading = true;
            changed = true;
            tx.wake_at(gone);
        } else {
            tx.wake_at(if cited.fading { gone } else { cited.until });
        }
    }
    changed |= ui::settings::poll(s, tx);
    changed |= ui::onboarding::poll(s, tx);
    changed |= ui::home::poll(s, clock, tx);
    // A meeting opened while there was no window is read once its page is really shown.
    changed |= s.read_what_is_in_sight();
    let (updated, say, check_at) = s.updater.poll(clock);
    changed |= updated;
    if let Some(line) = say {
        s.say(line);
    }
    if let Some(at) = check_at {
        tx.wake_at(at);
    }
    // The tray (Linux) or the menu bar item (macOS) shows what Runola is doing.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if s.engine.is_some() {
        let state = desktop::TrayState::of(s);
        #[cfg(target_os = "linux")]
        if let desktop::TrayRegistration::Ready(tray) = &mut s.tray {
            tray.show(state);
        }
        #[cfg(target_os = "macos")]
        desktop::menu_bar::show(&state, s.elapsed());
    }
    // Edited notes are saved about once a second, as the notepad is.
    if s.editing.as_ref().is_some_and(|e| e.edit.text != e.saved) {
        if clock.fract() < 0.12 {
            let _ = s.save_edited_notes();
        } else {
            tx.wake_at(clock.ceil());
        }
    }
    if !s.title.focused {
        let before = s.selected.clone();
        s.commit_title();
        changed |= before != s.selected;
    }
    changed |= if s.engine.is_some() { poll_engine(s, clock, tx) } else { poll_made_up(s, clock, tx) };
    let meetings_changed = std::mem::take(&mut s.meetings_changed);
    changed |= s.poll_overview(meetings_changed, tx);
    // Land library changes before taking search results that they may have made stale.
    let was_searching = s.pending_filter.is_some();
    changed |= palette::poll_top_hit(s);
    match s.search_due(clock) {
        Ok(()) if s.refilter() => {
            changed = true;
            // A filter that finds something opens the best of it, when nothing is open.
            palette::open_top_hit(s);
        }
        Ok(()) => {}
        Err(at) => tx.wake_at(at),
    }
    changed |= was_searching != s.pending_filter.is_some();
    changed |= palette::poll(s, tx);
    if let Some(line) = s.scroll_to_line.take() {
        tx.scroll_center_in(ui::transcript::PANEL, ui::transcript::turn_key(line));
    }
    ui::transcript::follow(s, tx);
    window_state::poll(s, clock, tx);
    changed
}

/// How often, in seconds, recordings past their time are looked for.
const SWEEP_EVERY: f64 = 6.0 * 3600.0;

/// The real library: read the recorder, save the notepad, and land background news.
fn poll_engine(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    let covered = s.covered();
    let Some(engine) = &mut s.engine else { return false };
    // Meters, the clock and the playhead move ten times a second while there is a window to
    // show them in. Hidden in the tray, a look once a second keeps the state current; news
    // from the background wakes the app by itself.
    let showing = desktop::window_showing();
    let tick = Duration::from_millis(if showing { 100 } else { 1000 });
    if let (Some(recording), Some(live)) = (engine.recording(), &mut s.live) {
        let looking = showing
            && s.window_focused
            && s.view == app::View::Meetings
            && s.selected.as_ref() == Some(&live.id)
            && !covered;
        if let Some(alert) = live.alerts.next(recording.seconds, looking, &recording.problems, recording.failed) {
            desktop::notify(alert.title, alert.body, None);
        }
        let problems_changed = live.problems != recording.problems;
        (live.base, live.since, live.mic, live.system) = (recording.seconds, clock, recording.mic, recording.system);
        live.heard.feed(recording.seconds, recording.mic, recording.system);
        live.problems = recording.problems;
        if let Some(rough) = engine.rough(live.rough.as_ref().map(|rough| rough.revision)) {
            live.rough = Some(rough);
            changed = true;
        }
        tx.wake_after(tick);
        changed |= showing || problems_changed;
        if recording.failed {
            // The disk filled up, say: keep what was saved and write it up.
            s.stop();
            return true;
        }
    }
    if let (Some((position, playing)), Some(playback)) = (engine.playback(), &mut s.playback) {
        changed |= (playing || playback.playing) && (showing || playing != playback.playing);
        (playback.position, playback.playing) = (position, playing);
        if playing {
            tx.wake_after(tick);
        }
    }
    // Recordings older than Settings keeps them go a moment after starting, then a few times
    // a day, on their own thread.
    if let Some(at) = &mut s.sweep_at {
        if clock >= *at {
            engine.sweep_audio(None);
            *at = clock + SWEEP_EVERY;
        }
        tx.wake_at(*at);
    }
    let updates = engine.updates();
    let detected = engine.detect();
    if detected.settling {
        // A call has to stay open for a few seconds before it counts; look again then.
        tx.wake_after(Duration::from_millis(4200));
    }
    // Read when a call starts, so turning offers off anywhere counts at once.
    let offers = || runola_core::config::Config::peek().map_or(true, |config| config.capture.offer_to_record);
    if let Some(app) = detected.started.filter(|_| !s.recording_or_starting() && offers()) {
        // Arriving on its own, it still drops in, so it is noticed.
        tx.animated();
        s.offer_call(app);
        changed = true;
    }
    // A recording started for a call offers to stop when that call ends.
    if s.on_call && !detected.on_call {
        if let Some(live) = s.live.as_mut().filter(|live| live.source.is_some() && !live.call_ended) {
            // Arriving on its own, it still drops in, so it is noticed.
            tx.animated();
            live.call_ended = true;
            let id = live.id.clone();
            if let Some(meeting) = s.meeting(&id) {
                desktop::notify_stop("The call has ended", "Stop recording and write the notes?", &meeting.uid);
            }
            changed = true;
        }
        // The offer goes with the call, and the window shows it going.
        if s.take_offer().is_some() {
            tx.animated();
            changed = true;
        }
    }
    s.on_call = detected.on_call;
    // Typing is saved about once a second, so a crash loses almost nothing.
    if s.live.is_some() && s.pad.text != s.pad_saved && clock.fract() < 0.12 {
        s.save_pad();
    }
    for update in updates {
        changed = true;
        s.apply(update);
    }
    changed |= watch_the_banner(s, clock, tx);
    changed
}

/// Keeps the open meeting's write-up banner current: its time left counts down between the
/// engine's reports, which can be a minute apart, so it is looked at every few seconds and drawn
/// again when its words change. A screen reader is told of each new stage, not each percent.
fn watch_the_banner(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let Some(m) = s.open().filter(|m| m.working() && !m.rewriting) else {
        s.banner = None;
        return false;
    };
    let now = ui::meeting::writing_up_state(s, m);
    let counting = m.time_left.left(clock).is_some();
    let was = s.banner.replace((m.id.clone(), now.stage.clone(), now.title.clone()));
    if counting && desktop::window_showing() {
        tx.wake_after(Duration::from_secs(5));
    }
    match was {
        Some((id, stage, title)) if Some(&id) == s.selected.as_ref() => {
            if stage != now.stage {
                tx.announce(now.stage, rune::LiveRegion::Polite);
            }
            title != now.title
        }
        _ => false,
    }
}

/// Made-up meetings: stand-in levels, and a write-up that takes a few seconds.
fn poll_made_up(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    if let Some(live) = &mut s.live {
        // A made-up call, and a side of it that has gone quiet stays quiet, so the scene that
        // shows it holds still.
        let seconds = live.base + (clock - live.since).max(0.0);
        let (mut mic, mut system) = fixtures::levels(seconds);
        // A microphone that isn't being recorded has no level.
        if live.problems.iter().any(|problem| problem.contains("microphone")) {
            mic = 0.0;
        }
        if matches!(live.heard.gone_quiet(seconds), Some((heard::Which::System, _))) {
            system = 0.0;
        }
        (live.mic, live.system) = (mic, system);
        live.heard.feed(seconds, mic, system);
        // A made-up rough transcript hears another line every few seconds.
        if let Some(rough) =
            live.rough.as_mut().filter(|r| r.state == app::RoughState::Listening && !r.lines.is_empty())
        {
            while rough.revision < 1 + (clock / 3.0) as u64 {
                let last = rough.lines.last().map_or(0, |line| line.until);
                let mut line = rough.lines[rough.revision as usize % rough.lines.len()].clone();
                (line.id, line.at, line.until) = (1000 + rough.revision, last + 2, last + 6);
                rough.lines.push(line);
                rough.revision += 1;
            }
        }
        tx.wake_after(Duration::from_millis(120));
        changed = true;
    }
    if let Some(ends) = s.stage_ends {
        changed |= s.advance();
        tx.wake_at(s.stage_ends.unwrap_or(ends));
    }
    // Pretend playback: the position moves with the clock and stops at the end.
    let length = s.playback.as_ref().and_then(|p| s.meeting(&p.id)).map_or(0.0, |m| m.seconds as f64);
    if let Some(playback) = s.playback.as_mut().filter(|p| p.playing) {
        playback.position = (playback.position + (clock - s.played_at).clamp(0.0, 0.5) * s.speed).min(length);
        playback.playing = playback.position < length;
        tx.wake_after(Duration::from_millis(100));
        changed = true;
    }
    s.played_at = clock;
    changed
}

// MARK: Scenes

fn library(s: &mut App) {
    s.meetings = fixtures::library();
    s.overview = fixtures::overview(&s.meetings);
    s.people = s.overview.people();
    s.indexed = true;
}

/// Some action items already ticked off, here and in a meeting's notes.
fn ticked(s: &mut App) {
    library(s);
    s.experimental = runola_core::config::Experimental { action_items: true, people: true, ..Default::default() };
    s.mark_item("roadmap", 1, Some("Marcus"), "dry-run the migration script on staging", true);
    s.mark_item("dana", 2, Some("Me"), "book a follow-up for December", true);
    s.mark_item("kickoff", 0, Some("Dana K."), "send the pilot agreement to legal", true);
    (s.toast, s.undo) = (None, None);
}

/// Notes that group their action items under a heading per person, then go on to risks.
fn scene_notes_grouped(s: &mut App) {
    ticked(s);
    s.select("crit");
}

/// A meeting opened from the Action items page, which it offers to go back to.
fn scene_from_action_items(s: &mut App) {
    scene_action_items(s);
    s.open_from_page("kickoff", "m-kickoff-false".into());
}

/// An item just ticked on the page: it stays where it was, and the toast offers to undo.
fn scene_action_items_ticked(s: &mut App) {
    scene_action_items(s);
    s.mark_item("dana", 0, Some("Dana"), "draft the rollout plan by Friday", true);
}

fn scene_action_items(s: &mut App) {
    ticked(s);
    s.show_view(app::View::ActionItems);
}

/// Every item, done ones under the open ones, kept to yours.
fn scene_action_items_mine(s: &mut App) {
    scene_action_items(s);
    (s.show, s.mine) = (runola_core::overview::Show::All, true);
}

fn scene_action_items_done(s: &mut App) {
    scene_action_items(s);
    s.show = runola_core::overview::Show::Done;
}

/// A meeting's notes with their action items ticked off where the page ticked them.
fn scene_after_ticked(s: &mut App) {
    ticked(s);
    s.select("roadmap");
}

fn scene_people(s: &mut App) {
    ticked(s);
    s.show_view(app::View::People);
}

fn scene_person(s: &mut App) {
    ticked(s);
    s.show_view(app::View::Person("dana".into()));
}

/// Priya renamed everywhere, waiting for a yes.
fn scene_person_rename(s: &mut App) {
    ticked(s);
    s.show_view(app::View::Person("priya raman".into()));
    s.person_rename = Some(overview::PersonRename {
        key: "priya raman".into(),
        edit: TextEdit::new("Priya Raman-Shah"),
        confirming: true,
    });
}

/// Dana said to be Dana K., which puts the two together.
fn scene_person_merge(s: &mut App) {
    scene_person(s);
    s.person_rename =
        Some(overview::PersonRename { key: "dana".into(), edit: TextEdit::new("Dana K."), confirming: true });
}

/// The name being typed.
fn scene_person_renaming(s: &mut App) {
    scene_person(s);
    let mut edit = TextEdit::new("Dana Kim");
    edit.focused = true;
    s.person_rename = Some(overview::PersonRename { key: "dana".into(), edit, confirming: false });
}

/// A day with all of it: meetings waiting for notes, notes not yet read, and things to do.
fn scene_home(s: &mut App) {
    scene_home_no_action_items(s);
    s.experimental.action_items = true;
}

fn scene_starting_recording(s: &mut App) {
    scene_home(s);
    s.starting = Some(Default::default());
}

/// The same day with the experimental Action items switch off, as it is for most people.
fn scene_home_no_action_items(s: &mut App) {
    library(s);
    for id in ["crit", "kickoff"] {
        s.meeting_mut(id).expect("the meeting is in the library").unread = true;
    }
}

/// Nothing recorded or imported yet.
fn scene_home_empty(s: &mut App) {
    s.indexed = true;
}

/// A recording kept whatever the setting says, with recordings expiring after 30 days.
fn scene_kept_recording(s: &mut App) {
    scene_after(s);
    s.keep_audio = runola_core::retention::KeepAudio::Days30;
    s.meeting_mut("roadmap").expect("the roadmap meeting is in the library").keep_audio = true;
}

/// Notes typed during the call that the disk wouldn't take.
fn scene_notes_unsaved(s: &mut App) {
    scene_after(s);
    let uid = s.meeting("roadmap").expect("the roadmap meeting is in the library").uid.clone();
    s.unsaved.insert(
        uid,
        unsaved::Unsaved::new(
            "roadmap",
            "Q1 roadmap review",
            "pricing — $12/seat? annual only\npriya → finance, thursday",
            "writing /home/me/Runola/Q1 roadmap/notes.md: No space left on device (os error 28)",
            false,
        ),
    );
}

/// Read-back text waiting for the person to add it to the meeting.
fn scene_notes_recovered(s: &mut App) {
    scene_notes_unsaved(s);
    let uid = s.meeting("roadmap").expect("the roadmap meeting is in the library").uid.clone();
    if let Some(u) = s.unsaved.get_mut(&uid) {
        u.recovered_on = Some("2026-11-10".into());
    }
}

/// Moving a meeting to the trash while notes of it can't be saved: the question first.
fn scene_confirm_unsaved_trash(s: &mut App) {
    scene_notes_unsaved(s);
    s.trash("roadmap");
}

/// The same, with the meeting's folder gone.
fn scene_notes_unsaved_gone(s: &mut App) {
    scene_notes_unsaved(s);
    let uid = s.meeting("roadmap").expect("the roadmap meeting is in the library").uid.clone();
    if let Some(u) = s.unsaved.get_mut(&uid) {
        u.gone = true;
    }
}

/// Notes waiting on Home, with and without their original meeting.
fn scene_home_unsaved(s: &mut App) {
    scene_home(s);
    let roadmap = s.meeting("roadmap").expect("the roadmap meeting is in the library");
    let mut recovered =
        unsaved::Unsaved::new(&roadmap.id, "Q1 roadmap review", "Ask finance about pricing.", "", false);
    recovered.file = runola_core::store::NotesFile::Finished { edited: true };
    recovered.recovered_on = Some("2026-11-10".into());
    s.unsaved.insert(roadmap.uid.clone(), recovered);
    let dana = s.meeting("dana").expect("Dana’s meeting is in the library");
    s.unsaved.insert(
        dana.uid.clone(),
        unsaved::Unsaved::new(&dana.id, &dana.title, "Check in Thursday.", "No space left on device", false),
    );
    s.unreadable_recovery = 1;
    s.unsaved.insert(
        "gone-1".into(),
        unsaved::Unsaved::new(
            "2026-11-12 Planning",
            "Planning sync",
            "ship friday\nSAML first",
            "writing /home/me/Runola/Planning/notes.md: No such file or directory (os error 2)",
            true,
        ),
    );
}

fn scene_after(s: &mut App) {
    library(s);
    s.select("roadmap");
}

/// The meeting's More menu, open.
fn scene_menu_more(s: &mut App) {
    scene_after(s);
    press_in_scene(ui::actions::more);
}

/// Settings' model menu with more models than a small window has room for.
fn scene_menu_model(s: &mut App) {
    scene_settings_notes(s);
    let draft = s.settings.as_mut().expect("the scene opened settings");
    if let Some(Ok((_, catalog))) = draft.notes.found.as_mut().map(|found| &mut found.opencode) {
        catalog.models.extend(fixtures::many_models());
    }
    draft.notes.opencode_model = "opencode-go/glm-5.3-flash".into();
    press_in_scene(ui::actions::pick_notes_model);
}

/// The menu of kinds of meeting, over the Settings sheet.
fn scene_menu_template(s: &mut App) {
    scene_settings_notes(s);
    press_in_scene(ui::actions::pick_template);
}

fn press_in_scene(press: Press) {
    if let Ok(mut waiting) = SCENE_PRESS.lock() {
        *waiting = Some(press);
    }
}

fn scene_mine(s: &mut App) {
    scene_after(s);
    s.tab = NotesTab::Mine;
}

fn scene_find(s: &mut App) {
    scene_after(s);
    s.find = TextEdit::new("discount");
}

fn scene_search(s: &mut App) {
    library(s);
    s.filter = TextEdit::new("discount");
    s.refilter();
    palette::open_top_hit(s);
}

/// The filter found words only said in a meeting: it opens there, at the line, lit.
fn scene_search_line(s: &mut App) {
    library(s);
    s.filter = TextEdit::new("twenty seats");
    s.refilter();
    palette::open_top_hit(s);
}

/// The palette over the open meeting, before anything is typed.
fn scene_palette(s: &mut App) {
    scene_after(s);
    s.palette = Some(palette::Palette::new(s));
}

/// Words typed: what the meetings say, then the commands, then asking.
fn scene_palette_results(s: &mut App) {
    scene_palette(s);
    type_in_palette(s, "pilot");
}

/// Choosing among kinds of notes, as the palette's rows.
fn scene_palette_choice(s: &mut App) {
    scene_after(s);
    let options = ["As in Settings (General)", "General", "1:1", "Standup", "Interview", "Customer call"]
        .map(|label| palette::ChoiceOption { id: label.into(), label: label.into(), checked: label == "General" });
    palette::open_choice(s, &mut rune::Tx::default(), "Notes for…", options.into(), |_, _, _| {});
}

fn type_in_palette(s: &mut App, words: &str) {
    let p = s.palette.as_mut().expect("the scene opened the palette");
    p.query = TextEdit::new(words);
    palette::search_now(s);
}

/// A question asked about the open meeting, `shown` of the way through its answer.
fn asked(s: &mut App, everywhere: bool, shown: f64) {
    scene_palette(s);
    let question = "What did we agree on pricing?";
    type_in_palette(s, question);
    s.palette.as_mut().expect("the scene opened the palette").everywhere = everywhere;
    palette::made_up_answer(s, shown);
}

/// The answer streaming in.
fn scene_ask_answering(s: &mut App) {
    asked(s, false, 0.45);
}

/// The answer done, with the moments it cites.
fn scene_ask_answer(s: &mut App) {
    asked(s, false, 1.0);
}

/// Asked across every meeting.
fn scene_ask_all(s: &mut App) {
    asked(s, true, 1.0);
}

/// Nobody is set up to answer: the Ask row says so and leads to Settings.
fn scene_ask_no_provider(s: &mut App) {
    scene_palette(s);
    type_in_palette(s, "what did Hamburg ask for?");
    s.palette.as_mut().expect("the scene opened the palette").model =
        Some(Err("The notes model needs an API key. Add one in Settings, or set OPENCODE_API_KEY.".into()));
}

fn scene_playing(s: &mut App) {
    scene_after(s);
    s.playback = Some(app::Playback { id: "roadmap".into(), position: 760.0, playing: true });
}

/// Paused at 02:51: the points of the notes that cite that line are marked.
fn scene_cited(s: &mut App) {
    scene_after(s);
    s.seek(171.0);
}

/// The pointer on a point of the notes, which shows the moments it came from.
fn scene_cited_hover(s: &mut App) {
    scene_after(s);
    s.note_hover = Some(("roadmap".into(), 1));
}

/// Just after following a point's 02:30: playback waits there, and its line of the transcript
/// is lit.
fn scene_cited_jump(s: &mut App) {
    scene_cited_hover(s);
    s.seek(150.0);
    s.cited = Some(app::Cited { id: "roadmap".into(), line: 3, until: 1e9, fading: false });
}

/// Playing, with the transcript scrolled away by hand, so it no longer follows.
fn scene_playing_scrolled(s: &mut App) {
    scene_playing(s);
    s.playback = Some(app::Playback { id: "roadmap".into(), position: 1_910.0, playing: true });
    s.following = false;
}

/// Playing at one and a half times the speed.
fn scene_playing_fast(s: &mut App) {
    scene_playing(s);
    s.speed = 1.5;
}

/// A two-hour meeting of 2,000 turns, playing near the end.
fn scene_long(s: &mut App) {
    scene_after(s);
    let m = s.meeting_mut("roadmap").expect("the roadmap meeting is in the library");
    let said = m.transcript.clone();
    m.transcript = (0..2000).map(|i| app::Turn { at: i as u32 * 3 + 5, ..said[i % said.len()].clone() }).collect();
    (m.seconds, m.minutes) = (6010, 101);
    s.playback = Some(app::Playback { id: "roadmap".into(), position: 5_400.0, playing: true });
}

/// The finished notes open as Markdown, with a change typed in.
fn scene_editing(s: &mut App) {
    scene_after(s);
    s.edit_notes();
    if let Some(editing) = &mut s.editing {
        editing.edit = TextEdit::new(editing.edit.text.replacen("## Pricing", "## Pricing, agreed", 1));
        editing.edit.focused = true;
    }
}

fn scene_no_transcript(s: &mut App) {
    scene_after(s);
    s.transcript_visible = false;
}

fn scene_renaming(s: &mut App) {
    scene_after(s);
    s.renaming = Some(app::Renaming { voice: 2, edit: TextEdit::new("Jonas"), line: None });
}

/// A name being typed on a line of the transcript.
fn scene_renaming_line(s: &mut App) {
    scene_after(s);
    s.renaming = Some(app::Renaming { voice: 1, edit: TextEdit::new("Marcus Feld"), line: Some(7) });
}

/// Speaker 3 named after the notes were written.
fn scene_names_changed(s: &mut App) {
    scene_after(s);
    s.accept_guess(2);
}

/// Writing the notes again failed, and the old notes are still there.
fn scene_rewrite_failed(s: &mut App) {
    scene_names_changed(s);
    let m = s.meeting_mut("roadmap").expect("the roadmap meeting is in the library");
    m.problem = Some("Couldn’t write the notes again: the notes model needs an API key. Add one in Settings.".into());
}

/// The notepad during a recording, after Mark moment wrote a time and some words with it.
fn scene_marking(s: &mut App) {
    scene_during(s);
    s.pad = TextEdit::new("Hamburg needs SAML\n[13:32] they won’t sign without it");
    let end = s.pad.text.len();
    s.pad.set_caret(end);
}

/// The notepad during a call with spellcheck turned on.
fn scene_pad_spelling(s: &mut App) {
    scene_marking(s);
    s.experimental.spellcheck = true;
    s.pad = TextEdit::new(
        "Hamburg needs SAML\n[13:32] they won’t recieve it without a signature\nmail priya@example.com or see https://example.com/pricng",
    );
}

/// A notepad of 5,000 words, for timing what typing into a long one costs.
fn scene_marking_long(s: &mut App) {
    scene_during(s);
    let words =
        ["pricing", "they", "recieve", "the", "hamburg", "needs", "wrong", "notes", "[13:32]", "SAML", "next", "week"];
    let text: Vec<String> = (0..5000)
        .map(|i| words[(i * 7 + i / 11) % words.len()].to_string())
        .collect::<Vec<_>>()
        .chunks(12)
        .map(|c| c.join(" "))
        .collect();
    s.pad = TextEdit::new(text.join("\n"));
}

/// My notes of a finished meeting, two of its lines written at a marked moment.
fn scene_marked(s: &mut App) {
    scene_after(s);
    s.meeting_mut("roadmap").expect("the roadmap meeting is in the library").notes =
        "Pricing for Hamburg\n[13:32] SSO is a hard requirement?\n[1:02:05] a time past the end stays text\n[16:40]"
            .into();
    s.tab = NotesTab::Mine;
}

fn scene_during(s: &mut App) {
    library(s);
    let m = s.meeting_mut("roadmap").expect("the roadmap meeting is in the library");
    m.stage = Stage::Recording;
    m.when = "now".into();
    m.others.clear();
    m.has_you = false;
    m.transcript.clear();
    m.doc = Default::default();
    m.markdown.clear();
    (m.heard_by, m.written_by) = (None, None);
    let notes: Vec<&str> = m.notes.lines().take(4).collect();
    s.pad = TextEdit::new(notes.join("\n"));
    s.live = Some(Live {
        id: "roadmap".into(),
        base: 812.0,
        since: 0.0,
        mic: 0.0,
        system: 0.0,
        heard: fixtures::heard(812.0, |_, levels| levels),
        source: Some("Firefox".into()),
        problems: Vec::new(),
        alerts: Default::default(),
        call_ended: false,
        started_by: None,
        rough: None,
        rough_away: None,
    });
    s.select("roadmap");
}

/// The rough transcript on, twelve minutes into the call.
fn scene_live(s: &mut App) {
    scene_during(s);
    let lines = [
        (false, 744, "So on pricing, the thing we keep hearing is that the starter tier is too thin to be worth it."),
        (true, 751, "Right, and the jump to team is steep."),
        (false, 755, "Exactly. Priya had the numbers on how many trials stall at that step."),
        (false, 768, "It was about a third of them, mostly teams of two or three people who never invite anyone else."),
        (true, 779, "Then a smaller team plan might do more than a discount."),
        (false, 786, "Maybe. I'd want to see what it does to the annual deals before we commit to anything like that."),
        (true, 797, "Fair. Can you pull the last two quarters?"),
        (false, 802, "Yeah, I'll have it by Thursday."),
    ];
    let live = s.live.as_mut().expect("the scene is recording");
    live.rough = Some(app::Rough {
        state: app::RoughState::Listening,
        lines: lines
            .iter()
            .enumerate()
            .map(|(i, &(me, at, text))| app::RoughLine {
                id: i as u64,
                kind: if me { app::RoughKind::Me } else { app::RoughKind::Others },
                at,
                until: at + 5,
                text: text.into(),
            })
            .collect(),
        revision: 1,
    });
}

/// The rough transcript on, its models still downloading.
fn scene_live_models(s: &mut App) {
    scene_during(s);
    let live = s.live.as_mut().expect("the scene is recording");
    live.rough = Some(app::Rough { state: app::RoughState::GettingModels(Some(42)), lines: Vec::new(), revision: 1 });
}

/// The rough transcript fell behind and skipped some of the call.
fn scene_live_skipped(s: &mut App) {
    scene_live(s);
    let rough = s.live.as_mut().and_then(|live| live.rough.as_mut()).expect("the scene has a rough transcript");
    let skipped = app::RoughLine { id: 99, kind: app::RoughKind::Skipped, at: 791, until: 796, text: String::new() };
    rough.lines.insert(6, skipped);
}

/// Nothing has come from the others for most of a minute while you talk: the card says so.
fn scene_during_quiet(s: &mut App) {
    scene_during(s);
    let live = s.live.as_mut().expect("the scene is recording");
    live.heard = fixtures::heard(live.base, |ago, (mic, system)| (mic, if ago < 42.0 { 0.0 } else { system }));
}

/// The call is over while its meeting is open: the prompt sits around the Stop button.
fn scene_call_ended(s: &mut App) {
    scene_during(s);
    s.live.as_mut().expect("the scene is recording").call_ended = true;
}

/// The call is over while another meeting is open: the prompt sits in the header.
fn scene_call_ended_away(s: &mut App) {
    scene_call_ended(s);
    s.select("crit");
}

fn scene_no_mic(s: &mut App) {
    scene_during(s);
    let live = s.live.as_mut().expect("the scene is recording");
    live.problems = vec!["The microphone is not being recorded: no target node available".into()];
    live.heard = fixtures::heard(live.base, |_, (_, system)| (0.0, system));
    live.call_ended = true;
}

fn scene_working(s: &mut App) {
    scene_during(s);
    s.live = None;
    let m = s.meeting_mut("roadmap").expect("the roadmap meeting is in the library");
    m.stage = Stage::Transcribing;
    m.notes = m.notes.lines().take(4).collect::<Vec<_>>().join("\n");
}

/// A Meet recording a third read, its card open.
fn scene_import_progress(s: &mut App) {
    library(s);
    let mut import = app::Import::of(std::path::Path::new("Q1 roadmap review (2026-11-10 14:00 GMT-5).mp4"));
    import.progress = 0.34;
    s.import = Some(import);
}

/// A file that wasn’t a recording Runola reads: the card says why, and that nothing was added.
fn scene_import_failed(s: &mut App) {
    library(s);
    let mut import = app::Import::of(std::path::Path::new("Board call.wma"));
    import.failed = Some(runola_core::import::detect(&[0x30, 0x26, 0xB2, 0x75]).unwrap_err().0);
    s.import = Some(import);
}

/// An imported recording being transcribed: one track, nobody is "Me".
fn scene_imported(s: &mut App) {
    scene_working(s);
    let m = s.meeting_mut("roadmap").expect("the roadmap meeting is in the library");
    m.imported = Some("Q1 roadmap review (2026-11-10 14:00 GMT-5).mp4".into());
    m.notes.clear();
}

/// A recording dragged over the window.
fn scene_import_drop(s: &mut App) {
    scene_after(s);
    s.dropping = true;
}

fn scene_interrupted(s: &mut App) {
    library(s);
    s.select("standup");
}

fn scene_failed(s: &mut App) {
    library(s);
    s.select("retro");
}

/// Writing the notes failed after the transcript came back.
fn scene_notes_failed(s: &mut App) {
    library(s);
    let m = s.meeting_mut("retro").expect("the retro meeting is in the library");
    fixtures::transcribe(m);
    m.problem = Some("The notes model needs an API key. Add one in Settings, or set OPENCODE_API_KEY.".into());
    s.select("retro");
}

/// A meeting just moved to the trash, with the toast offering it back.
fn scene_trashed(s: &mut App) {
    library(s);
    s.select("dana");
    s.trash("dana");
}

/// The transcript called up over the card in a window too narrow for it: try `--size 760x700`.
fn scene_transcript_floating(s: &mut App) {
    scene_after(s);
    // As called up at the width the window is first laid out at.
    s.peek = Some((app::Panel::Transcript, 1));
}

fn scene_downloading(s: &mut App) {
    scene_working(s);
    s.transcribes_here = true;
    s.meeting_mut("roadmap").expect("the roadmap meeting is in the library").downloading = Some(42);
}

/// Transcribing on this machine, 40% through after two minutes.
fn scene_transcribing_here(s: &mut App) {
    scene_working(s);
    s.transcribes_here = true;
    let now = s.now;
    let m = s.meeting_mut("roadmap").expect("the roadmap meeting is in the library");
    m.step = Some(Step::Transcribing(Progress::Done(0.4)));
    m.time_left.observe(now - 120.0, 0.08);
    m.time_left.observe(now, 0.4);
}

/// Soniox at each of its stages: `uploading`, `at-soniox`, `fetching`.
fn scene_at_soniox(s: &mut App, progress: Progress) {
    scene_working(s);
    s.meeting_mut("roadmap").expect("the roadmap meeting is in the library").step = Some(Step::Transcribing(progress));
}

fn scene_uploading(s: &mut App) {
    scene_at_soniox(s, Progress::Uploading(0.63));
}

fn scene_soniox_transcribing(s: &mut App) {
    scene_at_soniox(s, Progress::AtService);
}

fn scene_fetching(s: &mut App) {
    scene_at_soniox(s, Progress::Fetching);
}

/// A long transcript written up in parts.
fn scene_writing_parts(s: &mut App) {
    scene_working(s);
    let m = s.meeting_mut("roadmap").expect("the roadmap meeting is in the library");
    m.stage = Stage::Writing;
    m.step = Some(Step::Writing(Writing::Part { part: 2, parts: 4 }));
}

fn scene_write_up_stopped(s: &mut App) {
    scene_writing_parts(s);
    s.stop_write_up();
}

fn scene_rewriting_from_scratch(s: &mut App) {
    scene_after(s);
    s.write_up_again("roadmap");
}

fn scene_restored_window(s: &mut App) {
    library(s);
    window_state::restore(
        s,
        &runola_core::paths::WindowState {
            size: (1080.0, 660.0),
            sidebar_visible: false,
            sidebar_width: runola_core::paths::DEFAULT_SIDEBAR_WIDTH,
            transcript_visible: true,
            transcript_width: 288.0,
            meeting_uid: Some("crit".into()),
        },
    );
}

fn scene_restored_sidebar(s: &mut App) {
    library(s);
    window_state::restore(
        s,
        &runola_core::paths::WindowState {
            size: (1080.0, 660.0),
            sidebar_visible: true,
            sidebar_width: 265.0,
            transcript_visible: false,
            transcript_width: 288.0,
            meeting_uid: Some("crit".into()),
        },
    );
}

fn scene_settings_local(s: &mut App) {
    scene_settings(s);
    let draft = s.settings.as_mut().expect("the scene opened settings");
    (draft.local, draft.page) = (true, app::Page::Transcription);
}

/// Cohere Transcribe chosen, told the meetings are in Japanese.
fn scene_settings_cohere(s: &mut App) {
    scene_settings_local(s);
    let draft = s.settings.as_mut().expect("the scene opened settings");
    (draft.local_model, draft.language) = (runola_core::config::LocalModel::Cohere, "ja".into());
    draft.model_download = 2_352_361_856;
}

/// Opening Settings just removed Cohere Transcribe 03-2026, for someone on Parakeet.
fn scene_settings_upgraded(s: &mut App) {
    scene_settings_local(s);
    s.settings.as_mut().expect("the scene opened settings").freed = 2_410_655_232;
}

/// The same, for someone who had chosen Cohere, downloading Transcribe 2 ahead of time.
fn scene_settings_upgrading(s: &mut App) {
    scene_settings_local(s);
    let draft = s.settings.as_mut().expect("the scene opened settings");
    (draft.local_model, draft.language) = (runola_core::config::LocalModel::Cohere, "auto".into());
    (draft.freed, draft.model_download) = (2_410_655_232, 2_352_361_856);
    draft.model_fetch = app::ModelFetch::Fetching(Some(42));
}

/// What's new, shown once after updating.
fn scene_whats_new(s: &mut App) {
    scene_after(s);
    s.whats_new = true;
}

/// The sheet of keyboard shortcuts, over a finished meeting.
fn scene_shortcuts(s: &mut App) {
    scene_after(s);
    s.shortcuts = true;
}

/// The first-run walkthrough at `step`, over an empty library.
fn onboarding(s: &mut App, step: app::WalkStep) {
    library(s);
    let mut walk = app::Onboarding::from(&runola_core::config::Config::default());
    walk.step = step;
    s.onboarding = Some(walk);
}

fn scene_onboarding(s: &mut App) {
    onboarding(s, app::WalkStep::Welcome);
}

fn scene_onboarding_where(s: &mut App) {
    onboarding(s, app::WalkStep::Where);
}

fn scene_onboarding_model(s: &mut App) {
    onboarding(s, app::WalkStep::Details);
}

fn scene_onboarding_cohere(s: &mut App) {
    onboarding(s, app::WalkStep::Details);
    let walk = s.onboarding.as_mut().expect("the scene opened the walkthrough");
    walk.model = runola_core::config::LocalModel::Cohere;
}

fn scene_onboarding_soniox(s: &mut App) {
    onboarding(s, app::WalkStep::Details);
    s.onboarding.as_mut().expect("the scene opened the walkthrough").local = false;
}

fn scene_onboarding_folder(s: &mut App) {
    onboarding(s, app::WalkStep::Folder);
}

fn scene_onboarding_ready(s: &mut App) {
    onboarding(s, app::WalkStep::Ready);
    let walk = s.onboarding.as_mut().expect("the scene opened the walkthrough");
    walk.notes.land(fixtures::walk_notes());
}

/// The notes step, with ChatGPT, Claude and Copilot's apps here and OpenCode running.
fn scene_onboarding_notes(s: &mut App) {
    onboarding(s, app::WalkStep::Notes);
    let walk = s.onboarding.as_mut().expect("the scene opened the walkthrough");
    walk.notes.land(fixtures::walk_notes());
}

/// The notes step while it is still looking.
fn scene_onboarding_notes_looking(s: &mut App) {
    onboarding(s, app::WalkStep::Notes);
}

/// The notes step with nothing found but OpenCode: every plan's app is missing.
fn scene_onboarding_notes_none(s: &mut App) {
    onboarding(s, app::WalkStep::Notes);
    let walk = s.onboarding.as_mut().expect("the scene opened the walkthrough");
    let mut found = fixtures::walk_notes();
    found.plans.clear();
    found.opencode = Err("OpenCode isn't running on this computer".into());
    walk.notes.land(found);
}

/// Settings → Notes writing with a ChatGPT plan.
fn scene_settings_notes_plan(s: &mut App) {
    scene_settings_notes(s);
    let draft = s.settings.as_mut().expect("the scene opened settings");
    draft.notes.via = app::NotesVia::Plan(runola_core::notes::plans::Plan::ChatGpt);
    draft.notes.plan_model = "gpt-6.2-sol".into();
    if let Some(found) = &mut draft.notes.found {
        found.plans = fixtures::walk_notes().plans;
    }
}

/// Recording a call an assistant started, which the window says.
fn scene_assistant_recording(s: &mut App) {
    scene_during(s);
    if let Some(live) = &mut s.live {
        live.started_by = Some("Claude Code".into());
    }
}

fn scene_settings_assistants(s: &mut App) {
    scene_settings(s);
    s.settings.as_mut().expect("the scene opened settings").page = app::Page::Assistants;
}

fn scene_settings_command_line(s: &mut App) {
    scene_settings(s);
    s.settings.as_mut().expect("the scene opened settings").page = app::Page::CommandLine;
}

/// The Notes page with OpenCode running here, writing with its default model.
fn scene_settings_notes(s: &mut App) {
    scene_settings(s);
    s.settings.as_mut().expect("the scene opened settings").page = app::Page::Notes;
}

/// LM Studio here, with a model loaded at too short a context for a long meeting.
fn scene_settings_notes_local(s: &mut App) {
    scene_settings_notes(s);
    let draft = s.settings.as_mut().expect("the scene opened settings");
    draft.notes.via = app::NotesVia::Endpoint(runola_core::notes::local::Preset::LmStudio);
    draft.notes_url = TextEdit::new(runola_core::notes::local::Preset::LmStudio.base_url());
    draft.notes_model = TextEdit::new("qwen3-8b");
    draft.notes.template = "standup".into();
}

/// OpenCode chosen, but not running, on a computer with no keyring.
fn scene_settings_notes_missing(s: &mut App) {
    scene_settings_notes(s);
    let draft = s.settings.as_mut().expect("the scene opened settings");
    if let Some(found) = &mut draft.notes.found {
        found.opencode = Err("OpenCode isn't running on this computer".into());
    }
    draft.notes.opencode_model = "opencode-go/glm-5.3-flash".into();
}

/// Another endpoint, on this computer, with no key; no keyring here.
fn scene_settings_notes_custom(s: &mut App) {
    scene_settings_notes(s);
    let draft = s.settings.as_mut().expect("the scene opened settings");
    draft.notes.via = app::NotesVia::Endpoint(runola_core::notes::local::Preset::Custom);
    draft.notes_url = TextEdit::new("http://localhost:8080/v1");
    draft.notes_model = TextEdit::new("llama-4-scout");
    draft.notes.no_keyring = true;
}

fn scene_settings_updates(s: &mut App) {
    scene_settings(s);
    s.settings.as_mut().expect("the scene opened settings").page = app::Page::Updates;
}

/// Action items turned on, People still off.
fn scene_settings_experimental(s: &mut App) {
    scene_settings(s);
    s.experimental.action_items = true;
    s.settings.as_mut().expect("the scene opened settings").page = app::Page::Experimental;
}

/// A new version downloaded, waiting for a restart.
fn scene_update_ready(s: &mut App) {
    scene_after(s);
    s.updater.made_up("0.2.0");
}

/// Choosing to keep recordings for 30 days, which asks first: some are older.
fn scene_settings_keep(s: &mut App) {
    scene_settings(s);
    let keep = runola_core::retention::KeepAudio::Days30;
    s.settings.as_mut().expect("the scene opened settings").recording.asked =
        Some(app::KeepAsked { keep, due: Some(fixtures::due(keep)), counting: None });
}

/// A meeting whose recording was deleted for its age: its notes and transcript, no player.
fn scene_audio_removed(s: &mut App) {
    scene_after(s);
    if let Some(m) = s.meeting_mut("roadmap") {
        m.audio_removed = Some(30);
    }
}

fn scene_offer(s: &mut App) {
    scene_after(s);
    s.offer = Some("Firefox".into());
}

fn scene_settings(s: &mut App) {
    scene_after(s);
    let opening = fixtures::assistants();
    s.settings = Some(app::SettingsDraft {
        page: app::Page::Recording,
        assistants: opening.assistants,
        access: opening.access,
        clients: opening.clients,
        other: false,
        activity: opening.activity,
        autostart: opening.autostart,
        cli: opening.cli,
        soniox_key: TextEdit::new("soniox-key-goes-here"),
        notes_url: TextEdit::new(runola_core::notes::ZEN_BASE_URL),
        notes_model: TextEdit::new(runola_core::notes::DEFAULT_MODEL),
        notes_key: TextEdit::new(""),
        notes: fixtures::notes(),
        local: false,
        local_model: runola_core::config::LocalModel::Parakeet,
        language: "en".into(),
        library: "~/Documents/Runola".into(),
        library_was: "~/Documents/Runola".into(),
        microphone: Some("airpods".into()),
        microphones: fixtures::microphones(),
        recording: app::RecordingDraft { footprint: Some(Ok(fixtures::footprint())), ..Default::default() },
        live: false,
        live_download: 0,
        live_fetch: app::ModelFetch::Idle,
        model_download: 0,
        model_fetch: Default::default(),
        freed: 0,
        problem: None,
    });
}

/// The rough transcript turned on, and its download failed.
fn scene_settings_live_failed(s: &mut App) {
    scene_settings_live(s);
    let draft = s.settings.as_mut().expect("the scene opened settings");
    draft.live = true;
    draft.live_fetch = app::ModelFetch::Failed("downloading the parakeet-tdt-0.6b-v3 model: connecting".into());
}

/// The rough transcript about to be turned on, before the models are here.
fn scene_settings_live(s: &mut App) {
    scene_settings_local(s);
    let draft = s.settings.as_mut().expect("the scene opened settings");
    draft.live_download = 878_818_912;
}

/// A named starting state for headless renders.
type Scene = (&'static str, fn(&mut App));

const SCENES: &[Scene] = &[
    ("home", scene_home),
    ("starting-recording", scene_starting_recording),
    ("home-no-action-items", scene_home_no_action_items),
    ("home-empty", scene_home_empty),
    ("during", scene_during),
    ("marking", scene_marking),
    ("marked", scene_marked),
    ("pad-long", scene_marking_long),
    ("pad-spelling", scene_pad_spelling),
    ("live", scene_live),
    ("live-models", scene_live_models),
    ("live-skipped", scene_live_skipped),
    ("assistant-recording", scene_assistant_recording),
    ("settings-assistants", scene_settings_assistants),
    ("settings-command-line", scene_settings_command_line),
    ("no-mic", scene_no_mic),
    ("during-quiet", scene_during_quiet),
    ("call-ended", scene_call_ended),
    ("call-ended-away", scene_call_ended_away),
    ("working", scene_working),
    ("write-up-stopped", scene_write_up_stopped),
    ("rewriting-from-scratch", scene_rewriting_from_scratch),
    ("restored-window", scene_restored_window),
    ("restored-sidebar", scene_restored_sidebar),
    ("after", scene_after),
    ("notes-unsaved", scene_notes_unsaved),
    ("notes-unsaved-gone", scene_notes_unsaved_gone),
    ("confirm-unsaved-trash", scene_confirm_unsaved_trash),
    ("notes-recovered", scene_notes_recovered),
    ("home-unsaved", scene_home_unsaved),
    ("kept-recording", scene_kept_recording),
    ("menu-more", scene_menu_more),
    ("menu-model", scene_menu_model),
    ("menu-template", scene_menu_template),
    ("mine", scene_mine),
    ("find", scene_find),
    ("search", scene_search),
    ("search-line", scene_search_line),
    ("palette", scene_palette),
    ("palette-results", scene_palette_results),
    ("palette-choice", scene_palette_choice),
    ("ask-answering", scene_ask_answering),
    ("ask-answer", scene_ask_answer),
    ("ask-all", scene_ask_all),
    ("ask-no-provider", scene_ask_no_provider),
    ("playing", scene_playing),
    ("cited", scene_cited),
    ("cited-hover", scene_cited_hover),
    ("cited-jump", scene_cited_jump),
    ("playing-scrolled", scene_playing_scrolled),
    ("playing-fast", scene_playing_fast),
    ("long", scene_long),
    ("editing", scene_editing),
    ("renaming", scene_renaming),
    ("renaming-line", scene_renaming_line),
    ("names-changed", scene_names_changed),
    ("rewrite-failed", scene_rewrite_failed),
    ("no-transcript", scene_no_transcript),
    ("import-progress", scene_import_progress),
    ("import-failed", scene_import_failed),
    ("imported", scene_imported),
    ("import-drop", scene_import_drop),
    ("interrupted", scene_interrupted),
    ("failed", scene_failed),
    ("notes-failed", scene_notes_failed),
    ("trashed", scene_trashed),
    ("transcript-floating", scene_transcript_floating),
    ("offer", scene_offer),
    ("settings", scene_settings),
    ("settings-local", scene_settings_local),
    ("settings-cohere", scene_settings_cohere),
    ("settings-upgraded", scene_settings_upgraded),
    ("settings-upgrading", scene_settings_upgrading),
    ("whats-new", scene_whats_new),
    ("shortcuts", scene_shortcuts),
    ("settings-live", scene_settings_live),
    ("settings-live-failed", scene_settings_live_failed),
    ("onboarding", scene_onboarding),
    ("onboarding-folder", scene_onboarding_folder),
    ("onboarding-where", scene_onboarding_where),
    ("onboarding-model", scene_onboarding_model),
    ("onboarding-cohere", scene_onboarding_cohere),
    ("onboarding-soniox", scene_onboarding_soniox),
    ("onboarding-ready", scene_onboarding_ready),
    ("onboarding-notes", scene_onboarding_notes),
    ("onboarding-notes-looking", scene_onboarding_notes_looking),
    ("onboarding-notes-none", scene_onboarding_notes_none),
    ("settings-notes-plan", scene_settings_notes_plan),
    ("settings-notes", scene_settings_notes),
    ("settings-notes-local", scene_settings_notes_local),
    ("settings-notes-missing", scene_settings_notes_missing),
    ("settings-notes-custom", scene_settings_notes_custom),
    ("downloading", scene_downloading),
    ("transcribing-here", scene_transcribing_here),
    ("uploading", scene_uploading),
    ("soniox-transcribing", scene_soniox_transcribing),
    ("fetching", scene_fetching),
    ("writing-parts", scene_writing_parts),
    ("settings-updates", scene_settings_updates),
    ("settings-experimental", scene_settings_experimental),
    ("settings-keep", scene_settings_keep),
    ("audio-removed", scene_audio_removed),
    ("update-ready", scene_update_ready),
    ("action-items", scene_action_items),
    ("action-items-mine", scene_action_items_mine),
    ("action-items-done", scene_action_items_done),
    ("action-items-ticked", scene_action_items_ticked),
    ("from-action-items", scene_from_action_items),
    ("notes-grouped", scene_notes_grouped),
    ("after-ticked", scene_after_ticked),
    ("people", scene_people),
    ("person", scene_person),
    ("person-renaming", scene_person_renaming),
    ("person-rename", scene_person_rename),
    ("person-merge", scene_person_merge),
];

/// Warnings, and what playback says it did, to the terminal and to `runola.log` in the state
/// folder: an app opened from the Finder or a launcher has no terminal to read.
struct StderrLog;

/// The log file, started afresh once it passes this size.
const LOG_LIMIT: u64 = 1 << 20;

static LOG_FILE: std::sync::OnceLock<Option<std::sync::Mutex<std::fs::File>>> = std::sync::OnceLock::new();

fn log_file() -> Option<&'static std::sync::Mutex<std::fs::File>> {
    LOG_FILE
        .get_or_init(|| {
            let path = runola_core::paths::state_dir().ok()?.join("runola.log");
            let long = std::fs::metadata(&path).is_ok_and(|meta| meta.len() > LOG_LIMIT);
            let file =
                std::fs::OpenOptions::new().create(true).append(!long).write(true).truncate(long).open(&path).ok()?;
            Some(std::sync::Mutex::new(file))
        })
        .as_ref()
}

impl log::Log for StderrLog {
    fn enabled(&self, meta: &log::Metadata) -> bool {
        // The audio decoders' notes on a file's layout are for their developers.
        (meta.level() <= log::Level::Warn && !meta.target().starts_with("symphonia"))
            || meta.target().starts_with("runola_core::playback")
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let level = record.level().as_str().to_lowercase();
        eprintln!("runola: {level}: {}", record.args());
        if let Some(file) = log_file()
            && let Ok(mut file) = file.lock()
        {
            use std::io::Write as _;
            let _ = writeln!(file, "{} {level}: {}", jiff::ZonedDateTime::now().strftime("%F %T"), record.args());
        }
    }

    fn flush(&self) {}
}

/// What a restart after an update starts with: the service stays the service, and nothing a
/// hotkey asked for (`--toggle`) is done again.
pub fn restart_args() -> Vec<std::ffi::OsString> {
    if SERVICE.load(Ordering::Relaxed) { vec!["service".into()] } else { Vec::new() }
}

fn command_result(result: Result<control::Reply, CallError>) -> std::process::ExitCode {
    match result {
        Ok(reply) => {
            // A refused command (e.g. starting twice) doesn't fail a hotkey script.
            if let Some(why) = reply.error {
                eprintln!("runola: {why}");
            } else if reply.pending {
                println!("Recording is starting…");
            } else if reply.cancelled_start {
                println!("Recording start cancelled.");
            }
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("runola: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// Whether the window is asked for as the event loop starts rather than declared open at
/// launch: where the CPU paints the first frame, so that no GPU is started ahead of it.
const OPENS_AFTER_START: bool = cfg!(target_os = "linux");

fn main() -> std::process::ExitCode {
    // Before an update can replace it.
    runola_core::update::remember_exe();
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let first = args.first().and_then(|a| a.to_str()).unwrap_or_default().to_string();
    // `runola list`, `runola mcp` and the rest are the command line, which needs no window.
    if first != "service" && runola_cli::is_command(&first) {
        return runola_cli::run(args);
    }
    let args: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    let service = first == "service";
    SERVICE.store(service, Ordering::Relaxed);
    // Warnings from the core (a meeting that couldn't be read, an upload that couldn't be
    // deleted) go to the terminal and the log file; the window has nowhere to keep them.
    if log::set_logger(&StderrLog).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
    rune::set_app_id("com.zain.runola");
    let headless = rune::is_headless();
    HEADLESS.store(headless, Ordering::Relaxed);

    // `runola --toggle` and friends talk to the Runola that is already running. That is what a
    // compositor hotkey runs. `runola service` with one running has nothing to do.
    let command = args.iter().find_map(|a| desktop::Command::from_flag(a));
    if !headless {
        // Restarted after an update, the old Runola may still be answering for a moment.
        runola_core::update::wait_for_previous();
        let request = match (service, command) {
            (true, _) => runola_core::control::Request::Ping,
            (false, command) => command.unwrap_or(desktop::Command::Show).request(),
        };
        match (command, control::call(&request)) {
            // With no way to ask (a control path too long for a socket) a flag says so, as it
            // does for any other failure: a Runola may be running, so this is neither "stopped"
            // nor a reason to start another.
            (_, result @ Ok(_)) | (Some(_), result @ Err(CallError::Failed(_) | CallError::NoEndpoint)) => {
                return command_result(result);
            }
            (Some(desktop::Command::Toggle | desktop::Command::Start), Err(CallError::NotRunning)) => {
                START_RECORDING.store(true, Ordering::Relaxed)
            }
            (Some(command), Err(_)) => {
                eprintln!("Runola isn't running, so there is nothing to {}.", command.name());
                return std::process::ExitCode::FAILURE;
            }
            (None, Err(_)) => {}
        }
    }

    // Without a display the window can't start, and Rune would only panic saying so.
    let display = ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty()));
    if cfg!(target_os = "linux") && !headless && !display {
        eprintln!(
            "Runola needs a desktop session to run; there is no display here. The command line works without one: `runola help`."
        );
        return std::process::ExitCode::FAILURE;
    }

    // Before the window: its first frame is drawn in the colours the last run ended in,
    // without waiting for the desktop to say again whether it is light or dark.
    appearance::remember(if headless || cfg!(test) { None } else { runola_core::paths::appearance_path().ok() });
    let path = if headless || cfg!(test) { None } else { runola_core::paths::window_state_path().ok() };
    let window_memory = window_state::WindowMemory::open(path);
    let size = window_memory.restored.as_ref().map_or(window_state::DEFAULT_SIZE, |state| state.size);
    let spec = AppSpec {
        min_size: Some(window_state::MIN_SIZE),
        scenes: SCENES,
        fonts: ui::theme::FONTS,
        families: ui::theme::FAMILIES,
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(ui::actions::on_key),
        ..AppSpec::new("Runola", size, App::default, ui::view)
    };
    let mut app = ui::menu::install(rune::App::new(spec))
        .chrome(Chrome { full_size_content: true, traffic_lights: Some((13.0, 13.0)), drag_regions: true })
        .standard_menus()
        .on_quit_request(
            |s: &mut App, _: &mut Tx| {
                if s.can_quit_with_notes() { rune::QuitResponse::Quit } else { rune::QuitResponse::Defer }
            },
        )
        // Closing the window mid-call must not lose the recording.
        .on_quit(|s: &mut App, _: &mut Tx| {
            s.take_offer();
            s.save_pad();
            let _ = s.save_edited_notes();
            window_state::save(s);
            s.stop();
            s.flush_unsaved();
            // What still can't be saved is left where the next launch will find it.
            s.keep_recovery_files();
            desktop::finish_notifications();
        });
    if !headless {
        // With a tray icon, or while there is work in hand, closing the window only hides it.
        // Started as the service, it never quits on its own.
        app = app
            .on_window(window_state::opened)
            .on_window_released(window_state::released)
            .on_window_geometry(window_state::geometry)
            .keep_running()
            .on_close(|s: &mut App, tx: &mut Tx| {
                if !SERVICE.load(Ordering::Relaxed) && !s.outlives_its_window() {
                    #[cfg(target_os = "linux")]
                    if let desktop::TrayRegistration::Pending { closed } = &mut s.tray {
                        *closed = true;
                        window_state::save(s);
                        return;
                    }
                    tx.request_quit();
                } else {
                    window_state::save(s);
                }
            });
        // Rune starts making a GPU as the event loop starts, for any app that opens a window at
        // launch, and on Linux that work holds the main thread up for 6 to 7 ms on its way to
        // the first frame, which the CPU paints and needs no GPU for. An app that starts
        // without a window gets no such head start: its window, opened below before the loop
        // runs, is painted and shown first, and Rune makes the GPU for it once that frame is
        // up. A Mac opens on the GPU and is left as it was.
        if service || OPENS_AFTER_START {
            app = app.windowless();
        }
        if command.is_some() || service {
            // Our own words are not Rune's flags.
            app = app.args(Vec::new());
        }
        desktop::install(app.handle());
        if let Err(e) = desktop::listen() {
            if desktop::another_is_running(&e) {
                // Only this losing instance waits for the winner to start answering.
                if !service {
                    return command_result(desktop::forward_to_winner(command.unwrap_or(desktop::Command::Show)));
                }
                return std::process::ExitCode::SUCCESS;
            }
            eprintln!("warning: the command line, hotkeys and assistants can't reach Runola: {e:#}");
        }
        // Only the instance that owns the library can reserve unfinished work. Read the
        // first window's rows while Rune starts, before any control requests can land.
        let handle = app.handle();
        let worker = std::thread::spawn(move || open_library(std::sync::Arc::new(move || handle.wake())));
        app = app.init(move || App { window_memory, opening: Some(worker), ..App::default() });
    }
    if OPENS_AFTER_START && !headless && !service {
        app.handle().open();
    }
    app.run();
    std::process::ExitCode::SUCCESS
}
