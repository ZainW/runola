# Colours in the app

Every colour is a field of `Pal` in `crates/runola/src/ui/theme.rs`, reached as `p.<name>`.
Views take `p: &Pal` and never build a colour from a literal. Nothing else exists: a colour
that isn't in this file is a bug, not an option.

```rust
// Correct
text(when).font(mono(11.0, 400.0)).color(p.secondary)

// Incorrect: tertiary is 2.5:1 on the window, and a time is meant to be read
text(when).font(mono(11.0, 400.0)).color(p.tertiary)

// Incorrect: a literal has no dark value
text(when).color(hex("#6B665E").unwrap())
```

## What surface am I filling?

```
Is it the window itself (sidebar, header, the margin round the cards)?
 ├── Yes → p.chrome
 └── No
      ├── The card a meeting or page sits on → p.paper
      ├── A recessed box inside the paper (a quoted line, a code block) → p.well
      ├── Something that floats on paper: a secondary button, a menu, a sheet, a toast → p.elevated
      └── The search palette, which floats over a dimmed window → p.raised
```

Rows and borderless buttons have no fill at rest. Under the pointer they take `p.hover`; the
selected row takes `p.selected`. The line being played takes `p.accent_wash`.

## What colour is this text or icon?

```
Is the control disabled, or is this a placeholder or a mark nobody reads (a chevron, a divider dot)?
 ├── Yes → p.tertiary
 └── No
      ├── Does it say something is wrong or will be deleted? → p.red
      ├── Is it a caution? → p.amber      Is it a success? → p.green
      ├── Is it the page's main content: a title, a note, a label, a button's words? → p.text
      ├── Is it accent-coloured text?
      │    ├── On p.paper or p.elevated → p.accent
      │    └── On p.chrome, or on an accent tint → p.accent_ink
      └── Everything else: times, lengths, counts, captions, help text, hints → p.secondary
```

Measured contrast, light theme (the dark theme clears every one of these by more):

| Colour | On `chrome` | On `paper` | Use |
| --- | --- | --- | --- |
| `text` | 15.1 | 16.6 | Anything |
| `secondary` | 5.6 | 6.2 | Anything meant to be read |
| `tertiary` | 2.5 | 2.8 | Placeholders, disabled, marks. Never text |
| `accent` | 4.1 | 4.5 | Icons and marks anywhere; text on paper only |
| `accent_ink` | 6.4 | 7.0 | Accent text on chrome or on an accent tint |
| `red` | 5.5 | 6.1 | Text and marks |
| `amber` | 5.4 | 5.9 | Text and marks |
| `green` | 4.4 | 4.8 | Text on paper; marks anywhere |
| `control_edge` | 3.3 | 3.6 | The edge of a control with no fill |

## The accent

One clay, four jobs. Each has its own field so that the contrast holds:

- `p.accent`: icons, the ticked box, the ring round a chosen option, your own voice.
- `p.accent_fill`: the fill of the one primary button, with `p.paper` words on it (4.8:1).
  `p.accent_fill_over` is that fill under the pointer and while pressed. It gets darker in
  the light theme and lighter in the dark one. Never lighten the fill on hover in the light
  theme: the words on it wash out.
- `p.accent.alpha(0.1)`: the tint behind an accent chip or the cited moment. Words on it are
  `p.accent_ink`. `p.accent` on its own tint is 3.9:1.
- `p.accent_wash`: behind the line being played, and nowhere else.

```rust
// Correct (ui/sidebar.rs)
text("Restart to update").font(ui(12.0, SEMIBOLD)).color(p.accent_ink)

// Incorrect: clay words on a clay tint
text("Restart to update").font(ui(12.0, SEMIBOLD)).color(p.accent)
```

## Lines

- `p.line`: hairlines between surfaces, the border of a card, a secondary button, a sheet.
  Use `rule(p)` for a horizontal one.
- `p.strong_line`: a line that has to read as structure, such as the ring of an unchosen
  option.
- `p.control_edge`: the edge of a control that has no fill, such as an unticked box. A
  control's edge must reach 3:1 or the control can't be seen; `p.line` is far below that.

## Speakers and states

- A speaker's colour is `p.voice(index)`: you are the accent, everyone else cycles through
  blue, green, amber and red. Never pick a speaker's colour by hand.
- `p.red` is also the colour of recording.
- `p.focus_ring` is used once, in `ui/mod.rs`. No view reads it.

## Opacity and the dark theme

- `shade(a)` is black at an opacity, for shadows and scrims only.
- A tint is a `Pal` colour with `.alpha(…)`: `p.accent.alpha(0.1)`, a voice's colour at 0.13
  (0.18 in the dark, inside `voice_disc`). Don't tint with `p.text`; use `p.hover` or
  `p.selected`, which already are that.
- Views branch on `p.dark` for one thing: the strength of a shadow
  (see [surfaces.md](surfaces.md)). A colour that needs a different dark value belongs in
  `Pal::new`, as a `pick(light, dark)`.

## rune-kit's components

`p.kit()` hands rune-kit the same palette. Build kit components with it and leave their
colours alone. The kit seeds a switch's knob from the text colour, which `kit()` corrects.
If a kit component looks wrong, fix the mapping in `kit()`, not the call site.
