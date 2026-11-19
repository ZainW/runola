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
