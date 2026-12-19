//! Pop-up menus drawn in the window. On the Mac `Tx::popup_menu` opens a native menu. Linux has
//! none: Rune hands each request here instead, and without this every menu in the app (More,
//! the pickers in Settings, the walkthrough's model choice) would answer "dismissed" at once
//! and show nothing.
//!
//! The rows, the keyboard, the screen reader's roles and the fit inside a small window are
//! rune-kit's `Menu`; the look is Runola's.

use std::cell::Cell;

use rune::{Cx, El, Key, KeyEvent, PopupAnchor, PopupMenuRequest, Shadow, Tx};
use rune_kit::{Kit, Menu, MenuCheckPlacement};

use crate::app::App;
use crate::ui::icons as I;
use crate::ui::theme::{GUTTER, Pal, shade, ui};

/// The key of the menu's surface, and the stem of its rows' keys (`menu-item-<id>`).
const KEY: &str = "menu";
/// Between a row and the menu's edge. The menu's corners are 12 and a row's are 7, so the two
/// curves share a centre.
const PADDING: f32 = 5.0;

/// A menu Rune asked the window to draw, until it is answered.
pub struct Open {
    request: PopupMenuRequest,
    /// Where the control that opened it was when the menu was first drawn.
    anchored_at: Cell<Option<[f32; 4]>>,
    /// That control has moved, so the menu no longer points at it.
    adrift: Cell<bool>,
}

/// Takes over the menus Rune can't show natively. On the Mac this changes nothing: its menus
/// stay the system's, because the app doesn't ask for `in_window_popup_menus`.
pub fn install(app: rune::App<App>) -> rune::App<App> {
    app.on_popup_menu(opened).on_focus(window_focus)
}

/// Rune has a menu to show and no native one to show it with.
fn opened(s: &mut App, request: PopupMenuRequest, _: &mut Tx) {
    s.menu = Some(Open { request, anchored_at: Cell::new(None), adrift: Cell::new(false) });
}

/// Whether a menu drawn in the window is open, and so has the keyboard.
pub fn is_open(s: &App) -> bool {
    s.menu.as_ref().is_some_and(|open| open.request.is_open())
}

/// Puts the open menu away unanswered. False when there was none.
pub fn dismiss(s: &mut App, tx: &mut Tx) -> bool {
    if !s.menu.take().is_some_and(|open| open.request.is_open()) {
        return false;
    }
    tx.instant();
    tx.resolve_popup_menu(None);
    true
}

/// Records window focus for recording alerts.
fn window_focus(s: &mut App, focused: bool, _: &mut Tx) {
    s.window_focused = focused;
}

/// Drops requests Rune closed and dismisses menus whose anchor moved.
pub fn tidy(s: &mut App, tx: &mut Tx) -> bool {
    let Some(open) = &s.menu else { return false };
    if !open.request.is_open() {
        s.menu = None;
        return true;
    }
    open.adrift.get() && dismiss(s, tx)
}

/// The kit's menu in Runola's look: a floating thing, so `elevated`, the floating shadow and a
/// hairline that stands in for the shadow in the dark.
fn kit(p: &Pal, base: &Kit) -> Kit {
    let mut k = base.clone();
    // One highlight follows both the pointer and the arrow keys, as in a native menu, and it
    // marks the row Return picks: the stronger of the two fills.
    k.c.surface_raised_hover = p.selected;
    k.c.text_strong = p.text;
    k.c.text_weak = p.tertiary;
    k.c.border_weak = p.line;
    k.elevation.md =
        vec![Shadow { y: 6.0, blur: 24.0, color: shade(if p.dark { 0.5 } else { 0.16 }), ..Shadow::default() }];
    k.radius.md = 12.0;
    k.radius.sm = 7.0;
    // A 20 pt line in 4 pt of padding makes the 28 pt row the chrome's buttons have.
    k.ty.text_small_medium = ui(12.5, 400.0).lh(20.0);
    k.glyph.check_small = &I::CHECK;
    k
}

/// The open menu's layers, for the top of the window: over a sheet and its scrim.
pub fn layers(s: &App, p: &Pal, k: &Kit, cx: &Cx<App>) -> Vec<El> {
    let Some(open) = s.menu.as_ref().filter(|open| open.request.is_open()) else { return Vec::new() };
    // Rune dismisses the menu when its anchor disappears, but keeps it open when the anchor moves.
    if let PopupAnchor::Key(anchor) = open.request.anchor()
        && let Some(now) = cx.layout_with(anchor, |rect| rect.map(f32::round))
    {
        match open.anchored_at.get() {
            None => open.anchored_at.set(Some(now)),
            Some(was) if now != was => open.adrift.set(true),
            Some(_) => {}
        }
    }
    if open.adrift.get() {
        return Vec::new();
    }
    let window = s.window_width.get();
    let mut menu = Menu::from_popup_menu(KEY, &open.request, |s: &mut App, picked, tx: &mut Tx| {
        s.menu = None;
        tx.instant();
        tx.resolve_popup_menu(picked);
    })
    .standard()
    .padding(PADDING)
    .surface_fill(p.elevated)
    .border_color(p.line)
    .check_color(p.text)
    .check_placement(MenuCheckPlacement::Leading);
    if window > 0.0 {
        menu = menu.max_width(window - 2.0 * GUTTER);
    }
    let mut layer = Vec::new();
    menu.build_overlay(&kit(p, k), &mut layer);
    // Last in is the menu's surface (these menus have no submenus).
    if let Some(surface) = layer.pop() {
        layer.push(surface.on_key_preview(
            // Tab leaves a menu, as it leaves a native one. Focus goes back to the control.
            |s: &mut App, ev: &KeyEvent, tx: &mut Tx| ev.key == Key::Tab && dismiss(s, tx),
        ));
    }
    layer
}

/// Only where Rune has no native menu does it hand one over: on the Mac these would open the
/// system's menu, which a test can't see.
#[cfg(all(test, not(any(target_os = "macos", target_os = "windows"))))]
mod tests {
    use rune::{Env, Key, KeyEvent, Mods};

    use super::*;

    fn window(size: (f32, f32)) -> rune::Runtime<App> {
        let made_up = || {
            let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
            app.select("roadmap");
            app
        };
        let spec = rune::AppSpec {
            fonts: crate::ui::theme::FONTS,
            families: crate::ui::theme::FAMILIES,
            poll: Some(|s: &mut App, _, tx: &mut Tx| tidy(s, tx)),
            on_key: Some(crate::ui::actions::on_key),
            ..rune::AppSpec::new("Runola", size, made_up, crate::ui::view)
        };
        let mut rt = install(rune::App::new(spec)).headless_runtime(size, Env::new(false, 1.0));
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

    fn row(id: &str) -> String {
        format!("{KEY}-item-{id}")
    }

    fn focused(rt: &rune::Runtime<App>) -> Option<String> {
        rt.elements().into_iter().find(|el| el.focused).and_then(|el| el.key)
    }

    fn open_more(rt: &mut rune::Runtime<App>) {
        rt.click("more");
        frames(rt);
        assert!(rt.find(&row("rename")).is_some(), "pressing More draws its menu in the window");
    }

    #[test]
    fn more_opens_a_menu_in_the_window_and_a_row_does_what_it_says() {
        let mut rt = window((1240.0, 820.0));
        open_more(&mut rt);
        let menu = rt.elements().into_iter().find(|el| el.role == "menu").expect("a menu, to a screen reader");
        assert!(menu.rect[3] > 0.0);
        assert!(rt.state.open().is_some_and(|m| !m.kept));
        rt.click(&row("keep"));
        frames(&mut rt);
        assert!(rt.state.menu.is_none());
        assert!(rt.find(&row("rename")).is_none(), "the menu goes when a row is picked");
        assert!(rt.state.open().is_some_and(|m| m.kept), "Keep from Assistants kept it");
    }

    #[test]
    fn the_arrows_move_and_return_picks() {
        let mut rt = window((1240.0, 820.0));
        open_more(&mut rt);
        assert_eq!(focused(&rt), Some(row("rename")), "the menu takes the keyboard");
        let lit = |rt: &rune::Runtime<App>| rt.elements().into_iter().any(|el| el.focused && el.focus_visible);
        assert!(!lit(&rt), "opened with the pointer, no row is lit until a key or the pointer picks one");
        // As in a native menu, the first arrow lights the first row.
        press(&mut rt, Key::Down);
        assert!(lit(&rt));
        assert_eq!(focused(&rt), Some(row("rename")));
        press(&mut rt, Key::Down);
        assert_eq!(focused(&rt), Some(row("copy-notes")));
        press(&mut rt, Key::End);
        assert_eq!(focused(&rt), Some(row("trash")));
        press(&mut rt, Key::Home);
        press(&mut rt, Key::Down);
        press(&mut rt, Key::Enter);
        assert!(rt.state.menu.is_none());
        assert_eq!(rt.state.toast.as_ref().map(|(said, _)| said.as_str()), Some("Notes copied"));
    }

    #[test]
    fn escape_and_tab_close_it_and_give_the_keyboard_back_to_more() {
        for key in [Key::Escape, Key::Tab] {
            let mut rt = window((1240.0, 820.0));
            open_more(&mut rt);
            press(&mut rt, Key::Down);
            press(&mut rt, key.clone());
            assert!(rt.state.menu.is_none(), "{key:?} closes the menu");
            assert!(rt.find(&row("rename")).is_none());
            assert_eq!(focused(&rt).as_deref(), Some("more"), "{key:?} returns to the button");
            assert!(rt.state.toast.is_none(), "and picks nothing");
        }
    }

    #[test]
    fn a_press_outside_closes_it_without_pressing_what_is_under_it() {
        let mut rt = window((1240.0, 820.0));
        open_more(&mut rt);
        // Another meeting's row in the sidebar.
        rt.click("crit");
        frames(&mut rt);
        assert!(rt.state.menu.is_none());
        assert_eq!(rt.state.open().map(|m| m.id.as_str()), Some("roadmap"), "the press only closed the menu");
    }

    #[test]
    fn escape_closes_the_menu_before_the_settings_sheet_under_it() {
        let mut rt = window((1240.0, 820.0));
        rt.update(crate::ui::actions::open_settings);
        frames(&mut rt);
        rt.click("keep-audio");
        frames(&mut rt);
        assert!(rt.state.menu.is_some(), "a picker in Settings opens its menu over the sheet");
        press(&mut rt, Key::Escape);
        assert!(rt.state.menu.is_none());
        assert!(rt.state.settings.is_some(), "the sheet stays");
        press(&mut rt, Key::Escape);
        assert!(rt.state.settings.is_none());
    }

    #[test]
    fn the_menu_stays_inside_a_small_window() {
        let size = (760.0, 460.0);
        let mut rt = window(size);
        open_more(&mut rt);
        let [x, y, w, h] = rt.elements().into_iter().find(|el| el.role == "menu").expect("a menu").rect;
        assert!(x >= GUTTER && y >= GUTTER, "{x}, {y}");
        assert!(x + w <= size.0 - GUTTER && y + h <= size.1 - GUTTER, "{x} + {w}, {y} + {h}");
    }

    #[test]
    fn the_menu_closes_when_another_window_takes_over() {
        let mut rt = window((1240.0, 820.0));
        rt.window_focus(true);
        assert!(rt.state.window_focused);
        open_more(&mut rt);
        rt.window_focus(false);
        frames(&mut rt);
        assert!(!rt.state.window_focused);
        assert!(rt.state.menu.is_none());
        assert!(rt.find(&row("rename")).is_none());
        // Rune answered it too: More opens a fresh menu, not one queued behind the old.
        rt.window_focus(true);
        open_more(&mut rt);
    }

    #[test]
    fn the_menu_goes_when_its_button_does() {
        let mut rt = window((1240.0, 820.0));
        open_more(&mut rt);
        // The page changes under the menu, as it does when an assistant trashes the meeting.
        rt.update(|s: &mut App, _| s.selected = None);
        frames(&mut rt);
        frames(&mut rt);
        assert!(rt.state.menu.is_none());
        assert!(rt.find(&row("rename")).is_none());
    }

    #[test]
    fn resizing_closes_the_menu_when_its_button_moves() {
        let mut rt = window((1240.0, 820.0));
        open_more(&mut rt);
        rt.set_viewport((760.0, 560.0), 1.0);
        frames(&mut rt);
        frames(&mut rt);
        assert!(rt.find("more").is_some());
        assert!(rt.find(&row("rename")).is_none());
        assert!(rt.state.menu.is_none());
    }
}
