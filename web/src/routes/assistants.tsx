import * as stylex from '@stylexjs/stylex'
import { Link, createFileRoute } from '@tanstack/react-router'
import type { ReactNode } from 'react'
import {
  ASK,
  ASSISTANTS,
  CATCH_UP,
  CONNECT,
  DEFAULT_ASSISTANT,
  LEVELS,
  NEVER,
  OSES,
  ON_OS,
  OS_NAME,
  STATUS_TOOL,
  TOOLS,
  type Assistant,
  type Os,
  type Snippet,
  assistant,
  markdown,
} from '../assistants'
import { Code, Command, CopyButton, TextLink } from '../components/ui'
import { SITE_URL } from '../site'
import { softwareApplication } from '../structured-data'
import { color, font, media, radius, shadow } from '../tokens.stylex'

const TITLE = 'Runola in your assistant'
const ABOUT =
  'Let Claude Code, Codex, Cursor and other assistants read your Runola meetings, on your computer. How to connect each one.'

type Search = { for?: string; os?: Os }

export const Route = createFileRoute('/assistants')({
  validateSearch: (search: Record<string, unknown>): Search => ({
    for: ASSISTANTS.some((a) => a.key === search.for) ? (search.for as string) : undefined,
    os: search.os === 'mac' || search.os === 'linux' ? search.os : undefined,
  }),
  head: () => ({
    meta: [
      { title: TITLE },
      { name: 'description', content: ABOUT },
      { property: 'og:title', content: TITLE },
      { property: 'og:description', content: ABOUT },
      { property: 'og:url', content: `${SITE_URL}/assistants` },
      { name: 'twitter:title', content: TITLE },
      { name: 'twitter:description', content: ABOUT },
    ],
    links: [
      { rel: 'canonical', href: `${SITE_URL}/assistants` },
      { rel: 'alternate', type: 'text/markdown', href: `${SITE_URL}/assistants.md` },
    ],
    scripts: [softwareApplication()],
  }),
  component: Assistants,
})

// Where the list of assistants moves beside the steps.
const SIDE = '@media (min-width: 860px)'

const styles = stylex.create({
  page: {
    maxWidth: 1032,
    marginInline: 'auto',
    paddingInline: 16,
    paddingTop: 'clamp(48px, 9vw, 112px)',
  },
  title: {
    maxWidth: '16ch',
    fontFamily: font.serif,
    fontSize: 'clamp(36px, 5vw, 56px)',
    fontWeight: 400,
    lineHeight: 1.06,
    letterSpacing: '-0.02em',
    textWrap: 'balance',
  },
  lede: {
    maxWidth: '42ch',
    marginTop: 20,
    color: color.text2,
    fontFamily: font.serif,
    fontSize: 'clamp(18px, 1.9vw, 21px)',
    lineHeight: 1.6,
    textWrap: 'pretty',
  },
  layout: {
    display: 'grid',
    gridTemplateColumns: { default: 'minmax(0, 1fr)', [SIDE]: '200px minmax(0, 1fr)' },
    columnGap: 48,
    rowGap: 32,
    marginTop: 'clamp(40px, 6vw, 64px)',
  },
  side: {
    display: 'flex',
    flexDirection: { default: 'row', [SIDE]: 'column' },
    flexWrap: 'wrap',
    alignSelf: 'start',
    gap: { default: 4, [SIDE]: 2 },
    position: { default: 'static', [SIDE]: 'sticky' },
    top: 76,
  },
  sideCaption: {
    width: '100%',
    paddingInline: 12,
    paddingBottom: 6,
    color: color.text2,
    fontSize: 12,
    fontWeight: 500,
    letterSpacing: '0.05em',
    textTransform: 'uppercase',
  },
  pick: {
    display: 'flex',
    alignItems: 'center',
    justifyContent: 'space-between',
    gap: 12,
    minHeight: 44,
    paddingInline: 12,
    borderRadius: radius.card,
    color: { default: color.text2, ':hover': { default: null, [media.hover]: color.text } },
    backgroundColor: { default: null, ':hover': { default: null, [media.hover]: color.hover }, ':active': color.hover },
    fontSize: 15,
    transitionProperty: 'color, background-color',
    transitionDuration: '150ms',
    transitionTimingFunction: 'ease',
  },
  picked: {
    color: color.text,
    backgroundColor: { default: color.paper, ':hover': { default: color.paper, [media.hover]: color.paper } },
    boxShadow: shadow.raised,
  },
  pickNote: { color: color.text2, fontSize: 12 },
  content: { display: 'grid', gap: 64, minWidth: 0 },
  steps: { display: 'grid', gap: 40 },
  step: { display: 'grid', gridTemplateColumns: '28px minmax(0, 1fr)', columnGap: 16 },
  number: {
    display: 'grid',
    placeItems: 'center',
    width: 28,
    height: 28,
    borderRadius: '50%',
    backgroundColor: color.accentSoft,
    color: color.accentFillHover,
    fontSize: 14,
    fontWeight: 600,
    fontVariantNumeric: 'tabular-nums',
  },
  stepBody: { display: 'grid', gap: 12, minWidth: 0 },
  stepTitle: { paddingTop: 2, fontSize: 17, fontWeight: 600, lineHeight: 1.4, textWrap: 'balance' },
  small: { color: color.text2, fontSize: 15, lineHeight: 1.6, textWrap: 'pretty' },
  osRow: { display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: 12 },
  os: {
    display: 'inline-flex',
    gap: 2,
    padding: 2,
    borderRadius: 10,
    backgroundColor: color.well,
    boxShadow: `inset 0 0 0 1px ${color.line}`,
  },
  osOption: {
    display: 'inline-flex',
    alignItems: 'center',
    minHeight: 44,
    paddingInline: 14,
    borderRadius: 8,
    color: { default: color.text2, ':hover': { default: null, [media.hover]: color.text } },
    backgroundColor: { default: null, ':active': color.hover },
    fontSize: 14,
    transitionProperty: 'color, background-color',
    transitionDuration: '150ms',
    transitionTimingFunction: 'ease',
  },
  osPicked: { color: color.text, backgroundColor: color.paper, boxShadow: shadow.raised },
  osLabel: { fontSize: 14, fontWeight: 500 },
  snippets: { display: 'grid', gap: 10 },
  section: { display: 'grid', gap: 16 },
  heading: {
    fontFamily: font.serif,
    fontSize: 'clamp(24px, 2.6vw, 30px)',
    fontWeight: 400,
    lineHeight: 1.2,
    letterSpacing: '-0.01em',
    textWrap: 'balance',
  },
  body: { maxWidth: '62ch', color: color.text2, fontSize: 16, lineHeight: 1.6, textWrap: 'pretty' },
  levels: { overflow: 'hidden', borderRadius: radius.window, backgroundColor: color.paper, boxShadow: shadow.raised },
  level: {
    display: 'grid',
    gridTemplateColumns: { default: '1fr', [media.roomy]: '110px 1fr auto' },
    alignItems: 'baseline',
    columnGap: 16,
    rowGap: 4,
    paddingInline: 16,
    paddingBlock: 14,
  },
  ruled: { borderTopWidth: 1, borderTopStyle: 'solid', borderTopColor: color.line },
  levelName: { fontFamily: font.mono, fontSize: 14 },
  levelLets: { fontSize: 15, lineHeight: 1.5 },
  levelWhen: { color: color.text2, fontSize: 14, whiteSpace: 'nowrap' },
  tools: { display: 'grid', gap: 8 },
  toolRow: {
    display: 'grid',
    gridTemplateColumns: { default: '1fr', [media.roomy]: '110px 1fr' },
    alignItems: 'baseline',
    columnGap: 16,
    rowGap: 4,
  },
  toolNames: { color: color.text2, fontSize: 14, lineHeight: 1.6 },
  faqs: { display: 'grid', gap: 8 },
  faq: { borderRadius: radius.card, backgroundColor: color.paper, boxShadow: shadow.raised },
  faqQuestion: {
    display: 'flex',
    alignItems: 'center',
    justifyContent: 'space-between',
    gap: 16,
    minHeight: 52,
    paddingInline: 16,
    backgroundColor: { default: null, ':active': color.hover },
    fontSize: 16,
    fontWeight: 500,
    cursor: 'pointer',
    listStyle: 'none',
    '::-webkit-details-marker': { display: 'none' },
  },
  faqAnswer: { display: 'grid', gap: 10, paddingInline: 16, paddingBottom: 16 },
  more: { display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: 16 },
})

function Assistants() {
  const search = Route.useSearch()
  const picked = assistant(search.for)
  return (
    <main id="main" {...stylex.props(styles.page)}>
      <h1 {...stylex.props(styles.title)}>Runola in your assistant</h1>
      <p {...stylex.props(styles.lede)}>
        Ask Claude Code or Cursor what was decided, who owns what, what Priya said about pricing. It reads your
        meetings and action items, including what’s already done, on your computer, through Runola.
      </p>
      <div {...stylex.props(styles.layout)}>
        <nav aria-label="Assistants" {...stylex.props(styles.side)}>
          <span {...stylex.props(styles.sideCaption)}>Your assistant</span>
          {ASSISTANTS.map((a) => (
            <Link
              key={a.key}
              to="/assistants"
              search={(prev) => ({ ...prev, for: a.key === DEFAULT_ASSISTANT ? undefined : a.key })}
              resetScroll={false}
              aria-current={a.key === picked.key ? 'page' : undefined}
              {...stylex.props(styles.pick, a.key === picked.key && styles.picked)}
            >
              {a.name}
              {a.app && <span {...stylex.props(styles.pickNote)}>app</span>}
            </Link>
          ))}
        </nav>
        <div {...stylex.props(styles.content)}>
          <Steps assistant={picked} os={search.os} />
          <Allowed />
          <Troubleshooting />
          <div {...stylex.props(styles.more)}>
            <CopyButton text={markdown()} variant="quiet" label="Copy this page as Markdown" />
            <TextLink alone href="/assistants.md">
              Open it as a Markdown file
            </TextLink>
          </div>
        </div>
      </div>
    </main>
  )
}

function Step({ number, title, children }: { number: number; title: string; children: ReactNode }) {
  return (
    <li {...stylex.props(styles.step)}>
      <span aria-hidden="true" {...stylex.props(styles.number)}>
        {number}
      </span>
      <div {...stylex.props(styles.stepBody)}>
        <h2 {...stylex.props(styles.stepTitle)}>{title}</h2>
        {children}
      </div>
    </li>
  )
}

function Steps({ assistant, os }: { assistant: Assistant; os: Os | undefined }) {
  return (
    <ol {...stylex.props(styles.steps)}>
      <Step number={1} title="Install Runola">
        <p {...stylex.props(styles.small)}>
          The latest Runola, from the <TextLink to="/download">download page</TextLink>. On Linux the installer puts{' '}
          <Code>runola</Code> on your PATH. On a Mac, open Runola’s Settings, then Command line, then Install.
        </p>
      </Step>
      <Step number={2} title={`Connect ${assistant.name}`}>
        <p {...stylex.props(styles.small)}>
          The quick way, for every assistant on your computer at once. It shows exactly what it will change and asks
          first:
        </p>
        <Command variant="primary">{CONNECT}</Command>
        <p {...stylex.props(styles.small)}>Or by hand:</p>
        <ByHand assistant={assistant} os={os} />
        {assistant.after && <p {...stylex.props(styles.small)}>{assistant.after}</p>}
        <p {...stylex.props(styles.small)}>
          {assistant.name} keeps its settings in <Code breaks>{assistant.settings[os ?? 'mac']}</Code>
          {assistant.settings.mac !== assistant.settings.linux && !os && (
            <>
              {' '}
              on a Mac and <Code breaks>{assistant.settings.linux}</Code> on Linux
            </>
          )}
          . <TextLink href={assistant.docs}>{assistant.name}’s own MCP instructions</TextLink>
        </p>
      </Step>
      <Step number={3} title="Turn assistants on">
        <p {...stylex.props(styles.small)}>
          <Code>{CONNECT}</Code> turns them on. By hand, it’s Runola’s Settings, then Assistants, or:
        </p>
        <Command>runola assistants on</Command>
      </Step>
      <Step number={4} title="Ask">
        <p {...stylex.props(styles.small)}>
          Restart {assistant.name}, then ask about a meeting.
          {assistant.key === 'claude-code' && ' Runola’s prompts are slash commands there:'}
        </p>
        {assistant.key === 'claude-code' && <Command>{CATCH_UP}</Command>}
        <Command>{ASK}</Command>
      </Step>
    </ol>
  )
}

/** The steps to add Runola by hand. Apps get Runola's full path, which differs by computer. */
function ByHand({ assistant, os }: { assistant: Assistant; os: Os | undefined }) {
  if (!assistant.app) {
    return <Snippets snippets={assistant.steps('mac')} />
  }
  const shown = os ? [os] : OSES
  return (
    <>
      <div {...stylex.props(styles.osRow)}>
        <p {...stylex.props(styles.small)}>
          {assistant.name} opens from the Dock or a launcher, so it doesn’t see your terminal’s PATH. It gets Runola’s
          full path; “you” is your user name.
        </p>
        <span {...stylex.props(styles.osLabel)} id="your-computer">
          Your computer
        </span>
        <div role="group" aria-labelledby="your-computer" {...stylex.props(styles.os)}>
          {OSES.map((choice) => (
            <Link
              key={choice}
              to="/assistants"
              search={(prev) => ({ ...prev, os: choice === os ? undefined : choice })}
              resetScroll={false}
              aria-current={choice === os ? 'true' : undefined}
              {...stylex.props(styles.osOption, choice === os && styles.osPicked)}
            >
              {OS_NAME[choice]}
            </Link>
          ))}
        </div>
      </div>
      {shown.map((choice) => (
        <div key={choice} {...stylex.props(styles.snippets)}>
          {!os && <h3 {...stylex.props(styles.osLabel)}>{ON_OS[choice]}</h3>}
          <Snippets snippets={assistant.steps(choice)} />
        </div>
      ))}
    </>
  )
}

function Snippets({ snippets }: { snippets: Snippet[] }) {
  return (
    <div {...stylex.props(styles.snippets)}>
      {snippets.map((s, i) => (
        <div key={s.text} {...stylex.props(styles.snippets)}>
          {s.kind === 'file' && (
            <p {...stylex.props(styles.small)}>
              {i > 0 ? 'Or add' : 'Add'} this to <Code breaks>{s.file ?? ''}</Code>, beside anything already there:
            </p>
          )}
          <Command>{s.text}</Command>
        </div>
      ))}
    </div>
  )
}

function Allowed() {
  return (
    <section aria-labelledby="allowed" {...stylex.props(styles.section)}>
      <h2 id="allowed" {...stylex.props(styles.heading)}>
        What it may do
      </h2>
      <p {...stylex.props(styles.body)}>You decide, in Runola, and an assistant can’t change it.</p>
      <div {...stylex.props(styles.levels)}>
        {LEVELS.map((level, i) => (
          <div key={level.name} {...stylex.props(styles.level, i > 0 && styles.ruled)}>
            <code {...stylex.props(styles.levelName)}>{level.name}</code>
            <span {...stylex.props(styles.levelLets)}>{level.lets}</span>
            <span {...stylex.props(styles.levelWhen)}>{level.first ? 'Allowed' : 'Not until you allow it'}</span>
          </div>
        ))}
      </div>
      <p {...stylex.props(styles.body)}>
        <Code>{STATUS_TOOL}</Code> is always available. The tools each level adds:
      </p>
      <div {...stylex.props(styles.tools)}>
        {TOOLS.map((group) => (
          <div key={group.level} {...stylex.props(styles.toolRow)}>
            <code {...stylex.props(styles.levelName)}>{group.level}</code>
            <span {...stylex.props(styles.toolNames)}>
              {group.names.map((name, i) => (
                <span key={name}>
                  {i > 0 && ', '}
                  <Code>{name}</Code>
                </span>
              ))}
            </span>
          </div>
        ))}
      </div>
      <p {...stylex.props(styles.body)}>{NEVER} Allow more in Runola’s Settings, then Assistants, or:</p>
      <Command>runola assistants access read,edit</Command>
    </section>
  )
}

function Faq({ question, children }: { question: string; children: ReactNode }) {
  return (
    <details {...stylex.props(styles.faq)}>
      <summary {...stylex.props(styles.faqQuestion)}>
        {question}
        <span aria-hidden="true" data-open-mark="">
          +
        </span>
      </summary>
      <div {...stylex.props(styles.faqAnswer)}>{children}</div>
    </details>
  )
}

function Troubleshooting() {
  return (
    <section aria-labelledby="trouble" {...stylex.props(styles.section)}>
      <h2 id="trouble" {...stylex.props(styles.heading)}>
        If it doesn’t show up
      </h2>
      <div {...stylex.props(styles.faqs)}>
        <Faq question="It can’t find runola">
          <p {...stylex.props(styles.small)}>
            An app opened from the Dock or a launcher doesn’t see your terminal’s PATH. Use the full path, which{' '}
            <Code>{CONNECT}</Code> does for you.
          </p>
        </Faq>
        <Faq question="It says Runola is turned off">
          <p {...stylex.props(styles.small)}>Assistants are connected but not allowed in. Turn them on:</p>
          <Command>runola assistants on</Command>
        </Faq>
        <Faq question="Runola’s tools aren’t listed">
          <p {...stylex.props(styles.small)}>Restart the assistant after connecting it. It reads its settings when it starts.</p>
        </Faq>
        <Faq question="Check everything">
          <Command>runola doctor</Command>
          <p {...stylex.props(styles.small)}>It says what works, and the command that fixes what doesn’t.</p>
        </Faq>
      </div>
    </section>
  )
}
