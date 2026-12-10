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
