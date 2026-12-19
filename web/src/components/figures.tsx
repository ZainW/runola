import * as stylex from '@stylexjs/stylex'
import type { ReactNode } from 'react'
import { color, font, media, radius, shadow } from '../tokens.stylex'
import { a11y } from './ui'

const styles = stylex.create({
  card: {
    overflow: 'hidden',
    borderRadius: radius.window,
    backgroundColor: color.paper,
    boxShadow: shadow.raised,
  },
  pair: { display: 'grid', gridTemplateColumns: { default: '1fr', [media.roomy]: '5fr 8fr' } },
  side: { paddingInline: { default: 20, [media.roomy]: 28 }, paddingBlock: { default: 22, [media.roomy]: 28 } },
  typed: {
    borderBottomWidth: { default: 1, [media.roomy]: 0 },
    borderBottomStyle: 'solid',
    borderBottomColor: color.line,
    borderInlineEndWidth: { default: 0, [media.roomy]: 1 },
    borderInlineEndStyle: 'solid',
    borderInlineEndColor: color.line,
  },
  sideLabel: { marginBottom: 16, color: color.text2, fontSize: 13, fontWeight: 500 },
  rough: { display: 'grid', gap: 6, fontFamily: font.serif, fontSize: 17, lineHeight: 1.5 },
  written: { display: 'grid', gap: 22 },
  topic: { display: 'grid', gap: 10 },
  topicTitle: { fontFamily: font.serif, fontSize: 19, fontWeight: 700, lineHeight: 1.3 },
  points: { display: 'grid', gap: 10 },
  // What the transcript added. The visitor's own words sit inside in full ink.
  point: {
    position: 'relative',
    paddingInlineStart: 18,
    color: color.text2,
    fontFamily: font.serif,
    fontSize: 17,
    lineHeight: 1.55,
    textWrap: 'pretty',
    '::before': {
      content: '""',
      position: 'absolute',
      insetInlineStart: 3,
      top: '0.65em',
      width: 5,
      height: 5,
      borderRadius: '50%',
      backgroundColor: color.text3,
    },
  },
  own: { color: color.text, fontWeight: 400 },

  table: { width: '100%', borderCollapse: 'collapse', tableLayout: 'fixed', textAlign: 'start' },
  cell: {
    paddingInline: { default: 8, [media.roomy]: 20 },
    paddingBlock: { default: 12, [media.roomy]: 14 },
    verticalAlign: 'top',
    textAlign: 'start',
    fontSize: { default: 14, [media.roomy]: 15 },
    fontWeight: 400,
    lineHeight: 1.45,
  },
  ruled: { borderTopWidth: 1, borderTopStyle: 'solid', borderTopColor: color.line },
  corner: { width: { default: '6rem', [media.roomy]: '20%' } },
  engine: { fontWeight: 600 },
  engineNote: { display: 'block', color: color.text2, fontSize: 13, fontWeight: 400 },
  rowHead: { color: color.text2, overflowWrap: 'normal' },

  path: {
    paddingInline: { default: 16, [media.roomy]: 20 },
    paddingBlock: 14,
    fontFamily: font.mono,
    fontSize: 13,
    lineHeight: 1.5,
    overflowWrap: 'anywhere',
  },
  parent: { color: color.text2 },
  file: {
    display: 'grid',
    gridTemplateColumns: { default: '1fr', [media.roomy]: '17ch 1fr' },
    columnGap: 20,
    rowGap: 2,
    alignItems: 'baseline',
    paddingInline: { default: 16, [media.roomy]: 20 },
    paddingBlock: 11,
    borderTopWidth: 1,
    borderTopStyle: 'solid',
    borderTopColor: color.line,
    fontFamily: font.mono,
    fontSize: 13,
  },
  fileAbout: { color: color.text2, fontFamily: font.sans, fontSize: 14, lineHeight: 1.45 },

  run: {
    display: 'grid',
    gap: 6,
    paddingInline: { default: 16, [media.roomy]: 20 },
    paddingBlock: 14,
    fontFamily: font.mono,
    fontSize: 13,
    lineHeight: 1.55,
  },
  // A typed line is told from a printed one by its prompt and its weight, not only its ink.
  typedLine: { fontWeight: 500, overflowWrap: 'anywhere' },
  prompt: { color: color.text2, fontWeight: 400, userSelect: 'none' },
  // What the command printed, with its own spaces kept.
  printed: { color: color.text2, fontFamily: 'inherit', whiteSpace: 'pre-wrap', overflowWrap: 'anywhere' },
  // A line too long for the card wraps, and the rest of it hangs further in than any line starts.
  printedLine: { display: 'block', paddingInlineStart: '6ch', textIndent: '-6ch' },
})

function Own({ children }: { children: ReactNode }) {
  return <strong {...stylex.props(styles.own)}>{children}</strong>
}

/** The same meeting twice: the four lines typed during it, and the notes written from them. */
export function NotesPair() {
  return (
    <figure>
      <div {...stylex.props(styles.card, styles.pair)}>
        <div {...stylex.props(styles.side, styles.typed)}>
          <p {...stylex.props(styles.sideLabel)}>What you typed</p>
          <div {...stylex.props(styles.rough)}>
            <p>pricing — $12/seat? annual only</p>
            <p>priya → finance, thursday</p>
            <p>hamburg: SSO before pilot!! (SAML)</p>
            <p>discount for pilot — NO for now</p>
          </div>
        </div>
        <div {...stylex.props(styles.side)}>
          <p {...stylex.props(styles.sideLabel)}>What Runola wrote</p>
          <div {...stylex.props(styles.written)}>
            <div {...stylex.props(styles.topic)}>
              <h3 {...stylex.props(styles.topicTitle)}>Pricing</h3>
              <ul {...stylex.props(styles.points)}>
                <li {...stylex.props(styles.point)}>
                  <Own>$12 per seat, annual only</Own> at launch. Monthly billing comes later if churn looks fine.
                </li>
                <li {...stylex.props(styles.point)}>
                  <Own>Priya checks with finance by Thursday</Own> that the margin holds once SSO support costs are
                  added.
                </li>
              </ul>
            </div>
            <div {...stylex.props(styles.topic)}>
              <h3 {...stylex.props(styles.topicTitle)}>Hamburg pilot</h3>
              <ul {...stylex.props(styles.points)}>
                <li {...stylex.props(styles.point)}>
                  <Own>SSO before the pilot (SAML)</Own> is a hard requirement. Hamburg’s security team will block the
                  pilot without it.
                </li>
                <li {...stylex.props(styles.point)}>
                  <Own>No pilot discount for now.</Own> A discounted 20-seat start was asked for; revisit after the
                  pilot numbers.
                </li>
              </ul>
            </div>
          </div>
        </div>
      </div>
      <figcaption {...stylex.props(a11y.srOnly)}>
        The same meeting twice: the four lines typed during it, and the notes Runola wrote from them.
      </figcaption>
    </figure>
  )
}

const ENGINE_ROWS = [
  ['Runs on', 'Your processor: Parakeet, Cohere Transcribe 2 or its Nano for the words, Sortformer for the voices', 'Soniox’s servers'],
  ['Your audio', 'Never leaves the computer', 'Uploaded when the call ends, then deleted once it’s transcribed'],
  ['Speakers', 'Up to four voices', 'Tells many voices apart'],
  ['Languages', '25 European languages with Parakeet, 14 with Cohere’s models', 'Many more'],
  ['Speed', 'A long meeting takes a few minutes', 'Faster'],
  ['Setup', 'About 880 MB of models, downloaded once (670 MB for Nano, 2.5 GB for Transcribe 2)', 'A Soniox API key, billed by the hour of audio'],
] as const

/** The two transcription engines, side by side. */
export function EngineTable() {
  return (
    <div {...stylex.props(styles.card)}>
      <table {...stylex.props(styles.table)}>
        <caption {...stylex.props(a11y.srOnly)}>The two transcription engines compared</caption>
        <thead>
          <tr>
            <td {...stylex.props(styles.cell, styles.corner)} />
            <th scope="col" {...stylex.props(styles.cell, styles.engine)}>
              On this computer
              <span {...stylex.props(styles.engineNote)}>The default</span>
            </th>
            <th scope="col" {...stylex.props(styles.cell, styles.engine)}>
              Soniox
              <span {...stylex.props(styles.engineNote)}>In the cloud</span>
            </th>
          </tr>
        </thead>
        <tbody>
          {ENGINE_ROWS.map(([name, local, soniox]) => (
            <tr key={name}>
              <th scope="row" {...stylex.props(styles.cell, styles.ruled, styles.rowHead)}>
                {name}
              </th>
              <td {...stylex.props(styles.cell, styles.ruled)}>{local}</td>
              <td {...stylex.props(styles.cell, styles.ruled)}>{soniox}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  )
}

const FILES = [
  ['meeting.json', 'Title, times and speaker names'],
  ['notes.md', 'What you typed during the call'],
  ['enhanced.md', 'The notes Runola wrote'],
  ['transcript.json', 'Who said what, and when'],
  ['action-items.json', 'Which action items you ticked off'],
  ['mic.ogg', 'Your microphone'],
  ['system.ogg', 'Everything the computer played'],
] as const

/** What one meeting looks like on disk. */
export function MeetingFolder() {
  return (
    <div {...stylex.props(styles.card)}>
      <p {...stylex.props(styles.path)}>
        <span {...stylex.props(styles.parent)}>~/Documents/Runola/</span>2026-11-10 21.56 Weekly sync/
      </p>
      <dl>
        {FILES.map(([name, about]) => (
          <div key={name} {...stylex.props(styles.file)}>
            <dt>{name}</dt>
            <dd {...stylex.props(styles.fileAbout)}>{about}</dd>
          </div>
        ))}
      </dl>
    </div>
  )
}

const ROADMAP = 'Q1 roadmap review and pricing follow-up with Priya, Marcus and the Hamburg team'

// What `runola-cli` printed for the meeting in the screenshots, in a library holding only it.
const RUNS = [
  [
    'runola search churn',
    `${ROADMAP} · Tue 10 Nov 14:00
  notes      …comes later if churn looks fine. [01:12]
  said       [01:12] Priya Raman: …comes later if churn looks fine.`,
  ],
  [
    'runola todo',
    `${ROADMAP} · Tue 10 Nov 14:00
  [ ] Priya: confirm the $12 margin with finance by Thursday
  [ ] Marcus: dry-run the migration script on staging
  [ ] You: send Hamburg the SSO timeline tomorrow`,
  ],
  ['runola export last -o notes.md', 'Wrote notes.md'],
] as const

/** Three commands and what they print, for the meeting in the screenshots. */
export function Terminal() {
  return (
    <figure>
      <div {...stylex.props(styles.card)}>
        {RUNS.map(([command, output], i) => (
          <div key={command} {...stylex.props(styles.run, i > 0 && styles.ruled)}>
            <p {...stylex.props(styles.typedLine)}>
              <span aria-hidden="true" {...stylex.props(styles.prompt)}>
                ${' '}
              </span>
              <code>{command}</code>
            </p>
            <pre {...stylex.props(styles.printed)}>
              {output.split('\n').map((line, at) => (
                <span key={at} {...stylex.props(styles.printedLine)}>
                  {line}
                  {'\n'}
                </span>
              ))}
            </pre>
          </div>
        ))}
      </div>
      <figcaption {...stylex.props(a11y.srOnly)}>
        Three commands in a terminal, each followed by what it prints: a search of every meeting for a word, the open
        action items, and the latest meeting’s notes saved as a file.
      </figcaption>
    </figure>
  )
}
