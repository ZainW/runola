# Surfaces in the app

The window is `p.chrome`. A meeting sits on a `p.paper` card. Everything else either lies on
the paper or floats above it. Depth is told by three things, in this order: fill, a hairline,
then a shadow. Use the least that works.

## Layout constants

From `crates/runola/src/ui/theme.rs`. Use the constant, never its number.

| Constant | Value | What |
| --- | --- | --- |
| `HEADER_HEIGHT` | 40 pt | The strip across the top of the window |
| `GUTTER` | 8 pt | Between a card and the window's edge, and between cards |
| `CARD_RADIUS` | 12 pt | A card's corners |
| `CARD_MIN_WIDTH` | 440 pt | The narrowest the meeting's card gets; narrower, and a panel floats |
| `READING_WIDTH` | 700 pt | The widest a page's column gets |

## Which surface?

```
Does it stay on the page, as part of the content?
 ├── Yes
 │    ├── A group of rows or settings → a box with a 1 pt p.line border, radius 10, no fill
 │    └── Something set apart to read or copy (a quoted line, a question) → p.well, radius 10
 │    │    (a one-line command is assistants::snippet, which is p.well at radius 8)
 └── No, it floats
      ├── Does it block the window until it is answered or closed?
      │    ├── The search palette → p.raised, the sheet shadow
      │    └── Settings, the walkthrough, What's new → a sheet
      ├── Is it the library or the transcript in a narrow window? → a floating panel
      ├── Is it a list of choices hanging from a control? → a menu ([forms.md](forms.md))
      └── Is it a short message or an offer that goes away by itself? → a pill or a toast
```

## Shadows

Three, and no others. Each is `.shadow(y, blur, shade(a))`, with a stronger `a` in the dark
theme, where a faint shadow can't be seen.

| Level | Call | For |
| --- | --- | --- |
| Lifted | `.shadow(4.0, 14.0, shade(if p.dark { 0.4 } else { 0.1 }))` | Pills, toasts, a drop target |
| Floating | `.shadow(6.0, 24.0, shade(if p.dark { 0.5 } else { 0.16 }))` | The library or transcript floating over the card, a menu |
| Sheet | `.shadow(12.0, 40.0, shade(if p.dark { 0.5 } else { 0.18 }))` | Sheets and the search palette |

Anything with a shadow also has `.border(1.0, p.line)`: the hairline is what separates it in
the dark theme. Nothing that stays on the page has a shadow. No gradients on any surface.

## Radii

| Radius | For |
| --- | --- |
| 12 (`CARD_RADIUS`) | Cards, sheets, the palette, floating panels, menus |
| 10 | Boxes inside a card or sheet: groups of rows, wells |
| 8 | Action buttons, a `snippet` |
| 7 | Chrome buttons, rows (a menu's too), pickers |
| 6 | Chips, the checkbox's hit area |
| Half the height | Pills, toasts, dots, discs |

**A corner inside a corner is concentric**: the inner radius is the outer radius minus the
padding between them. A button 5 pt inside a pill of radius 20 has radius 15. Equal radii on
both make the gap look thicker at the corners.

```rust
// Correct (ui/mod.rs): pill 20, 5 pt of padding, button 15
row().h(40.0).pl(14.0).pr(5.0).radius(20.0)
    .child(action_button(p, "offer-record", None, "Record", true, true).radius(15.0))

// Incorrect: the button keeps its own 8 pt corners inside a round pill
row().h(40.0).pl(14.0).pr(5.0).radius(20.0)
    .child(action_button(p, "offer-record", None, "Record", true, true))
```

## A sheet

Settings (`ui/settings.rs`), the walkthrough (`ui/onboarding.rs`) and What's new
(`ui/whats_new.rs`) are sheets. A new one is built the same way:

- `.role("dialog")` and a `.label(…)`.
- `p.elevated`, radius 12, a `p.line` border, the sheet shadow.
- Over a scrim of `shade(0.25)`.
- A set width (`.w(560.0)`) or a widest width (`.w_full().max_w(760.0)`), with
  `.shrink().min_h(0.0)` so it gets shorter with the window, and at least 16 pt between it
  and the window's edge on every side. A sheet that touches the edge
  reads as part of the window.
- `.modal_tx(…)`, so Escape and a click outside close it.
- Content that can outgrow the sheet scrolls inside it
  (`.scroll(ScrollSpec { stick_bottom: false })`, with `.scroll_bar(k)` as the walkthrough
  has). The title and the footer don't scroll.
- 28 pt of padding in a sheet with no sidebar (`ui/whats_new.rs`, `ui/onboarding.rs`).
- A footer with the one prominent button at the trailing edge, a plain "Cancel" or "Back"
  before it if there is one, and `rule(p)` above it when the content scrolls. The button stays in the same place on every step or page.
- Focus starts somewhere chosen, with `.autofocus()`: the primary button in the walkthrough
  and What's new, the current tab in Settings, the first field when the sheet exists to be
  typed into.

## A floating panel

Below `CARD_MIN_WIDTH` plus the panels' widths, the library and the transcript float over
the card instead of sitting beside it. A floating panel has radius 12 and the floating
shadow, closes on Escape or a click outside, and gives `.autofocus()` to its text field.

## Pills and toasts

A short message floating over the page: `p.elevated`, a `p.line` border, the lifted shadow,
`.role("status")`, words in `ui(12.5, MEDIUM)`.

- A **toast** says what just happened and goes away. It may carry one `ChromeButton` in
  `Chrome::Text` style ("Undo") with its key hint.
- A **pill** offers one thing ("Zoom is on a call" with "Record"). It carries one prominent
  action button and an icon-only button to dismiss it.

Neither asks a question that needs an answer. If the user must decide before going on, it is
a sheet or an inline question on the page.

A prompt about something already on screen goes on that thing instead of floating over the
page. "The call has ended" wraps the meeting's own Stop button (`p.hover`, radius 12, 4 pt of
padding) when that meeting is open, and sits in the header strip as a 30 pt pill otherwise.

## Rows and lists

- A row in a list has radius 7, `p.hover` under the pointer and `p.selected` when it is the
  current one.
- A row's mark is told apart by shape as well as colour: a clay ring for unread notes, a
  solid red dot for the meeting being recorded. Say it in the row's label too.
- Rows in a bordered group are separated by `rule(p)`, not by gaps.
- A list that can be long is virtualised, as the transcript is. Don't build two hundred rows
  at once.
- An empty list shows `message(p, glyph, lines)`, saying what will appear there and how.
