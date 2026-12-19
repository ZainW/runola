//! Small pieces used across the window: the header's chrome buttons, action buttons, chips,
//! speaker discs and level meters. Measurements match Mrow's `components`.

use rune::{Color, El, Icon, col, el, icon, row, text};

use crate::ui::theme::{MEDIUM, Pal, SEMIBOLD, mono, shortcut, ui};

/// How a chrome button is drawn: a bare icon, a text label, or a field-like box.
#[derive(Clone, Copy, PartialEq)]
pub enum Chrome {
    Icon,
    Text,
    Field,
}

/// A borderless button for the window's chrome, with a fill on hover.
pub struct ChromeButton {
    key: String,
    icon: Option<&'static Icon>,
    icon_size: f32,
    title: String,
    style: Chrome,
    hint: Option<String>,
    /// A few characters drawn inside an icon-only button's icon, as the 15 in a skip arrow.
    inset: Option<String>,
    on: bool,
    enabled: bool,
    width: Option<f32>,
}

impl ChromeButton {
    pub fn new(key: impl Into<String>, title: impl Into<String>) -> ChromeButton {
        ChromeButton {
            key: key.into(),
            icon: None,
            icon_size: 14.0,
            title: title.into(),
            style: Chrome::Icon,
            hint: None,
            inset: None,
            on: false,
            enabled: true,
            width: None,
        }
    }
    pub fn icon(mut self, i: &'static Icon, size: f32) -> Self {
        self.icon = Some(i);
        self.icon_size = size;
        self
    }
    pub fn style(mut self, style: Chrome) -> Self {
        self.style = style;
        self
    }
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
    pub fn inset(mut self, inset: impl Into<String>) -> Self {
        self.inset = Some(inset.into());
        self
    }
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    pub fn width(mut self, w: f32) -> Self {
        self.width = Some(w);
        self
    }

    pub fn build(self, p: &Pal) -> El {
        let field = self.style == Chrome::Field;
        let rest = if !self.enabled {
            p.tertiary
        } else if field || !self.on {
            p.secondary
        } else {
            p.text
        };
        let hovered = if self.enabled && !field { p.text } else { rest };
        let mut b = row()
            .key(self.key)
            .role("button")
            .label(self.title.clone())
            .h(28.0)
            .gap(7.0)
            .center_y()
            .radius(7.0)
            .hover_group();
        if let Some(i) = self.icon {
            let glyph = icon(i, self.icon_size).color(rest).group_color(hovered);
            let mut slot =
                el().w(if self.style == Chrome::Icon { 28.0 } else { self.icon_size }).h(28.0).center().child(glyph);
            if let Some(inset) = &self.inset {
                // Inside the icon's ring, which sits a little below its middle.
                slot = slot.child(
                    el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).pt(1.6).center().inert().child(
                        text(inset.clone())
                            .font(ui(7.0, SEMIBOLD).features("'tnum' 1"))
                            .color(rest)
                            .group_color(hovered)
                            .single_line(),
                    ),
                );
            }
            b = b.child(slot);
        }
        match self.style {
            Chrome::Icon => {
                b = b.w(28.0);
            }
            Chrome::Text | Chrome::Field => {
                b = b.px(10.0).child(
                    text(self.title.clone())
                        .font(ui(12.5, if field { 400.0 } else { MEDIUM }).features("'tnum' 1"))
                        .color(rest)
                        .group_color(hovered)
                        .single_line(),
                );
                if let Some(h) = &self.hint {
                    b = b
                        .child(el().grow(1.0).min_w(14.0))
                        .child(text(h.clone()).font(shortcut(11.0)).color(p.secondary));
                }
            }
        }
        if let Some(w) = self.width {
            b = b.w(w);
        }
        let fill = match self.style {
            Chrome::Field => Some(p.hover),
            _ if self.on && self.enabled => Some(p.hover),
            _ => None,
        };
        if let Some(f) = fill {
            b = b.fill(f);
        }
        let tip = match self.hint {
            Some(h) => format!("{}  {h}", self.title),
            None => self.title,
        };
        b = b.help(tip);
        if self.enabled {
            b.focusable(true).keyboard_focus_only().hover(if field { p.selected } else { p.hover }).press(p.hover)
        } else {
            b.disabled(true)
        }
    }
}

/// A shortcut hint written with the Mac's glyphs ("⌘K"), as this platform labels it: unchanged
/// on macOS, "Ctrl+K" elsewhere.
pub fn keys(mac: &str) -> String {
    if cfg!(target_os = "macos") { mac.to_string() } else { off_mac(mac) }
}

fn off_mac(mac: &str) -> String {
    let mut out = String::new();
    let mut chars = mac.chars().peekable();
    while let Some(c) = chars.next() {
        if !matches!(c, '⌃' | '⌥' | '⇧' | '⌘') {
            match c {
                '↩' => out.push_str("Enter"),
                '⇥' => out.push_str("Tab"),
                c => out.push(c),
            }
            continue;
        }
        let (mut ctrl, mut alt, mut shift) = (false, false, false);
        let mut m = Some(c);
        while let Some(g) = m {
            match g {
                '⌃' | '⌘' => ctrl = true,
                '⌥' => alt = true,
                _ => shift = true,
            }
            m = chars.next_if(|n| matches!(n, '⌃' | '⌥' | '⇧' | '⌘'));
        }
        for (on, name) in [(ctrl, "Ctrl+"), (alt, "Alt+"), (shift, "Shift+")] {
            if on {
                out.push_str(name);
            }
        }
        match chars.next() {
            Some('↩') => out.push_str("Enter"),
            Some(',') => out.push(','),
            Some(k) => out.extend(k.to_uppercase()),
            None => {}
        }
    }
    out
}

/// A rounded button with an icon and title; `prominent` fills it with the accent.
pub fn action_button(
    p: &Pal,
    key: impl Into<String>,
    glyph: Option<&'static Icon>,
    title: &str,
    prominent: bool,
    enabled: bool,
) -> El {
    // A disabled primary button goes neutral rather than a dimmed accent, which reads as muddy.
    let prominent = prominent && enabled;
    let ink = if prominent {
        p.paper
    } else if enabled {
        p.text
    } else {
        p.tertiary
    };
    let mut b = row()
        .key(key.into())
        .role("button")
        .label(title.to_string())
        .h(30.0)
        .px(12.0)
        .gap(6.0)
        .center_y()
        .radius(8.0)
        .fill(if prominent { p.accent_fill } else { p.elevated });
    if !prominent {
        b = b.border(1.0, p.line);
    }
    if let Some(i) = glyph {
        b = b.child(icon(i, 13.0).color(ink));
    }
    b = b.child(text(title.to_string()).font(ui(12.5, SEMIBOLD)).color(ink).single_line());
    if enabled {
        let b = b.focusable(true).keyboard_focus_only();
        let b = if prominent {
            b.hover_fill(p.accent_fill_over).press_fill(p.accent_fill_over)
        } else {
            b.hover(p.hover).press(p.hover)
        };
        b.press_scale(0.98)
    } else {
        b.disabled(true)
    }
}

/// A secondary button for an action that deletes something: red words, never the fill that
/// marks the one primary action.
pub fn destructive_button(p: &Pal, key: impl Into<String>, title: &str) -> El {
    row()
        .key(key.into())
        .role("button")
        .label(title.to_string())
        .h(30.0)
        .px(12.0)
        .center_y()
        .radius(8.0)
        .fill(p.elevated)
        .border(1.0, p.line)
        .focusable(true)
        .keyboard_focus_only()
        .child(text(title.to_string()).font(ui(12.5, SEMIBOLD)).color(p.red).single_line())
        .hover(p.hover)
        .press(p.hover)
        .press_scale(0.98)
}

/// A small rounded tag: durations, engines, states.
pub fn chip(p: &Pal, glyph: Option<&'static Icon>, label: &str, tint: Color, fill: Option<Color>, is_mono: bool) -> El {
    let mut c = row().h(22.0).px(8.0).gap(5.0).center_y().radius(6.0).fill(fill.unwrap_or(p.hover));
    if let Some(i) = glyph {
        c = c.child(icon(i, 11.0).color(tint));
    }
    let font = if is_mono { mono(11.0, 400.0) } else { ui(11.5, MEDIUM) };
    c.child(text(label.to_string()).font(font).color(tint).single_line())
}

/// A speaker's initials on a soft disc of their colour.
pub fn voice_disc(p: &Pal, initials: &str, color: Color, size: f32) -> El {
    el().size(size, size)
        .radius(size / 2.0)
        .fill(color.alpha(if p.dark { 0.18 } else { 0.13 }))
        .center()
        .a11y_hidden()
        .child(text(initials.to_string()).font(ui(size * 0.42, SEMIBOLD)).color(color).single_line())
        .child(el().absolute(0.0, 0.0).size(size, size).radius(size / 2.0).border(1.0, p.line).inert())
}

/// A box to tick an action item off with, in a hit area larger than it looks. Ticked, it fills
/// with the accent.
pub fn checkbox(p: &Pal, key: impl Into<String>, label: &str, done: bool) -> El {
    let mut tick = el().size(16.0, 16.0).radius(4.5).center();
    tick = if done {
        tick.fill(p.accent).child(icon(&crate::ui::icons::CHECK, 11.0).color(p.paper))
    } else {
        tick.border(1.3, p.control_edge).fill(p.elevated)
    };
    el().key(key.into())
        .role("checkbox")
        .label(label.to_string())
        .focusable(true)
        .keyboard_focus_only()
        .checked(done)
        .size(24.0, 24.0)
        .radius(6.0)
        .center()
        .hover(p.hover)
        .press(p.selected)
        .help(if done { "Mark as not done" } else { "Mark as done" })
        .child(tick)
}

/// The mark for notes that haven't been read: a 7 pt clay ring. The recording's mark is a
/// solid dot, so shape tells the two apart where the colours sit close.
pub fn unread_ring(p: &Pal) -> El {
    el().size(7.0, 7.0).radius(3.5).border(1.5, p.accent)
}

/// A hairline rule.
pub fn rule(p: &Pal) -> El {
    el().w_full().h(1.0).fill(p.line)
}

/// An input level, 0 to 1, as a thin bar.
pub fn level_bar(p: &Pal, key: &str, level: f32, width: f32) -> El {
    let f = level.clamp(0.0, 1.0);
    el().w(width)
        .h(4.0)
        .radius(2.0)
        .fill(p.line)
        .child(el().key(key.to_string()).w((width * f).max(0.0)).h(4.0).radius(2.0).fill(p.secondary))
}

/// How tall a level history is, and how wide each of its bars and the gap between them.
const HISTORY_HEIGHT: f32 = 24.0;
const HISTORY_BAR: f32 = 2.0;
const HISTORY_GAP: f32 = 1.0;
/// A silent moment, and one not recorded yet, is a dot this tall.
const HISTORY_DOT: f32 = 1.5;

/// How many bars of a level history fit across `width`.
pub fn history_bars(width: f32) -> usize {
    ((width + HISTORY_GAP) / (HISTORY_BAR + HISTORY_GAP)).floor().max(0.0) as usize
}

/// Input levels over time, 0 to 1 and oldest first, as a strip of bars with the newest at the
/// right: silence is a row of dots and speech rises out of it. Where `samples` runs out on the
/// left, the time before the recording began is drawn as faint dots. It is data, so nothing
/// eases or slides.
pub fn level_history(p: &Pal, key: &str, samples: &[f32], width: f32, color: Color) -> El {
    let bars = history_bars(width);
    let shown = &samples[samples.len().saturating_sub(bars)..];
    let mut strip = row().key(key.to_string()).w(width).h(HISTORY_HEIGHT).gap(HISTORY_GAP).center_y().justify_end();
    for _ in shown.len()..bars {
        strip = strip.child(el().w(HISTORY_BAR).h(HISTORY_DOT).radius(1.0).fill(p.line));
    }
    for level in shown {
        let height = (level.clamp(0.0, 1.0) * HISTORY_HEIGHT).max(HISTORY_DOT);
        strip = strip.child(el().w(HISTORY_BAR).h(height).radius(1.0).fill(color));
    }
    strip
}

/// "47 min", "1 h 4 min".
pub fn length(minutes: u32) -> String {
    if minutes >= 60 { format!("{} h {} min", minutes / 60, minutes % 60) } else { format!("{minutes} min") }
}

/// "12:34", or "1:02:03" past the hour.
pub fn clock(seconds: u32) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}

/// A column of lines of text, centred, for empty states.
pub fn message(p: &Pal, glyph: Option<&'static Icon>, lines: &[&str]) -> El {
    let mut c = col().gap(10.0).items_center().padding(24.0);
    if let Some(i) = glyph {
        c = c.child(icon(i, 20.0).color(p.secondary));
    }
    for line in lines {
        c = c.child(text(line.to_string()).font(ui(12.5, 400.0)).color(p.secondary).wrap().max_w(280.0));
    }
    c
}

#[cfg(test)]
mod tests {
    #[test]
    fn mac_key_glyphs_read_as_words_off_mac() {
        assert_eq!(super::off_mac("⌘K"), "Ctrl+K");
        assert_eq!(super::off_mac("⇧⌘R"), "Ctrl+Shift+R");
        assert_eq!(super::off_mac("⌘,"), "Ctrl+,");
        assert_eq!(super::off_mac("⌘↩ to stop"), "Ctrl+Enter to stop");
        assert_eq!(super::off_mac("⇥"), "Tab");
    }

    #[test]
    fn a_level_history_fits_whole_bars_with_a_gap_between() {
        assert_eq!(super::history_bars(276.0), 92);
        assert_eq!(super::history_bars(8.0), 3);
        assert_eq!(super::history_bars(1.0), 0);
    }

    #[test]
    fn times_read_naturally() {
        assert_eq!(super::length(47), "47 min");
        assert_eq!(super::length(64), "1 h 4 min");
        assert_eq!(super::clock(754), "12:34");
        assert_eq!(super::clock(3723), "1:02:03");
    }
}
