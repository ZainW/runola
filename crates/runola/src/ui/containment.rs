//! Whatever covers the window keeps the keyboard: Tab walks around inside it and never out into
//! the page behind, where Enter would press something. One check for each thing that
//! [`App::covered`] counts, driven with real key events.

#![cfg(all(test, not(any(target_os = "macos", target_os = "windows"))))]

use rune::{Env, Key, KeyEvent, Mods};

use crate::app::App;

fn window(setup: fn(&mut App)) -> rune::Runtime<App> {
    let size = (1240.0, 820.0);
    let spec = rune::AppSpec {
        fonts: crate::ui::theme::FONTS,
        families: crate::ui::theme::FAMILIES,
        on_key: Some(crate::ui::actions::on_key),
        ..rune::AppSpec::new("Runola", size, App::default, crate::ui::view)
    };
    let mut rt = crate::ui::menu::install(rune::App::new(spec))
        .init(move || {
            let mut app = App::default();
            setup(&mut app);
            app
        })
        .headless_runtime(size, Env::new(false, 1.0));
    frames(&mut rt);
    rt
}

fn frames(rt: &mut rune::Runtime<App>) {
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
}

fn press(rt: &mut rune::Runtime<App>, key: Key) {
    rt.key(KeyEvent { key, mods: Mods::default() });
    frames(rt);
}

/// Where the keyboard is, as the path of the element that has it.
fn focus(rt: &rune::Runtime<App>) -> Option<String> {
    rt.elements().into_iter().find(|el| el.focused).map(|el| el.path)
}

fn library(app: &mut App) {
    app.meetings = crate::fixtures::library();
    app.select("roadmap");
}

#[test]
fn tab_never_leaves_what_covers_the_window() {
    type Setup = fn(&mut App);
    let covers: [(&str, &str, Setup); 8] = [
        ("What's new", "whats-new", |a| {
            library(a);
            a.whats_new = true;
        }),
        ("the shortcuts", "shortcuts", |a| {
            library(a);
            a.shortcuts = true;
        }),
        ("a question", "confirm", |a| {
            library(a);
            a.confirm = Some(crate::ui::confirm::Confirm::new("Sure?", "Really.", "Yes", |_, _| {}));
        }),
        ("renaming everywhere", "rename-confirm", crate::scene_person_rename),
        ("the palette", "palette", crate::scene_palette),
        ("a choice in the palette", "palette", crate::scene_palette_choice),
        ("Settings", "settings", crate::scene_settings),
        ("the walkthrough", "onboarding", crate::scene_onboarding),
    ];
    for (what, inside, setup) in covers {
        let mut rt = window(setup);
        assert!(rt.state.covered(), "{what} covers the window");
        let mut had_focus = false;
        for n in 0..20 {
            press(&mut rt, Key::Tab);
            let at = focus(&rt).unwrap_or_default();
            // The walkthrough's pieces aren't keyed alike; its parts are all `onboard-…`.
            let held = at
                .split('/')
                .any(|part| part.contains(inside) || (inside == "onboarding" && part.starts_with("onboard")));
            assert!(held || at.is_empty(), "{what}: Tab {n} reached {at}");
            had_focus |= !at.is_empty();
        }
        assert!(had_focus, "{what}: Tab found something to focus");
        press(&mut rt, Key::Enter);
        assert!(rt.state.live.is_none(), "{what}: Enter started a recording behind it");
    }
}
