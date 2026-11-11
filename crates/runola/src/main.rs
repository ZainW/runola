//! Runola: a meeting notepad that records the call and writes it up, drawn with Rune.
//!
//! `runola` opens the window on your library and records for real. Rune's own flags render
//! headlessly from made-up meetings, touching nothing on disk:
//! `runola --scene after --size 1240x820 --theme light --snap out.png` (`--list-scenes` names them).

mod app;
mod doc;
mod engine;
mod fixtures;
mod ui;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rune::{AppSpec, Chrome, TextEdit, Tx, Waker};

use app::{App, Live, NotesTab, Stage};
use engine::Engine;

/// Set for headless runs (snapshots, trees, scripts), which use made-up meetings and record nothing.
static HEADLESS: AtomicBool = AtomicBool::new(false);

fn setup(s: &mut App, waker: Waker) {
    if HEADLESS.load(Ordering::Relaxed) {
        return;
    }
    match Engine::open(waker).and_then(|engine| Ok((engine.meetings()?, engine))) {
        Ok((meetings, engine)) => {
            s.meetings = meetings;
            s.engine = Some(engine);
        }
        Err(e) => s.say(format!("Couldn’t open your meetings: {e:#}")),
    }
}

fn poll(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    s.now = clock;
    let mut changed = false;
    if matches!(&s.toast, Some((_, until)) if *until <= clock) {
        s.toast = None;
        changed = true;
    } else if let Some((_, until)) = &s.toast {
        tx.wake_at(*until);
    }
    changed |= s.refilter();
    if !s.title.focused {
        let before = s.selected.clone();
        s.commit_title();
        changed |= before != s.selected;
    }
    if s.engine.is_some() { changed | poll_engine(s, clock, tx) } else { changed | poll_made_up(s, clock, tx) }
}

/// The real library: read the recorder, save the notepad, and land background news.
fn poll_engine(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    let Some(engine) = &mut s.engine else { return false };
    if let (Some((seconds, mic, system)), Some(live)) = (engine.recording(), &mut s.live) {
        (live.base, live.since, live.mic, live.system) = (seconds, clock, mic, system);
        tx.wake_after(Duration::from_millis(100));
        changed = true;
    }
    if let (Some((position, playing)), Some(playback)) = (engine.playback(), &mut s.playback) {
        changed |= playing || playback.playing;
        (playback.position, playback.playing) = (position, playing);
        if playing {
            tx.wake_after(Duration::from_millis(100));
        }
    }
    let updates = engine.updates();
    let (offer, settling) = engine.detect();
    if settling {
        // A call has to stay open for a few seconds before it counts; look again then.
        tx.wake_after(Duration::from_millis(4200));
    }
    if let Some(app) = offer.filter(|_| s.live.is_none()) {
        s.offer = Some(app);
        changed = true;
    }
    // Typing is saved about once a second, so a crash loses almost nothing.
    if s.live.is_some() && s.pad.text != s.pad_saved && clock.fract() < 0.12 {
        s.save_pad();
    }
    for update in updates {
        changed = true;
        s.apply(update);
    }
    changed
}

/// Made-up meetings: stand-in levels, and a write-up that takes a few seconds.
fn poll_made_up(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    if let Some(live) = &mut s.live {
        // You speak in short bursts, they in long ones.
        let wave = |rate: f64, duty: f64| {
            ((clock * rate).sin() > duty) as u8 as f64 * (0.45 + 0.35 * (clock * 9.0).sin().abs())
        };
        live.mic = (0.04 + wave(0.9, 0.55)) as f32;
        live.system = (0.05 + wave(0.5, -0.2)) as f32;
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
        playback.position = (playback.position + (clock - s.played_at).clamp(0.0, 0.5)).min(length);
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
}

fn scene_home(s: &mut App) {
    library(s);
}

fn scene_after(s: &mut App) {
    library(s);
    s.select("roadmap");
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
}

fn scene_playing(s: &mut App) {
    scene_after(s);
    s.playback = Some(app::Playback { id: "roadmap".into(), position: 760.0, playing: true });
}

fn scene_no_transcript(s: &mut App) {
    scene_after(s);
    s.transcript_visible = false;
}

fn scene_renaming(s: &mut App) {
    scene_after(s);
    s.renaming = Some((2, TextEdit::new("Jonas")));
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
        source: Some("Firefox".into()),
    });
    s.select("roadmap");
}

fn scene_working(s: &mut App) {
    scene_during(s);
    s.live = None;
    let m = s.meeting_mut("roadmap").expect("the roadmap meeting is in the library");
    m.stage = Stage::Transcribing;
    m.notes = m.notes.lines().take(4).collect::<Vec<_>>().join("\n");
}

fn scene_interrupted(s: &mut App) {
    library(s);
    s.select("standup");
}

fn scene_failed(s: &mut App) {
    library(s);
    s.select("retro");
}

fn scene_offer(s: &mut App) {
    scene_after(s);
    s.offer = Some("Firefox".into());
}

fn scene_settings(s: &mut App) {
    scene_after(s);
    s.settings = Some(app::SettingsDraft {
        soniox_key: TextEdit::new("soniox-key-goes-here"),
        notes_url: TextEdit::new(runola_core::notes::ZEN_BASE_URL),
        notes_model: TextEdit::new(runola_core::notes::DEFAULT_MODEL),
        notes_key: TextEdit::new(""),
        problem: None,
    });
}

/// A named starting state for headless renders.
type Scene = (&'static str, fn(&mut App));

const SCENES: &[Scene] = &[
    ("home", scene_home),
    ("during", scene_during),
    ("working", scene_working),
    ("after", scene_after),
    ("mine", scene_mine),
    ("find", scene_find),
    ("search", scene_search),
    ("playing", scene_playing),
    ("renaming", scene_renaming),
    ("no-transcript", scene_no_transcript),
    ("interrupted", scene_interrupted),
    ("failed", scene_failed),
    ("offer", scene_offer),
    ("settings", scene_settings),
];

fn main() {
    rune::set_app_id("com.zain.runola");
    let headless =
        std::env::args().any(|a| matches!(a.as_str(), "--snap" | "--tree" | "--script" | "--list-scenes" | "--strip"));
    HEADLESS.store(headless, Ordering::Relaxed);
    let spec = AppSpec {
        min_size: Some((760.0, 460.0)),
        scenes: SCENES,
        fonts: ui::theme::FONTS,
        families: ui::theme::FAMILIES,
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(ui::actions::on_key),
        ..AppSpec::new("Runola", (1240.0, 820.0), App::default, ui::view)
    };
    rune::App::new(spec)
        .chrome(Chrome { full_size_content: true, traffic_lights: Some((13.0, 13.0)), drag_regions: true })
        .standard_menus()
        // Closing the window mid-call must not lose the recording.
        .on_quit(|s: &mut App, _: &mut Tx| {
            s.save_pad();
            s.stop();
        })
        .run();
}
