//! Runola's colours, type and measurements. The same paper, ink and clay as Mrow, so the two
//! read as siblings; Charter is bundled (as in Mdow) because notes are for reading.

use rune::Color;
use rune::color::hex;
use rune::tok::{Family, TextStyle};
use rune_kit::{Kit, PaletteSeed};

/// The strip across the top of the window with the window buttons and actions.
pub const HEADER_HEIGHT: f32 = 40.0;
/// The margin between a card and the window's edges, and between cards.
pub const GUTTER: f32 = 8.0;
pub const CARD_RADIUS: f32 = 12.0;
/// The narrowest the meeting's card gets beside the panels. Narrower, and a panel gives way.
pub const CARD_MIN_WIDTH: f32 = 440.0;
/// Room for the close, minimise and zoom buttons at the left of the header. Elsewhere the
/// system draws its own title bar, so the header starts at the gutter.
pub const TRAFFIC_LIGHTS_WIDTH: f32 = if cfg!(target_os = "macos") { 76.0 } else { 8.0 };
/// The widest the notes' text column gets.
pub const READING_WIDTH: f32 = 700.0;

#[derive(Clone, Copy, Debug)]
pub struct Pal {
    pub dark: bool,
    /// The window itself: sidebar, header and the margin around the cards.
    pub chrome: Color,
    /// The card the meeting sits on.
    pub paper: Color,
    /// Things that float: buttons on paper, menus, sheets.
    pub elevated: Color,
    /// What floats over everything, the ⌘K palette: in the dark a step lighter again, so it
    /// lifts off a dimmed window.
    pub raised: Color,
    /// Recessed areas inside the paper.
    pub well: Color,
    pub text: Color,
    pub secondary: Color,
    /// Quiet marks, placeholders and disabled controls.
    pub tertiary: Color,
    /// Hairlines between surfaces.
    pub line: Color,
    /// Lines that need to read as structure.
    pub strong_line: Color,
    /// The edge of a control that has no fill of its own, such as an unticked box: 3:1 on paper.
    pub control_edge: Color,
    pub hover: Color,
    pub selected: Color,
    pub accent: Color,
    /// The primary button's fill, a shade under the accent so paper text reads on it.
    pub accent_fill: Color,
    /// That fill under the pointer and while pressed.
    pub accent_fill_over: Color,
    /// The ring around whatever the keyboard has focused.
    pub focus_ring: Color,
    /// The accent as text on an accent-tinted fill, dark enough to read there.
    pub accent_ink: Color,
    /// The accent, faintly, behind the line being played.
    pub accent_wash: Color,
    pub green: Color,
    /// Also the colour of recording.
    pub red: Color,
    pub amber: Color,
    pub blue: Color,
}

fn c(s: &str) -> Color {
    hex(s).expect("palette colour")
}

/// The light theme's warm near-black at an opacity.
fn ink(a: f32) -> Color {
    c("#3C2D1E").alpha(a)
}

fn glow(a: f32) -> Color {
    c("#FFFFFF").alpha(a)
}

impl Pal {
    pub fn new(dark: bool) -> Pal {
        let pick = |l: &str, d: &str| if dark { c(d) } else { c(l) };
        Pal {
            dark,
            chrome: pick("#F3F1EB", "#131313"),
            paper: pick("#FDFCF9", "#1B1B1B"),
            elevated: pick("#FFFFFF", "#242424"),
            raised: pick("#FFFFFF", "#2B2B2B"),
            well: pick("#F5F3ED", "#161616"),
            text: pick("#1E1C19", "#ECECEC"),
            secondary: pick("#645F57", "#A3A3A3"),
            tertiary: pick("#9E998F", "#6E6E6E"),
            line: if dark { glow(0.08) } else { ink(0.1) },
            strong_line: if dark { glow(0.14) } else { ink(0.16) },
            control_edge: pick("#8A857B", "#7A7A7A"),
            hover: if dark { glow(0.05) } else { ink(0.05) },
            selected: if dark { glow(0.085) } else { ink(0.085) },
            accent: pick("#B95A33", "#E08A66"),
            accent_fill: pick("#B3552E", "#E08A66"),
            accent_fill_over: pick("#A04822", "#ED9E7D"),
            accent_ink: pick("#8F4023", "#E08A66"),
            focus_ring: pick("#1E1C19", "#ECECEC").alpha(0.55),
            accent_wash: if dark { c("#E08A66").alpha(0.09) } else { c("#B95A33").alpha(0.065) },
            green: pick("#3F7D4E", "#7BC48D"),
            red: pick("#A83D34", "#E5847A"),
            amber: pick("#855A0C", "#D9AE5C"),
            blue: pick("#3C6A9E", "#86AEDB"),
        }
    }

    /// rune-kit's components (inputs, spinners) in Runola's colours.
    pub fn kit(&self) -> Kit {
        let mut k = Kit::from_palette(PaletteSeed { bg: self.paper, fg: self.text, accent: self.accent });
        k.c.page = self.chrome;
        k.c.bg_base = self.paper;
        k.c.surface_float = self.elevated;
        k.c.text_base = self.text;
        k.c.text_muted = self.secondary;
        k.c.text_faint = self.tertiary;
        k.c.icon_base = self.secondary;
        k.c.icon_muted = self.tertiary;
        k.c.border_base = self.line;
        k.c.border_strong = self.strong_line;
        k.c.hover = self.hover;
        k.c.text_accent = self.accent;
        k.c.icon_accent = self.accent;
        k.c.bg_accent = self.accent;
        // The kit seeds a switch's knob from the text colour, which is near-black on paper.
        let knob = if self.dark { self.text } else { c("#FFFFFF") };
        (k.c.knob, k.c.knob_on) = (knob, knob);
        k.c.success.fg = self.green;
        k.c.danger.fg = self.red;
        k.c.warning.fg = self.amber;
        k.c.info.fg = self.blue;
        k.c.border_focus = self.accent.alpha(0.55);
        k.ty.ui = ui(12.5, 400.0);
        k.ty.ui_medium = ui(12.5, 500.0);
        k.ty.body = ui(13.0, 400.0);
        k.ty.mono = mono(12.0, 400.0);
        k
    }

    /// A speaker's colour. You are the accent; everyone else cycles through four inks.
    pub fn voice(&self, index: Option<usize>) -> Color {
        match index {
            None => self.accent,
            Some(i) => [self.blue, self.green, self.amber, self.red][i % 4],
        }
    }
}

/// Inter, the interface face.
pub const fn ui(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight)
}

/// Geist Mono, for times and durations.
pub const fn mono(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight).mono()
}

/// Inter, for shortcut hints. Geist Mono has no ⌘, ⌥ or ⌃, and the Mac system font that stands
/// in for them is taller, which drops the hint below the middle of its row.
pub const fn shortcut(size: f32) -> TextStyle {
    TextStyle::new(size, 400.0)
}

/// Charter, the reading face, for titles and notes.
pub const fn serif(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight).family(Family::Named("Charter, Georgia, serif"))
}

pub const MEDIUM: f32 = 500.0;
pub const SEMIBOLD: f32 = 600.0;
pub const BOLD: f32 = 700.0;

/// Fonts bundled into the binary: Inter and Geist Mono (OFL), and Charter.
pub const FONTS: &[&[u8]] = &[
    include_bytes!("../../assets/fonts/InterVariable.ttf"),
    include_bytes!("../../assets/fonts/GeistMono-Variable.ttf"),
    include_bytes!("../../assets/fonts/Charter-Regular.ttf"),
    include_bytes!("../../assets/fonts/Charter-Italic.ttf"),
    include_bytes!("../../assets/fonts/Charter-Bold.ttf"),
    include_bytes!("../../assets/fonts/Charter-BoldItalic.ttf"),
];

pub const FAMILIES: (&str, &str) = ("Inter", "Geist Mono");

/// Black at an opacity, for shadows and scrims.
pub fn shade(a: f32) -> Color {
    c("#000000").alpha(a)
}

/// Line height as a multiple of the size; Rune's `lh` takes points.
pub trait LineHeight {
    fn lines(self, multiple: f32) -> Self;
}

impl LineHeight for TextStyle {
    fn lines(self, multiple: f32) -> Self {
        let size = self.size;
        self.lh((size * multiple * 2.0).round() / 2.0)
    }
}
