# Type in the app

Three faces, bundled into the binary, each with one job. The helpers are in
`crates/runola/src/ui/theme.rs`.

| Helper | Face | For |
| --- | --- | --- |
| `ui(size, weight)` | Inter | The interface: labels, rows, buttons, help text |
| `mono(size, weight)` | Geist Mono | Times and durations |
| `serif(size, weight)` | Charter | Titles and notes: what you came to read |
| `shortcut(size)` | Inter | Key hints such as Ctrl+K |

Weights are `400.0`, `MEDIUM` (500), `SEMIBOLD` (600) and `BOLD` (700). No other weight is
used.

## Which face?

```
Is it a time of day, a position in the recording or a duration?
 ├── Yes → mono
 └── No
      ├── Is it a key hint? → shortcut, with the words from keys("⌘K")
      ├── Is it a page's title, a sheet's title, a heading in the notes, or the notes themselves? → serif
      └── Everything else → ui
```

Key hints are not mono: Geist Mono has no ⌘, ⌥ or ⌃, and the system font that stands in for
them drops the hint below the middle of its row. Write a hint with the Mac's glyphs and pass
it through `keys(…)`, which spells it "Ctrl+K" off the Mac.

## The scale

Sizes are in points. Interface text on pages and in sheets uses 11, 11.5, 12, 12.5, 13 and
13.5; mono uses 11, 11.5 and 12. Pick the row that matches the job, and don't use a size that
isn't in the table.

| Job | Style |
| --- | --- |
| A page's title (meeting, People, Action items) | `serif(27.0, BOLD).lines(1.3)` |
| A sheet's title | `serif(22.0, SEMIBOLD)` to `serif(26.0, SEMIBOLD)` |
| A heading inside notes or a page | `serif(19.0, BOLD).lines(1.3)` |
| A section heading inside a sheet | `serif(18.0, SEMIBOLD)` |
| Notes, and anything read as prose | `serif(16.0, 400.0).lines(1.6)` |
| A row's main line, body text in a sheet | `ui(13.0, 400.0)`, `MEDIUM` for the line that names the row |
| A button's words | `ui(12.5, SEMIBOLD)` (action button), `ui(12.5, MEDIUM)` (chrome button) |
| A label beside a control, a second line | `ui(12.0, 400.0)` or `ui(12.0, MEDIUM)` |
| The sentence under a page's or section's heading | `ui(12.5, 400.0)`, `p.secondary` |
| Help text, captions, the remark under a field | `ui(11.5, 400.0)` |
| A command or a line to copy | `mono(11.5, 400.0).lines(1.55)` |
| A chip | `ui(11.5, MEDIUM)`, or `mono(11.0, 400.0)` when it is a number |
| A time or a duration | `mono(11.0, 400.0)` |
| A key hint | `shortcut(11.0)` |
| The search palette's field, and its results | `ui(15.0, 400.0)`, `ui(14.0, 400.0)`. Nowhere else |
| The clock while recording | `ui(34.0, SEMIBOLD)` with tabular figures. Nowhere else |

**Never go below 11 pt.** The only smaller text is the "15" drawn inside the skip arrows,
which is part of an icon.

```rust
// Correct (ui/meeting.rs): prose in the reading face, with its leading
rich(content, spans).font(serif(16.0, 400.0).lines(1.6)).color(ink).wrap()

// Incorrect: prose in the interface face at an in-between size, with default leading
rich(content, spans).font(ui(14.5, 400.0)).color(ink).wrap()
```

## Leading and measure

- Set leading with `.lines(multiple)`, never a raw point value. It rounds to half a point so
  baselines stay crisp. Prose is `1.6`, titles `1.3`.
- Text that wraps and is meant to be read stops at `NOTES_MEASURE` (560 pt, about 62
  characters of Charter at 16 pt). A page's column is `READING_WIDTH` (700 pt). A line past
  about 75 characters loses the reader on the way back.
- A single-line label gets `.single_line()`. Text that can be long, such as a meeting's title
  or a reason for a failure, gets `.wrap()` and room to grow. Don't truncate a reason: the
  end of the sentence is usually the part that says what to do.

## Numbers

Numbers that change in place (a timer, a count, a playback position) take tabular figures:
`.features("'tnum' 1")`. Mono text already has them. Without them the text beside the number
shifts as it ticks.

Write durations with `length(minutes)` ("47 min", "1 h 4 min") and positions with
`clock(seconds)` ("12:34", "1:02:03"), both in `ui/components.rs`. Don't format them by hand.
A date with its time is `DATE_FORMAT` in `app.rs` ("Tue 10 Nov · 14:00"). Times of day are
24-hour.

## Words

- Sentence case for every visible label, heading and button.
- Curly quotes and apostrophes in text the user sees: "Couldn’t save", not "Couldn't save".
- An ellipsis is one character, and ends a label whose action asks for more before it acts:
  "Import recording…".
- A switch's help text is one sentence on what the switch does. Where its state has a
  consequence, it says what is true now: "Off. Nothing can reach your meetings."
