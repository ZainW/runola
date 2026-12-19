import * as stylex from '@stylexjs/stylex'
import { createFileRoute } from '@tanstack/react-router'
import { useEffect, useState, type ReactNode } from 'react'
import { ButtonLink, Code, Command, TextLink } from '../components/ui'
import { getRelease, type Asset, type Release } from '../release'
import { INSTALL_COMMAND, REPO_URL, SITE_URL } from '../site'
import { softwareApplication } from '../structured-data'
import { color, font, media, radius, shadow } from '../tokens.stylex'

const TITLE = 'Download Runola'
const ABOUT = 'Runola for Apple silicon Macs on macOS 27 or later, and for x86_64 Linux with PipeWire.'

export const Route = createFileRoute('/download')({
  loader: () => getRelease(),
  staleTime: 60_000,
  head: ({ loaderData }) => ({
    meta: [
      { title: TITLE },
      { name: 'description', content: ABOUT },
      { property: 'og:title', content: TITLE },
      { property: 'og:description', content: ABOUT },
      { property: 'og:url', content: `${SITE_URL}/download` },
      { name: 'twitter:title', content: TITLE },
      { name: 'twitter:description', content: ABOUT },
    ],
    links: [{ rel: 'canonical', href: `${SITE_URL}/download` }],
    scripts: [softwareApplication(loaderData)],
  }),
  component: Download,
})

const styles = stylex.create({
  page: {
    maxWidth: 1032,
    marginInline: 'auto',
    paddingInline: 16,
    paddingTop: 'clamp(48px, 9vw, 112px)',
  },
  column: { maxWidth: 640, marginInlineStart: { default: 'auto', [media.wide]: 80 }, marginInlineEnd: 'auto' },
  title: {
    fontFamily: font.serif,
    fontSize: 'clamp(36px, 5vw, 56px)',
    fontWeight: 400,
    lineHeight: 1.06,
    letterSpacing: '-0.02em',
    textWrap: 'balance',
  },
  lede: {
    marginTop: 20,
    color: color.text2,
    fontFamily: font.serif,
    fontSize: 'clamp(18px, 1.9vw, 21px)',
    lineHeight: 1.6,
    textWrap: 'pretty',
  },
  section: { display: 'grid', gap: 16, marginTop: 'clamp(56px, 7vw, 80px)' },
  heading: {
    fontFamily: font.serif,
    fontSize: 'clamp(24px, 2.6vw, 30px)',
    fontWeight: 400,
    lineHeight: 1.2,
    letterSpacing: '-0.01em',
    textWrap: 'balance',
  },
  body: { color: color.text2, fontSize: 16, lineHeight: 1.6, textWrap: 'pretty' },
  list: { display: 'grid', gap: 10, paddingInlineStart: 20, listStyleType: 'disc', color: color.text2, lineHeight: 1.6 },

  swap: { display: 'grid' },
  swapItem: { gridArea: '1 / 1' },
  swapHidden: { visibility: 'hidden' },
  card: { overflow: 'hidden', borderRadius: radius.window, backgroundColor: color.paper, boxShadow: shadow.raised },
  platform: {
    display: 'grid',
    gridTemplateColumns: { default: '1fr', [media.roomy]: '1fr auto' },
    alignItems: 'center',
    columnGap: 24,
    rowGap: 14,
    paddingInline: { default: 16, [media.roomy]: 20 },
    paddingBlock: 18,
  },
  ruled: { borderTopWidth: 1, borderTopStyle: 'solid', borderTopColor: color.line },
  // The name and, once the page knows, the tag that says this is the visitor's platform.
  platformHead: { display: 'flex', alignItems: 'center', gap: 8, minHeight: 22 },
  platformName: { fontSize: 17, fontWeight: 600, lineHeight: 1.3 },
  // Shorter than the name's line, so the row is the same height with it and without.
  yours: {
    display: 'inline-flex',
    alignItems: 'center',
    height: 20,
    paddingInline: 8,
    borderRadius: 999,
    backgroundColor: color.accentSoft,
    color: color.text,
    fontSize: 12,
    fontWeight: 500,
    lineHeight: 1,
    whiteSpace: 'nowrap',
  },
  platformNeeds: { marginTop: 2, color: color.text2, fontSize: 14, lineHeight: 1.5 },
  action: { justifySelf: 'start' },
  // Where a download button will be. It isn't a control, so it doesn't look like one you can press.
  pending: {
    display: 'inline-flex',
    alignItems: 'center',
    height: 36,
    paddingInline: 16,
    borderRadius: 999,
    borderWidth: 1,
    borderStyle: 'dashed',
    borderColor: color.lineStrong,
    color: color.text2,
    fontSize: 14,
    whiteSpace: 'nowrap',
  },
  sum: {
    gridColumn: '1 / -1',
    color: color.text2,
    fontFamily: font.mono,
    fontSize: 12,
    lineHeight: 1.5,
    overflowWrap: 'anywhere',
  },
  sumLabel: { fontFamily: font.sans, fontSize: 13 },
})

type Visitor = 'macos' | 'linux' | 'other'

/**
 * Which of the two builds the visitor's browser says it is running on, or `other` for
 * Windows, a phone or a tablet. Null on the server and until the page has hydrated. It reads
 * the platform only: a browser doesn't reliably say which chip a Mac has.
 */
function useVisitor(): Visitor | null {
  const [visitor, setVisitor] = useState<Visitor | null>(null)
  useEffect(() => {
    const hinted = (navigator as Navigator & { userAgentData?: { platform?: string } }).userAgentData?.platform
    const agent = navigator.userAgent
    const where = hinted || navigator.platform || agent
    const mac = /mac/i.test(where)
    // Android and ChromeOS call themselves Linux, and an iPad calls itself a Mac with a touch screen.
    if (/Android|iPhone|iPad|iPod|CrOS/.test(agent) || (mac && navigator.maxTouchPoints > 1)) setVisitor('other')
    else if (mac) setVisitor('macos')
    else setVisitor(/linux|x11/i.test(where) ? 'linux' : 'other')
  }, [])
  return visitor
}

function Platform({
  name,
  needs,
  asset,
  yours,
  first = false,
}: {
  name: string
  needs: ReactNode
  asset: Asset | undefined
  yours: boolean
  first?: boolean
}) {
  return (
    <div {...stylex.props(styles.platform, !first && styles.ruled)}>
      <div>
        <div {...stylex.props(styles.platformHead)}>
          <h3 {...stylex.props(styles.platformName)}>{name}</h3>
          {yours && <span {...stylex.props(styles.yours)}>Your computer</span>}
        </div>
        <p {...stylex.props(styles.platformNeeds)}>{needs}</p>
      </div>
      <div {...stylex.props(styles.action)}>
        {asset ? (
          <ButtonLink href={asset.url} size="sm" variant="quiet">
            Download for {name}
          </ButtonLink>
        ) : (
          <span {...stylex.props(styles.pending)}>Not released yet</span>
        )}
      </div>
      {asset && (
        <p {...stylex.props(styles.sum)}>
          <span {...stylex.props(styles.sumLabel)}>SHA-256</span> {asset.sha256}
        </p>
      )}
    </div>
  )
}

function Platforms({ release, visitor }: { release: Release | null; visitor: Visitor | null }) {
  return (
    <div {...stylex.props(styles.card)}>
      <Platform
        first
        name="macOS"
        needs="Apple silicon, macOS 27 or later"
        asset={release?.assets['macos-aarch64']}
        yours={visitor === 'macos'}
      />
      <Platform
        name="Linux"
        needs="x86_64, with PipeWire"
        asset={release?.assets['linux-x86_64']}
        yours={visitor === 'linux'}
      />
    </div>
  )
}

function Download() {
  const release = Route.useLoaderData()
  return (
    <main id="main" {...stylex.props(styles.page)}>
      <div {...stylex.props(styles.column)}>{release ? <Released release={release} /> : <NotYet />}</div>
    </main>
  )
}

function NotYet() {
  const visitor = useVisitor()
  return (
    <>
      <h1 {...stylex.props(styles.title)}>Runola isn’t out yet</h1>
      <p {...stylex.props(styles.lede)}>
        The first release will have a build for Apple silicon Macs and one for x86_64 Linux. They’ll be on this page
        as soon as it’s published.
      </p>

      <section aria-labelledby="platforms" {...stylex.props(styles.section)}>
        <h2 id="platforms" {...stylex.props(styles.heading)}>
          What it will run on
        </h2>
        <Platforms release={null} visitor={visitor} />
      </section>

      <section aria-labelledby="install" {...stylex.props(styles.section)}>
        <h2 id="install" {...stylex.props(styles.heading)}>
          How installing will work
        </h2>
        <p {...stylex.props(styles.body)}>
          One command in a terminal. It downloads the build for your computer, checks it against its SHA-256 and
          installs it: <Code>Runola.app</Code> into <Code>~/Applications</Code> on a Mac, or the app,{' '}
          <Code>runola-cli</Code> and a desktop entry into <Code>~/.local</Code> on Linux.
        </p>
        <p {...stylex.props(styles.body)}>
          Until then, <TextLink to="/" hash="during">see how Runola works</TextLink>.
        </p>
      </section>
    </>
  )
}

const BUILD_COMMAND = `git clone ${REPO_URL}.git && cd runola && scripts/install.sh`

function Released({ release }: { release: Release }) {
  const visitor = useVisitor()
  return (
    <>
      <h1 {...stylex.props(styles.title)}>Download Runola</h1>
      <p {...stylex.props(styles.lede)}>
        Version {release.version}, for Apple silicon Macs and x86_64 Linux.{' '}
        <TextLink to="/whats-new">What’s new</TextLink>
        {release.notesUrl && (
          <>
            {' · '}
            <TextLink href={release.notesUrl}>Release notes</TextLink>
          </>
        )}
      </p>

      <section aria-labelledby="install" {...stylex.props(styles.section)}>
        <h2 id="install" {...stylex.props(styles.heading)}>
          Install with one command
        </h2>
        <Command variant="primary">{INSTALL_COMMAND}</Command>
        <p {...stylex.props(styles.body)}>
          The script downloads the build for your computer, checks it against its SHA-256 and installs it:{' '}
          <Code>Runola.app</Code> into <Code>~/Applications</Code> on a Mac, or the app, <Code>runola-cli</Code> and a
          desktop entry into <Code>~/.local</Code> on Linux. <TextLink href="/install.sh">Read the script</TextLink>{' '}
          before you run it.
        </p>
      </section>

      <section aria-labelledby="archives" {...stylex.props(styles.section)}>
        <h2 id="archives" {...stylex.props(styles.heading)}>
          Or download it yourself
        </h2>
        {/* Both sentences share one cell, so the one a Windows or phone visitor gets after hydration moves nothing. */}
        <div {...stylex.props(styles.swap)}>
          <p {...stylex.props(styles.body, styles.swapItem, visitor === 'other' && styles.swapHidden)}>
            Under each download is its SHA-256. Compare it with the file you get before you open it, using{' '}
            <Code>shasum -a 256</Code> on a Mac or <Code>sha256sum</Code> on Linux.
          </p>
          <p {...stylex.props(styles.body, styles.swapItem, visitor !== 'other' && styles.swapHidden)}>
            Runola runs on Apple silicon Macs and x86_64 Linux, so the downloads here are for another computer.
          </p>
        </div>
        <Platforms release={release} visitor={visitor} />
        <p {...stylex.props(styles.body)}>
          The Mac download is a disk image, signed and notarised by Apple: open it and drag <Code>Runola.app</Code>{' '}
          onto Applications.
        </p>
      </section>

      <section aria-labelledby="first-run" {...stylex.props(styles.section)}>
        <h2 id="first-run" {...stylex.props(styles.heading)}>
          The first run
        </h2>
        <ul {...stylex.props(styles.list)}>
          <li>
            A short walkthrough asks where meetings should be kept (<Code>~/Documents/Runola</Code> unless you pick
            another folder), then where they should be transcribed. On this computer is the default: pick
            Parakeet, Cohere Transcribe 2 or the smaller Transcribe 2 Nano, and the model downloads with the first
            meeting. To use Soniox instead,
            paste its key. Settings → Transcription runs the walkthrough again.
          </li>
          <li>
            Then it asks who writes the notes. It looks for the apps of a ChatGPT, Claude, Cursor or Copilot plan
            (Codex, Claude Code, Cursor’s agent, Copilot CLI) and picks one you’re signed in to, with a model
            recommended for notes. Without one, it picks the OpenCode running on your computer, or LM Studio or
            Ollama. Or decide later in Settings → Notes, where any OpenAI-compatible endpoint works too.
          </li>
          <li>
            On a Mac, the first recording asks for the microphone and for system audio recording, and the first call
            Runola notices asks to send notifications. If system audio isn’t allowed, the recording says so and where
            to turn it on.
          </li>
          <li>
            Start and stop recordings from the window, the menu bar or tray, or a key bound to{' '}
            <Code>runola --toggle</Code>.
          </li>
          <li>
            Runola updates itself. When a new version has downloaded, Restart to update appears in the sidebar. It
            never restarts during a recording.
          </li>
          <li>
            To ask Claude Code, Codex or Cursor about your meetings, see{' '}
            <TextLink to="/assistants">Runola in your assistant</TextLink>.
          </li>
        </ul>
      </section>

      <section aria-labelledby="source" {...stylex.props(styles.section)}>
        <h2 id="source" {...stylex.props(styles.heading)}>
          Build it from source
        </h2>
        <p {...stylex.props(styles.body)}>
          You need Rust, CMake and a C++ compiler. Linux also needs the PipeWire and Opus development packages and
          clang.
        </p>
        <Command>{BUILD_COMMAND}</Command>
        <p {...stylex.props(styles.body)}>
          <TextLink alone href={REPO_URL}>
            Source on GitHub
          </TextLink>
        </p>
      </section>
    </>
  )
}
