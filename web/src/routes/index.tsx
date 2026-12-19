import * as stylex from '@stylexjs/stylex'
import { createFileRoute } from '@tanstack/react-router'
import { Chapter } from '../components/Chapter'
import { EngineTable, MeetingFolder, NotesPair, Terminal } from '../components/figures'
import { AskShot, TranscriptShot, WindowShot, windowPreloads } from '../components/Shot'
import { ButtonLink, Code, TextLink } from '../components/ui'
import { getRelease, type Release } from '../release'
import { SITE_URL } from '../site'
import { softwareApplication } from '../structured-data'
import { color, font, media } from '../tokens.stylex'

export const Route = createFileRoute('/')({
  loader: () => getRelease(),
  staleTime: 60_000,
  head: ({ loaderData }) => ({
    meta: [{ property: 'og:url', content: `${SITE_URL}/` }],
    links: [{ rel: 'canonical', href: `${SITE_URL}/` }, ...windowPreloads('after')],
    scripts: [softwareApplication(loaderData)],
  }),
  component: Home,
})

const styles = stylex.create({
  hero: { paddingInline: 16, paddingTop: 'clamp(48px, 9vw, 112px)' },
  heroCopy: { maxWidth: 1000, marginInline: 'auto', paddingInlineStart: { default: 0, [media.wide]: 80 } },
  heroTitle: {
    maxWidth: '16ch',
    fontFamily: font.serif,
    fontSize: 'clamp(40px, 6.4vw, 76px)',
    fontWeight: 400,
    lineHeight: { default: 1.1, [media.roomy]: 1.04 },
    letterSpacing: '-0.022em',
    textWrap: 'balance',
  },
  lede: {
    maxWidth: '30em',
    marginTop: 28,
    color: color.text2,
    fontFamily: font.serif,
    fontSize: 'clamp(18px, 1.9vw, 21px)',
    lineHeight: 1.5,
    textWrap: 'pretty',
  },
  actions: {
    display: 'flex',
    flexWrap: 'wrap',
    alignItems: 'center',
    columnGap: 24,
    rowGap: 14,
    marginTop: 36,
    fontSize: 15,
  },
  state: { flexBasis: { default: '100%', [media.wide]: 'auto' }, color: color.text2, fontSize: 14 },
  heroWindow: { maxWidth: 1180, marginInline: 'auto', marginTop: 'clamp(48px, 7vw, 88px)' },
  caption: {
    marginTop: 16,
    color: color.text2,
    fontSize: 14,
    lineHeight: 1.5,
    textAlign: 'center',
    textWrap: 'balance',
  },
  // Below 700px the palette is wider than the page and scrolls in its frame.
  captionPhone: { display: { default: 'inline', [media.roomy]: 'none' } },
  closingActions: { display: 'flex', flexWrap: 'wrap', alignItems: 'center', columnGap: 24, rowGap: 14, marginTop: 12 },
  closingState: { color: color.text2, fontFamily: font.sans, fontSize: 14 },
})

function releaseState(release: Release | null) {
  return release
    ? `Version ${release.version}, for Apple silicon Macs and x86_64 Linux.`
    : 'No release yet. The download page says what’s coming.'
}

function Home() {
  const release = Route.useLoaderData()
  return (
    <main id="main">
      <section aria-labelledby="hero-title" {...stylex.props(styles.hero)}>
        <div {...stylex.props(styles.heroCopy)}>
          <h1 id="hero-title" {...stylex.props(styles.heroTitle)}>
            Jot a few lines in the meeting. Runola writes up the rest.
          </h1>
          <p {...stylex.props(styles.lede)}>
            Runola is a meeting recorder for Linux and macOS. It records your microphone and whatever your computer
            plays, transcribes the call once it’s over, and turns the lines you typed into finished notes. No bot
            joins the call, and each meeting is a plain folder on your disk.
          </p>
          <div {...stylex.props(styles.actions)}>
            <ButtonLink to="/download">Download</ButtonLink>
            <TextLink alone to="/" hash="during">
              How it works
            </TextLink>
            <span {...stylex.props(styles.state)}>{releaseState(release)}</span>
          </div>
        </div>
        <div data-settle {...stylex.props(styles.heroWindow)}>
          <WindowShot
            name="after"
            eager
            alt="The Runola window after a meeting: a list of meetings on the left, the finished notes in the middle and the transcript on the right."
          />
        </div>
      </section>

      <Chapter
        id="during"
        time="14:00"
        label="The call starts"
        title="During the call, it’s a notepad"
        note={
          <>
            <p>
              Start a recording from the window, or from a key you bind to <Code>runola --toggle</Code>.
            </p>
            <p>
              The menu bar on a Mac, or the tray on Linux, has the same controls. When a meeting app opens the
              microphone, Runola offers to record with a notification.
            </p>
          </>
        }
        figure={
          <>
            <WindowShot
              name="during"
              alt="The Runola window while recording: a timer, level meters for you and for everyone else, and four lines of rough notes."
            />
            <p {...stylex.props(styles.caption)}>
              Thirteen minutes into a call in Firefox. The two meters are your microphone and everyone else.
            </p>
          </>
        }
      >
        <p>
          Start a recording and Runola gives you a blank page and a timer. Type what you’d write down anyway: a price,
          or who owes what by Thursday.
        </p>
        <p>
          While you type, Runola records two tracks. One is your microphone. The other is whatever the computer plays,
          so it works with whichever app the call is in, and your voice is never mixed up with anyone else’s.
        </p>
        <p>
          Nothing is transcribed while you talk, unless you turn on a rough transcript in Settings. That one is heard on
          your computer and never saved. Unless you choose Soniox, the recording never leaves your machine.
        </p>
      </Chapter>

      <Chapter
        id="after"
        time="14:47"
        label="The call ends"
        title="When the call ends, Runola writes it up"
        note={
          <>
            <p>Chips under the title name what transcribed the audio and which model wrote the notes.</p>
            <p>A meeting you didn’t name is titled from its notes.</p>
            <p>Each point links to the moment in the recording it came from.</p>
            <p>
              Action items from every meeting can be collected on one page, to tick off. It’s experimental, turned on
              in Settings.
            </p>
            <p>If a write-up goes wrong, the recording is still there and you can run it again.</p>
          </>
        }
        figure={<NotesPair />}
      >
        <p>
          Stop the recording and Runola transcribes it. Then a model reads your notes next to the transcript and
          writes the finished version: your four lines, filled in with what was said.
        </p>
        <p>
          Your own words stay in full ink and whatever the transcript added is a step lighter, so you can tell what
          you wrote from what was filled in. The notes you typed are kept as they were, one tab over.
        </p>
      </Chapter>

      <Chapter
        id="transcript"
        label="Any time after"
        title="Check any line against the recording"
        layout="beside"
        note={
          <p>Find a word in one transcript, or search the notes and transcripts of every meeting from the sidebar.</p>
        }
        figure={
          <TranscriptShot alt="The transcript card: each turn has a speaker and a time, with a playback bar and a search field underneath." />
        }
      >
        <p>
          The transcript sits beside the notes, one turn per speaker, each with the time it was said. Click a line and
          playback starts from that moment.
        </p>
        <p>
          Your microphone is always Me. Everyone else is told apart by voice, and renaming Speaker 3 once renames
          them through the whole meeting.
        </p>
      </Chapter>

      <Chapter
        id="ask"
        label="Weeks later"
        title="Ask what was decided"
        layout="text"
        note={
          <>
            <p>
              <Code>runola ask "…"</Code> does the same from a terminal.
            </p>
            <p>A meeting you’ve kept from assistants is left out of All meetings.</p>
          </>
        }
        figure={
          <>
            <AskShot alt="The ⌘K palette with the question “What did we agree on pricing?” and All meetings chosen. The answer has three statements, each followed by the meeting and the time it came from, and the two meetings it read are listed underneath." />
            <p {...stylex.props(styles.caption)}>
              Asked of every meeting. The kickoff didn’t mention pricing, and the answer says so.
              <span {...stylex.props(styles.captionPhone)}> Scroll the picture sideways to read the rest.</span>
            </p>
          </>
        }
      >
        <p>
          Press ⌘K, or Ctrl+K on Linux, and type. A few words find meetings by title, by notes and by what was said.
          A question goes to the model that writes your notes, and it answers from your notes and transcripts.
        </p>
        <p>
          Each statement in the answer is followed by the time it came from, and pressing one opens that meeting at
          that line. You choose This meeting or All meetings. When none of your meetings mention what you asked
          about, the answer says so instead of guessing.
        </p>
      </Chapter>

      <Chapter
        id="audio"
        title="You choose where the audio goes"
        layout="text"
        note={
          <p>
            The model that writes the notes never gets audio. It reads your notes and the transcript. It can be a
            ChatGPT, Claude, Cursor or Copilot plan you already pay for, through that plan’s own app, the OpenCode
            already running on your computer, a model in LM Studio or Ollama, or any OpenAI-compatible endpoint.
          </p>
        }
        figure={<EngineTable />}
      >
        <p>
          The first time Runola opens, it asks where meetings should be transcribed. The default is your own
          computer, with Parakeet or one of Cohere’s Transcribe 2 models, and nothing is uploaded. Soniox, in the cloud, is faster and
          copes with a crowded call, but needs an account. You can switch in Settings at any time.
        </p>
      </Chapter>

      <Chapter id="files" title="Every meeting is a folder" layout="text" figure={<MeetingFolder />}>
        <p>
          Runola keeps meetings in <Code>~/Documents/Runola</Code>, or a folder you choose, one folder each. The notes
          are Markdown, the transcript is JSON and the audio is two Ogg files, so all of it opens without Runola.
        </p>
        <p>
          A recording made elsewhere, like a Zoom download or a voice memo, can be imported as a meeting. It keeps
          one Ogg file and is written up the same way.
        </p>
        <p>There’s no account and nothing to export. To back up a meeting, copy its folder.</p>
      </Chapter>

      <Chapter
        id="terminal"
        title="It also runs from a terminal, and inside your assistant"
        layout="text"
        figure={<Terminal />}
      >
        <p>
          The app is also the command <Code>runola</Code>. It records, imports, searches, asks, lists action items and
          exports, and the commands that read take <Code>--json</Code> for a script.
        </p>
        <p>
          Claude Code, Claude Desktop, Codex, Cursor, VS Code and OpenCode can read your meetings through a server
          that runs on your computer, with no port and no account. It is off until you turn it on. Assistants can
          only read until you allow more, and they can never delete a meeting, hear audio, see file paths or read
          your keys.
        </p>
        <p>
          <TextLink alone to="/assistants">
            Set up your assistant
          </TextLink>
        </p>
      </Chapter>

      <Chapter id="get" title="Runs on Linux and macOS" layout="text">
        <p>Runola needs an Apple silicon Mac on macOS 27 or later, or x86_64 Linux with PipeWire.</p>
        <div {...stylex.props(styles.closingActions)}>
          <ButtonLink to="/download">Download</ButtonLink>
          <span {...stylex.props(styles.closingState)}>{releaseState(release)}</span>
        </div>
      </Chapter>
    </main>
  )
}
