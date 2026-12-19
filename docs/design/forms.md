# Switches, fields and Settings pages in the app

The rows that make up a page of Settings live in `crates/runola/src/ui/assistants.rs` and
`ui/settings.rs`. Text fields, switches and spinners come from rune-kit, built with
`p.kit()`. Buttons are in [controls.md](controls.md).

## Switch

A switch sits at the end of a row that explains it, and the whole row is the control. Build
it with `assistants::switch_row(p, k, key, title, about, on, flip)`. Never place a bare
`Switch`.

```rust
// Correct (ui/assistants.rs)
switch_row(p, k, "assistants-on", "Let assistants use Runola", &about, on, toggle_assistants)

// Incorrect: a bare switch. Its target is a third of the row's, and it has no label
row().child(text(title)).child(Switch::new(on).on_toggle(toggle).build(k))
```

Inside `switch_row` the row has `.role("switch")`, the label and the focus; the kit switch is
drawn `.flat()` and `.focusable(false)`, and only catches a click that lands on it. Always
`.flat()`: the kit's default knob has a gradient that belongs to no other surface here.

A switch changes the setting at once and saves it through `change_settings`, which writes
the reason into the sheet's footer if the save fails. Where being on has a consequence (what
assistants may do), put the switch back when the save fails, as `assistants.rs` does.

## Choosing one of several

```
How many choices, and do they need explaining?
 ├── Two or three short words → ChromeButtons in Chrome::Text style, the chosen one .on(true)
 │   (the Transcription page's "On this machine" / "Soniox")
 ├── A few, each with a sentence about what it means → the radio rows in ui/onboarding.rs
 └── A list, or values that are long → settings::picker(p, key, label, value, status, press)
```

`picker` is a 32 pt row that shows the current value. Its `press` builds a
`rune::PopupMenu` and opens it with `tx.popup_menu(menu, key, …)`; `pick_keep_audio` in
`ui/settings.rs` is the one to copy. Don't build a second kind of dropdown.

## Menus

A menu is a `rune::PopupMenu`, opened with `tx.popup_menu(menu, key, …)` from the press of
the control it hangs from: a picker, or the meeting's More button. Never draw a list of
choices by hand.

On the Mac that opens the system's menu. Linux has no system menu to open, so Rune hands the
request to `ui/menu.rs`, which draws it in the window with rune-kit's `Menu`. The call is the
same on both; nothing in a view checks the platform.

A choice a palette command asks for ("Notes for…", "Replace my edits or keep them") is not a
menu. It is rows of the palette itself, `palette::open_choice`, on the Mac and on Linux alike:
the keyboard is already there, and a menu hanging off the palette would be two floating things.
Enter alone never picks one of them; an arrow key or the pointer does.

```rust
// Correct (ui/settings.rs): the picker's key is the anchor, the current value is checked
let menu = rune::PopupMenu::new()
    .items(KeepAudio::ALL.iter().map(|k| rune::PopupItem::new(k.id(), k.name()).checked(*k == chosen)));
tx.popup_menu(menu, "keep-audio", |s: &mut App, picked, tx| { … });

// Incorrect: a column of rows under the picker. It has no keyboard, no role, and no Mac menu
col().children(KeepAudio::ALL.iter().map(|k| row().child(text(k.name())).on_press(…)))
```

What the in-window menu looks like, all of it set in `ui/menu.rs`:

- A floating surface ([surfaces.md](surfaces.md)): `p.elevated`, radius 12, the floating
  shadow, a `p.line` border. 5 pt of padding, so a row's radius 7 is concentric.
- Rows 28 pt high in `ui(12.5, 400.0)`, `p.text`. A row that can't be picked is
  `p.tertiary`. Picker menus put the current value's check before its label, with room
  reserved so labels line up. Separators are a `p.line` rule from edge to edge.
- One highlight, `p.selected`, for the pointer and the arrow keys alike: it marks the row
  Return picks. There is no separate hover fill and no focus ring.
- No row is red. The Mac's menu can't mark "Move to Trash" as destructive, and the two
  should read the same; the confirmation, where there is one, carries the red.
- It opens under its control, leading edges in line, 4 pt away. Without room below it opens
  above; it never comes nearer than 8 pt to the window's edge, and a list longer than the
  room scrolls inside.
- It opens and closes at once, with no motion. A menu is used dozens of times a day.

How it behaves: it takes the keyboard as it opens, on the checked row if there is one. Up
and Down move and wrap, Home and End jump, a letter jumps to the next row starting with it,
Return and Space pick. Escape, Tab and a press outside close it and pick nothing; the press
outside doesn't reach what is under it, and Escape closes the menu before the sheet it is
over. Focus goes back to the control that opened it. It also closes when the window stops
being the active one, and when its control moves or goes away.

Write an item's title as a Mac menu command: "Copy Notes", "Move to Trash", an ellipsis when
it asks something more first.

## Fields and spinners

- **Text field**: rune-kit's `TextInput`, built with the kit. Give it a `.label(…)`. On a
  surface that floats, the field takes `.autofocus()`.
- **A label above a control**: `labelled(p, label, control, remark)` in `ui/settings.rs`,
  where `remark` is an optional line under it with its colour (`p.secondary`, or `p.red`
  for a problem).
- **Waiting**: the kit's `Spinner`, beside words that say what is being waited for.

## A page of Settings

A page is a `Vec<El>`; the sheet supplies the gaps and the scrolling. `updates_page` in
`ui/settings.rs` is the shortest one to copy.

- Start with `assistants::heading(p, title, about)`: the page's name and one sentence on
  what it is for.
- Group related rows with `assistants::rows(p, key, items)`: a hairline box, radius 10,
  ruled between rows.
- A command or a line to copy is `assistants::snippet(p, key, body)`.

## A question inside a sheet

A sheet never opens a second sheet. A question that needs an answer before something is
deleted is drawn in place, as `confirm_keep` in `ui/settings.rs` is:

- a `p.well` box, radius 10, with `.role("alertdialog")`;
- the question in `ui(12.5, SEMIBOLD)`, then what will happen in `ui(12.0, 400.0)`, with the
  numbers (how many, how large);
- "Cancel" first as a plain `action_button`, then the `destructive_button`. Both get
  `.focusable(true)`;
- Escape and a click outside put the question away before they close the sheet
  (`dismiss_question`).

The button that opens the question is a plain `action_button` whose title ends in an
ellipsis.
