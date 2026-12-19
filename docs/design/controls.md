# Controls in the app

Shared controls live in `crates/runola/src/ui/components.rs`. Switches, fields, menus and the
rows of a Settings page are in [forms.md](forms.md). Use these; don't draw a new button
from `row()` in a view.

## Which button?

```
Does pressing it delete something, and is this the confirmation?
 ├── Yes → destructive_button
 └── No
      ├── Is it in the window's chrome (header, sidebar, playback bar), inside a toast,
      │   or a quiet action beside a title ("Rename", "Edit", "Back")?
      │    └── Yes → ChromeButton
      ├── Is it the one thing this surface asks you to do?
      │    └── Yes → action_button with prominent = true
      └── Default → action_button with prominent = false
```

## action_button

`action_button(p, key, glyph, title, prominent, enabled)`: 30 pt high, 8 pt radius,
`ui(12.5, SEMIBOLD)`. Use it for actions on a page or in a sheet. For navigation in the
chrome use `ChromeButton`.

Two looks. Nothing else exists.

- `prominent = false`: the default. `p.elevated` with a `p.line` border.
- `prominent = true`: filled with `p.accent_fill`. **One per surface**: the page's main
  action, a sheet's "Done", the walkthrough's "Continue". A second one on the same surface is
  a bug.

A disabled prominent button goes neutral by itself. Pass `enabled = false`; don't dim the
accent.

```rust
// Correct (ui/meeting.rs): one filled button, the other plain
action_button(p, "copy", Some(&I::COPY), "Copy notes", true, !m.doc.is_empty())
action_button(p, "folder", Some(&I::FOLDER), "Show in folder", false, true)

// Incorrect: two filled buttons side by side
action_button(p, "copy", Some(&I::COPY), "Copy notes", true, true)
action_button(p, "folder", Some(&I::FOLDER), "Show in folder", true, true)
```

Inside a pill the button's radius follows the pill's: `.radius(15.0)` in a pill of radius
20 with 5 pt of padding (see [surfaces.md](surfaces.md)).

## destructive_button

`destructive_button(p, key, title)`: the same shape as a plain action button with `p.red`
words. For the button that confirms a deletion, beside a plain "Cancel". Never fill a button
with red, and never make the destructive button `prominent`: the fill marks the action the
surface wants you to take, and deleting is never that.

The title says what goes: "Delete 12 recordings", not "Confirm".

## ChromeButton

`ChromeButton::new(key, title)…build(p)`: borderless, 28 pt high, 7 pt radius, with a fill
only under the pointer.

| Style | Looks like | Use |
| --- | --- | --- |
| `Chrome::Icon` | A 28 pt square with an icon | The default. Give it `.icon(…)`; the title becomes its tooltip and its name |
| `Chrome::Text` | Words, optionally an icon and a `.hint(keys("⌘Z"))` | Toast actions, tabs, quiet actions beside a title |
| `Chrome::Field` | A box that looks like a field | A button that opens a search, such as the header's "Search" |

`.on(true)` marks a toggle that is on (the transcript button while the transcript shows).
`.enabled(false)` greys it and takes it out of the Tab order.

```rust
// Correct (ui/mod.rs)
ChromeButton::new("toast-undo", "Undo").style(Chrome::Text).hint(keys("⌘Z")).build(p)

// Incorrect: an icon-only button with no title has no tooltip and no name for a screen reader
ChromeButton::new("more", "").icon(&I::ELLIPSIS, 15.0).build(p)
```

## chip

`chip(p, glyph, label, tint, fill, is_mono)`: a 22 pt tag that says a fact: a duration, what
transcribed the audio, a state. A chip is not a button. If it can be pressed, it is a
`ChromeButton`.

- `tint` is `p.secondary` unless the chip is a state (`p.red`, `p.amber`, `p.green`).
- `fill` is `None` (which gives `p.hover`) unless it is an accent chip: then
  `Some(p.accent.alpha(0.1))` with `p.accent_ink` as the tint.
- `is_mono = true` when the label is a number.

## checkbox

`checkbox(p, key, label, done)`: a 16 pt box in a 24 pt hit area. Unticked, its edge is
`p.control_edge`; ticked, it fills with `p.accent`. Use it to tick off an item in a list. For
a setting that takes effect at once, use a switch ([forms.md](forms.md)).

## Small pieces

| Piece | Use |
| --- | --- |
| `rule(p)` | A hairline between sections |
| `voice_disc(p, initials, color, size)` | A speaker's initials; the colour comes from `p.voice(index)` |
| `level_bar(p, key, level, width)` | A level or a measure of progress, as it is now |
| `level_history(p, key, samples, width, color)` | A level over the last minute: see below |
| `unread_ring(p)` | The 7 pt clay ring for notes not yet read, in the sidebar and on Home |
| `message(p, glyph, lines)` | An empty state: an icon and one or two centred lines |
| `keys("⌘K")` | A shortcut as this platform writes it |

## level_history

`level_history(p, key, samples, width, color)`: a 24 pt strip of 2 pt bars, oldest first and
the newest at the right, for a level someone checks over time: "has this side been coming
through?". `samples` are meter positions from 0 to 1; the last one is the level now. Silence
is a dot, and where `samples` runs out on the left the strip draws dots in `p.line`.

- Use `level_bar` when only this instant matters (the sidebar's recording control), and
  `level_history` when the last minute does (the live card).
- `color` is `p.voice(None)` for you and `p.secondary` for everyone else. Both are over 3:1
  on paper in both themes. Don't pass `p.tertiary` or `p.line`: the dots would vanish.
- Give it a name and a value in words; the bars are only seen.
- It never animates. A bar is a measurement, and easing one would show a level that wasn't.

```rust
// Correct (ui/transcript.rs): the minute so far, then the level now, named and described
let mut samples: Vec<f32> = live.heard.mic.samples().collect();
samples.push(live.mic);
level_history(p, "mic", &samples, width, p.voice(None))
    .role("meter")
    .label("Me")
    .a11y_value("Sound coming through")

// Incorrect: only the level now, in a colour that fails 3:1, with nothing to read out
level_history(p, "mic", &[live.mic], width, p.tertiary)
```

## Every pressable thing

A control built outside these (a row, a link, a tab) carries all of:

- `.role(…)` and `.label(…)`, so it has a name;
- `.focusable(true).keyboard_focus_only()`, so Tab reaches it and a click shows no ring;
- `.hover(p.hover)` and `.press(p.hover)` or `p.selected`, so it answers the pointer;
- a hit area of at least 24 pt, even when what is drawn is smaller;
- `.help(…)` when what is drawn is an icon alone.

Return and Space press whatever has focus (`cx.press_on_return()` in `ui/mod.rs`). Don't
add a key handler to a button to do the same.
