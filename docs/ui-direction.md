# UI direction

Decided 10 November 2026, from three interactive prototypes (Page, Split, Timeline).

- **Direction: Split.** The library in a sidebar, the meeting on a card, and the transcript on
  a second card beside it, toggled from the header.
- **Design system: Mrow's.** Warm paper card on chrome, one clay accent kept as a family
  colour, Inter for the interface, Geist Mono for times and key hints, a serif for titles and
  notes. Header strip 40 pt, gutters 8 pt, card radius 12 pt.
- **Finished notes** keep your own words in full ink and what the transcript added a step
  lighter. The notes model marks your words in `**bold**`; the window reads that.
- **Provenance is on the page:** chips say what transcribed the audio and what wrote the notes.
- **Each point leads to its moment** (added 19 November 2026), keeping what was good about
  Timeline without hiding the notes. The times a point came from follow it as quiet mono text,
  which hovering turns into chips; one goes there in the recording, opens the transcript and
  lights that turn. Each point is one Tab stop, which Enter takes to its first time. While the
  transcript is at a cited turn, the points citing it are marked.

Rejected:

- **Page** (one centred sheet, transcript in a drawer): calm, but checking notes against what
  was said took a click every time.
- **Timeline** (notes pinned to moments on the recording): strong for going back to hear a
  moment, but it folded the finished notes away, and they are the main thing.

## Assistants and the command line

Decided 12 November 2026, from two sets of three prototypes.

- **In the app: an Assistants pane.** Settings becomes a sheet with a sidebar (Recording,
  Transcription, Notes, Assistants, Command line). On the Assistants page each assistant found
  on the computer has its own Connect or Disconnect button, which acts at once and says how it
  went (connecting, connected, or "paste this in" when its config file can't be edited).
  Below: what assistants may do, as switches; setup for any other assistant; what they did
  lately. The Command line page installs or removes `runola` on the PATH, and holds start at
  login.
- **On the website: a reference page** at `/assistants`, laid out like docs: pick your
  assistant, then numbered steps, what assistants may do, and what to do if it doesn't show up.
  Each assistant links to its own MCP docs and names its config file; the page is also
  `/assistants.md`.

Rejected:

- **App, in the sheet** (checkboxes applied on Done): the sheet grew long, and whether a
  connection worked was only known after Done.
- **App, guided** (a four-step walk-through): good for a first connection, but changing one
  thing later meant walking through it again.
- **Website, a section on the download page**: easy to miss, with no room for troubleshooting.
- **Website, a story page** (a made-up exchange in a terminal, then promises): sold it well
  but left out the per-assistant detail people come for.

## Sweep follow-ups

Decided 9 December 2026, from five sets of three prototypes built after the UI sweep. Each
pick is the one the prototype round recommended.

- **Sidebar marks: shape, not colour.** Notes you haven't read get a 7 pt clay ring (1.5 pt
  line); the meeting being recorded gets a solid 7 pt red dot with a halo that breathes every
  2 s, in time with the recording control. Reduce Motion drops the halo. The row's label adds
  "unread notes".
- **The call has ended: on the thing it is about.** With the recording open, the prompt wraps
  the page's own Stop button. On any other page it is a compact pill in the header strip
  (30 pt high, button radius 12). Neither covers the page. "Keep Recording" puts it away.
- **Website, phone header: a menu.** Below 700 px the header has a Menu button
  that opens the section links, so they are no longer only in the footer.
- **Website, chart on phones: every row labelled.** Below 700 px each row shows its three
  numbers, so nothing depends on tapping a row.
- **Website, recording screenshot on phones: a narrow render.** Phones get the app drawn at
  420 by 600 instead of a crop of the wide screenshot.

Rejected:

- **Marks, two dots** (as before): clay and red were 1.01 to 1 against each other in the dark.
- **Marks, words only** ("New notes", "Recording", no dots): clear, but the list lost the
  mark you can scan for.
- **Call ended, floating pill** (as before): it sat over the top of the page and its text.
- **Call ended, in the sidebar** (the recording control grows to ask): hidden whenever the
  sidebar is, which is when the window is narrow.
- **Header, links in the footer only** (as before): the sections could not be reached from
  the top of a long page.
- **Header, a second scrolling row of links**: the header grew from 60 to 96 px on every
  page.
- **Chart, tap a row** (as before) and **a pinned readout**: both hid the numbers until a
  row was touched.
- **Screenshot, a 4:5 crop** (as before): it cut the window mid-sentence. **An inset** of the
  whole window was too small to read.

## Menus

Decided 18 December 2026.

- **Native on the Mac, in the window on Linux.** Every menu is asked for the same way
  (`Tx::popup_menu`). The Mac shows its own `NSMenu`, which is what a Mac app's menu should
  be. Linux has no menu Rune can ask the system for, and until now each request was answered
  "dismissed" at once: More, every picker in Settings and the walkthrough's model choice did
  nothing in a real window. There the menu is drawn in the window (`ui/menu.rs`, rune-kit's
  `Menu` in Runola's look: `elevated`, radius 12, the floating shadow, one `selected`
  highlight for pointer and keys). [design/forms.md](design/forms.md) has the details.

Rejected:

- **In-window menus on the Mac too** (`in_window_popup_menus`): one look everywhere, but a
  drawn menu can't leave the window and isn't the menu the rest of the Mac uses, beside a
  real menu bar that is.
- **A red "Move to Trash"** on Linux only: the same menu would read differently on the two
  platforms.

