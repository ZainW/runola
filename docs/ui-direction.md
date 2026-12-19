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

## Home shows the day

Decided 18 December 2026.

- **The title is today's date in words** ("Friday 18 December"), where "Runola" was. The
  window already says whose it is.
- **Under the Start button, what is waiting, each section only when it has something:**
  Waiting for notes (as before), New notes (finished notes not yet opened, newest first, at
  most four, each with the sidebar's clay ring and one line that gives a reason to open it:
  the first point of the notes when they are in memory, else who was there), and Yours to do
  (your open action items, at most four, only with the experimental Action items switch on).
- **Ticking an item on Home takes it off the list**, with the same Undo toast as the Action
  items page. Home lists what is open, so a ticked row has no place to stay.
- **Recovered notes appear under Waiting for notes**, including on finished meetings. The
  sidebar shows an amber triangle and “Notes not saved” for any meeting with a draft waiting.
- **An empty library says what will be here** and offers Import recording… beside Start. The
  key hints are left out there: ⌘O is on the button and there is nothing to search.
- **Two key hints at the foot**, as text: ⌘K to search or ask, ⌘O to import.
- **Still one filled button on the card:** Start recording.

Rejected:

- **"Runola" as the title** (as before): it repeated the window's own name and said nothing
  about the day.
- **A greeting or a count** ("3 things waiting"): words that only restate the lists under
  them.
- **The owner on each of your items** ("Me: …"): every row would start with the same word.
- **Ticked items staying until you leave**, as on the Action items page: Home has no "since
  the page opened", and the row would sit ticked in a list headed "to do".
- **Unread notes read from disk for their first point**: it would read files on the window's
  thread. A meeting not opened since Runola started says who was there instead.
- **The key hints as buttons**: the sidebar and the header already have both controls.

## The live card shows the last minute

Decided 18 December 2026.

- **A level history for each side, in place of the level bar.** A bar shows this instant and
  can't answer "has the other side been coming through?". The strip keeps a minute: two
  samples a second, each the loudest level since the one before, as 2 pt bars 24 pt tall with
  the newest at the right. Silence is a row of dots and speech rises out of it. Time before
  the recording began is drawn as dots in `line`.
- **"Me" is the accent, "Others" is `secondary`**, as you are the accent everywhere else.
  Against paper: accent 4.5:1 light and 6.6:1 dark, `secondary` 6.2:1 and 6.8:1.
- **Nothing eases or slides.** It is data, and the rightmost bar is the level now.
- **Silence is said in words.** A side heard earlier that has been silent for 30 seconds while
  the other side is heard gets "Nothing heard for 0:42" under its strip, in amber, counting
  up, until sound returns. Never both sides at once: a pause is not a fault. Never a side not
  heard yet: before anyone joins there is nothing to hear.
- **Silence is a meter position of 0.0625 or less**, about -45 dBFS: just over the meter's
  -48 dB foot and the -50 dBFS under which a saved track counts as empty. It is also the level
  the strip draws as a dot, so the words and the picture can't disagree.
- **The strip is never wider than the minute it keeps** (362 pt), so it has no stretch it
  can't fill.
- **The line's place is kept.** Each strip has 16 pt under it whether or not the words are
  there, so nothing moves when they come or go. With the transcript card hidden the strips
  sit above the notepad, and a line arriving must not move the text being typed.
- **With the transcript card hidden, the strips move to the meeting page**, on a line of
  their own under the Stop button, 276 pt wide: what fits the card at its narrowest, and the
  same 46 seconds the live card shows at its usual width.

Rejected:

- **The level bars** (as before): right about now, silent about the last minute.
- **A scrolling waveform**: motion beside the notes you are typing, and Reduce Motion would
  need a second design.
- **Colouring the quiet strip amber**: colour alone, and the dots already show the silence.
  The words say how long.
- **Warning as soon as a side is silent**: people pause. Half a minute with the other side
  talking is the point where it is more likely a fault than a pause.
- **A warning when both sides are silent**: that is a quiet room, or a call on hold.
- **The line pushing down what is under it**: the push does draw the eye, but amber words
  beside a row of dots already do, and on the meeting page it moved the notes mid-sentence.
- **The old 4 pt bars on the meeting page**: the narrow window is where the live card can't
  be seen, so it is where the history is needed most.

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

## Launch

Decided 19 December 2026.

- **The first thing on screen is the window itself.** On Linux Rune paints the first frame
  on the CPU before a GPU exists, and it is the whole real frame: the theme's own chrome and
  paper, the sidebar and card where they will stay, at the size and sidebar state the window
  closed with, with its text. The GPU takes over later and nothing changes. So Runola draws
  nothing of its own before that frame.
- **It opens in the colours it closed in.** The desktop's light or dark is kept from the
  last run (`appearance.rs`), so the first frame doesn't wait for the desktop to say again.
  If the desktop changed while Runola was closed and is slow to answer, the window opens in
  the old colours and turns once; before, it waited up to a tenth of a second instead.
- **The hand-over is a cut.** No fade, with Reduce Motion or without.

Rejected:

- **A splash or a logo**: it would be replaced within a refresh.
- **A skeleton of flat shapes**: the real frame costs the same 12 ms to draw, and a skeleton
  that is wrong about one panel is worse than paper.
- **A fade from the early frame to the GPU's**: they are the same picture.

