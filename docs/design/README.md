# Runola's design system

Runola is a warm paper card on a quiet window, with one clay accent. Inter runs the interface,
Geist Mono the times, Charter the titles and notes. Nothing decorates: a colour, a weight or a
shadow is there because it tells you something. The app (`crates/runola/src/ui/`, drawn with
Rune) and the website (`web/`, StyleX) share the palette, so a screenshot sits on the page
without a seam.

Why the system looks like this, and what was rejected, is in [../ui-direction.md](../ui-direction.md).
These files say which piece to use where.

## Read the file for the task

| Task | File |
| --- | --- |
| Any colour, in the app | [colors.md](colors.md) |
| Any text, in the app | [type.md](type.md) |
| A button, chip or checkbox, in the app | [controls.md](controls.md) |
| A switch, field, menu, Settings page or confirmation, in the app | [forms.md](forms.md) |
| A card, sheet, floating panel, toast, radius or shadow, in the app | [surfaces.md](surfaces.md) |
| Anything on the website | [website.md](website.md) |

## The rules that hold everywhere

1. **Colours come from the palette, never from a literal.** In the app that is a field of `Pal`
   (`ui/theme.rs`); on the website a `color.*` var (`web/src/tokens.stylex.ts`). `hex(…)`,
   `c("#…")` and `oklch(…)` appear only in those two files, plus two places that can't read
   a var: the `::selection` rule in `web/src/app.css` and the `theme-color` metas. A literal skips the dark theme and
   the contrast checks the palette was built against.
2. **Text someone must read is `text` or `secondary`.** `tertiary` (`text3` on the website) is
   2.5:1 on the window in the light theme. It is for placeholders, disabled controls and marks
   such as a chevron, never for a time, a count, a caption or help text.
3. **One filled accent button per surface.** It marks the one thing the surface asks you to
   do. Two of them and the screen has no first action.
4. **Everything you can press can be reached with Tab.** In the app that is
   `.focusable(true).keyboard_focus_only()` plus `.role(…)` and `.label(…)`; the shared
   controls already do it. The focus ring is drawn once, in `ui/mod.rs`. A control never draws
   its own.
5. **A surface that opens says where focus goes.** A sheet gives `.autofocus()` to its primary
   button or its current tab, a floating panel to its text field. Left alone, focus lands on
   the first control in the tree, and Space or Return presses it. That is how opening the
   library once started a recording.
6. **Visible labels are sentence case**: "Restart to update", "Stop and write notes". The
   title of an icon-only button is its tooltip, and is written like a Mac menu command:
   "Toggle Sidebar", "Back 15 Seconds".
7. **A new value needs a reason the existing ones don't cover.** The app's radii, its three
   shadows and its type scale are listed in the files above. Pick from them. If none fits,
   add the value to the list in the same change and say why.

## Where the two halves must agree

`web/src/tokens.stylex.ts` is the app's `Pal` in OKLCH. When a colour changes in
`ui/theme.rs`, change its twin there in the same commit. The website's screenshots are
headless renders of the app, so a palette change also means new screenshots
(`web/README.md` has the command).

## Check your work

- App: render the scene you changed in both themes and at 760x560,
  `runola --scene <name> --theme dark --snap out.png` (see `.claude/skills/verify`).
- Website: look at 390 px and 320 px wide, in both colour schemes.
- Contrast: text 4.5:1, marks and control edges 3:1, measured against the surface it sits on.
