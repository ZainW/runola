//! The first frame is on screen before the GPU exists (Rune paints it on the CPU), so it has to
//! be the frame the window settles on: anything it gets wrong is seen, then seen to jump.

use rune::Env;

use crate::app::App;

/// What is in sight, and where, after `frames` frames of a window of `size` that starts as
/// `state` says, with how opaque. A long list goes on measuring rows below the fold, which nobody sees.
fn laid_out(size: (f32, f32), state: fn(&mut App), frames: usize) -> Vec<(String, [f32; 4], u8)> {
    thread_local!(static STATE: std::cell::Cell<fn(&mut App)> = const { std::cell::Cell::new(|_| {}) });
    STATE.set(state);
    let start = || {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        STATE.get()(&mut app);
        app
    };
    let spec = rune::AppSpec {
        fonts: crate::ui::theme::FONTS,
        families: crate::ui::theme::FAMILIES,
        ..rune::AppSpec::new("Runola", size, start, crate::ui::view)
    };
    let mut rt = rune::App::new(spec).headless_runtime(size, Env::new(false, 1.0));
    for _ in 0..frames {
        rt.frame(1.0 / 60.0);
    }
    rt.elements()
        .into_iter()
        .filter(|el| el.visible[2] > 0.0 && el.visible[3] > 0.0 && !el.path.contains("/scroll-bar/"))
        .map(|el| (el.path, el.visible.map(f32::round), (el.opacity * 100.0).round() as u8))
        .collect()
}

fn first_frame_is_the_settled_one(size: (f32, f32), state: fn(&mut App)) {
    let (first, settled) = (laid_out(size, state, 1), laid_out(size, state, 6));
    let moved: Vec<_> = first.iter().filter(|el| !settled.contains(el)).take(5).collect();
    let appeared: Vec<_> = settled.iter().filter(|el| !first.contains(el)).take(5).collect();
    assert!(moved.is_empty() && appeared.is_empty(), "first frame only: {moved:?}\nlater only: {appeared:?}");
}

#[test]
fn home_opens_where_it_stays() {
    first_frame_is_the_settled_one((1240.0, 820.0), |_| {});
    first_frame_is_the_settled_one((760.0, 460.0), |_| {});
}

#[test]
fn a_meeting_restored_into_a_narrow_window_opens_where_it_stays() {
    // Too narrow for the transcript beside the card, then too narrow for the sidebar as well.
    for width in [1000.0, 760.0] {
        first_frame_is_the_settled_one((width, 560.0), |s| s.select("roadmap"));
    }
}

#[test]
fn a_hidden_sidebar_opens_hidden() {
    first_frame_is_the_settled_one((1240.0, 820.0), |s| {
        s.sidebar_visible = false;
        s.select("roadmap");
    });
    first_frame_is_the_settled_one((760.0, 460.0), |s| s.sidebar_visible = false);
}

#[test]
fn the_walkthrough_opens_where_it_stays() {
    for size in [(1240.0, 820.0), (760.0, 460.0)] {
        first_frame_is_the_settled_one(size, |s| {
            s.onboarding = Some(crate::app::Onboarding::from(&runola_core::config::Config::default()));
        });
    }
}
