import * as stylex from '@stylexjs/stylex'
import { createFileRoute } from '@tanstack/react-router'
import type { ReactNode } from 'react'
import { ErrorChart, ModelPicker, WordTimings } from '../components/transcribe2'
import { TextLink } from '../components/ui'
import { REPO_URL, SITE_URL } from '../site'
import { softwareApplication } from '../structured-data'
import { color, font, media, radius } from '../tokens.stylex'

const TITLE = 'What’s new in Runola'
const ABOUT =
  'What changed in each version of Runola. 0.4.0 replaces Cohere Transcribe 03-2026 with Cohere Transcribe 2 and adds Transcribe 2 Nano.'

export const Route = createFileRoute('/whats-new')({
  head: () => ({
    meta: [
      { title: TITLE },
      { name: 'description', content: ABOUT },
      { property: 'og:title', content: TITLE },
      { property: 'og:description', content: ABOUT },
      { property: 'og:url', content: `${SITE_URL}/whats-new` },
      { name: 'twitter:title', content: TITLE },
      { name: 'twitter:description', content: ABOUT },
    ],
    links: [{ rel: 'canonical', href: `${SITE_URL}/whats-new` }],
    scripts: [softwareApplication()],
  }),
  component: WhatsNew,
})

const styles = stylex.create({
  page: {
    maxWidth: 1032,
    marginInline: 'auto',
    paddingInline: 16,
    paddingTop: 'clamp(48px, 9vw, 112px)',
  },
  // Text keeps a reading measure; figures take the page's full width.
  inset: { marginInlineStart: { default: 0, [media.wide]: 80 } },
  column: { maxWidth: 640 },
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
  release: { marginTop: 'clamp(64px, 9vw, 112px)' },
  kicker: { display: 'flex', alignItems: 'center', gap: 8, marginBottom: 14, color: color.text2, fontSize: 14 },
  // The app's recording dot, as on the home page.
  dot: { width: 7, height: 7, borderRadius: '50%', backgroundColor: color.accent, flexShrink: 0 },
  version: { color: color.text, fontFamily: font.mono, fontSize: 13, fontVariantNumeric: 'tabular-nums' },
  releaseTitle: {
    fontFamily: font.serif,
    fontSize: 'clamp(28px, 3.6vw, 42px)',
    fontWeight: 400,
    lineHeight: 1.12,
    letterSpacing: '-0.015em',
    textWrap: 'balance',
  },
  prose: {
    display: 'grid',
    gap: '1em',
    marginTop: 22,
    fontFamily: font.serif,
    fontSize: { default: 18, [media.wide]: 19 },
    lineHeight: 1.65,
    textWrap: 'pretty',
  },
  part: { marginTop: 'clamp(56px, 7vw, 80px)' },
  partTitle: {
    fontFamily: font.serif,
    fontSize: 'clamp(22px, 2.4vw, 27px)',
    fontWeight: 400,
    lineHeight: 1.25,
    letterSpacing: '-0.01em',
    textWrap: 'balance',
  },
  figure: { marginTop: 32 },
  steps: {
    display: 'grid',
    gap: 0,
    marginTop: 28,
    overflow: 'hidden',
    borderRadius: radius.window,
    boxShadow: `inset 0 0 0 1px ${color.line}`,
    counterReset: 'step',
  },
  step: {
    display: 'grid',
    gridTemplateColumns: '28px minmax(0, 1fr)',
    columnGap: 12,
    paddingInline: { default: 16, [media.roomy]: 20 },
    paddingBlock: 16,
    fontSize: 16,
    lineHeight: 1.55,
    textWrap: 'pretty',
    counterIncrement: 'step',
    '::before': {
      content: 'counter(step)',
      color: color.text2,
      fontFamily: font.mono,
      fontSize: 13,
      lineHeight: '25px',
    },
  },
  stepRuled: { borderTopWidth: 1, borderTopStyle: 'solid', borderTopColor: color.line },
  stepNote: { display: 'block', color: color.text2, fontSize: 14 },
  also: {
    display: 'grid',
    gap: 10,
    marginTop: 16,
    paddingInlineStart: 20,
    listStyleType: 'disc',
    color: color.text2,
    fontSize: 16,
    lineHeight: 1.6,
  },
  earlier: { color: color.text2, fontSize: 16, lineHeight: 1.6, marginTop: 16 },
})

function Release({
  version,
  date,
  title,
  children,
}: {
  version: string
  date: string
  title: string
  children: ReactNode
}) {
  const id = `v${version}`
  return (
    <article id={id} aria-labelledby={`${id}-title`} {...stylex.props(styles.release)}>
      <div {...stylex.props(styles.inset, styles.column)}>
        <p {...stylex.props(styles.kicker)}>
          <span {...stylex.props(styles.dot)} />
          <span {...stylex.props(styles.version)}>{version}</span>
          {date}
        </p>
        <h2 id={`${id}-title`} {...stylex.props(styles.releaseTitle)}>
          {title}
        </h2>
      </div>
      {children}
    </article>
  )
}

function Part({ title, id, children, figure }: { title: string; id: string; children: ReactNode; figure?: ReactNode }) {
  return (
    <section aria-labelledby={id} {...stylex.props(styles.part)}>
      <div {...stylex.props(styles.inset, styles.column)}>
        <h3 id={id} {...stylex.props(styles.partTitle)}>
          {title}
        </h3>
        <div {...stylex.props(styles.prose)}>{children}</div>
      </div>
      {figure && <div {...stylex.props(styles.figure)}>{figure}</div>}
    </section>
  )
}

function WhatsNew() {
  return (
    <main id="main" {...stylex.props(styles.page)}>
      <div {...stylex.props(styles.inset, styles.column)}>
        <h1 {...stylex.props(styles.title)}>What’s new</h1>
        <p {...stylex.props(styles.lede)}>
          What changed in each version of Runola, newest first. Every fix is listed in the{' '}
          <TextLink href={`${REPO_URL}/releases`}>release notes on GitHub</TextLink>.
        </p>
      </div>

      <Release version="0.4.0" date="December 2026" title="Cohere Transcribe 2, and a smaller Nano">
        <div {...stylex.props(styles.inset, styles.column)}>
          <div {...stylex.props(styles.prose)}>
            <p>
              Cohere released Transcribe 2 on 7 December, under the Apache 2.0 licence. Runola 0.4.0 runs it in place
              of Cohere Transcribe 03-2026, and adds its small sibling, Transcribe 2 Nano.
            </p>
            <p>
              Both run on your computer, so no audio is uploaded. Only Soniox, if you choose it, is sent a
              recording. Whichever model writes your notes reads your notes and the transcript, never the audio.
            </p>
          </div>
        </div>

        <Part id="models" title="Three models to choose from" figure={<ModelPicker />}>
          <p>
            Settings → Transcription now offers three models for the words. Parakeet is still the default. Pick
            Transcribe 2 when the transcript has to be right, or Nano when you want it fast and the download small.
          </p>
        </Part>

        <Part id="accuracy" title="A third fewer mistakes" figure={<ErrorChart />}>
          <p>
            Across its 14 languages, Transcribe 2 averages a 4.31% error rate, where 03-2026 averaged 6.71%: 36%
            fewer mistakes. It does better in every one of the 14. Nano, at about a quarter of the download, lands
            in between at 5.67%. Errors are counted by word, and by character for Chinese, Japanese and Korean.
          </p>
        </Part>

        <Part id="words" title="Every word lands with the right speaker" figure={<WordTimings />}>
          <p>
            Both Cohere models now give the time of every word. Runola uses it to put each word with whoever was
            speaking at that moment, so a quick question in the middle of someone else’s turn ends up under the
            person who asked it. Until now, Cohere’s text was placed one speaker turn at a time.
          </p>
        </Part>

        <Part id="language" title="It works out the language">
          <p>
            03-2026 had to be told what language a meeting was in. Transcribe 2 and Nano work it out for themselves,
            and Detect automatically is the new default. You can still pick one of the 14: English, Arabic, Chinese,
            Dutch, French, German, Greek, Italian, Japanese, Korean, Polish, Portuguese, Spanish or Vietnamese.
          </p>
        </Part>

        <section aria-labelledby="removed" {...stylex.props(styles.part)}>
          <div {...stylex.props(styles.inset, styles.column)}>
            <h3 id="removed" {...stylex.props(styles.partTitle)}>
              03-2026 is removed
            </h3>
            <div {...stylex.props(styles.prose)}>
              <p>If you had picked Cohere Transcribe, you don’t need to do anything.</p>
            </div>
            <ol {...stylex.props(styles.steps)}>
              <li {...stylex.props(styles.step)}>
                <span>Runola moves you to Transcribe 2 when it updates.</span>
              </li>
              <li {...stylex.props(styles.step, styles.stepRuled)}>
                <span>
                  Transcribe 2 downloads with your next meeting, or straight away from Settings → Transcription.
                  <span {...stylex.props(styles.stepNote)}>About 2.5 GB, once.</span>
                </span>
              </li>
              <li {...stylex.props(styles.step, styles.stepRuled)}>
                <span>
                  The next time you open Settings, the 03-2026 model is deleted, and Settings says how much space came
                  back.
                  <span {...stylex.props(styles.stepNote)}>The old file is 2.4 GB.</span>
                </span>
              </li>
            </ol>
          </div>
        </section>

        <section aria-labelledby="also" {...stylex.props(styles.part)}>
          <div {...stylex.props(styles.inset, styles.column)}>
            <h3 id="also" {...stylex.props(styles.partTitle)}>
              Also in 0.4.0
            </h3>
            <ul {...stylex.props(styles.also)}>
              <li>Parakeet still makes the rough transcript you can show during a call.</li>
              <li>After the update, Runola shows what’s new once, in a sheet you close.</li>
            </ul>
          </div>
        </section>
      </Release>

      <section aria-labelledby="earlier" {...stylex.props(styles.release)}>
        <div {...stylex.props(styles.inset, styles.column)}>
          <h2 id="earlier" {...stylex.props(styles.releaseTitle)}>
            Earlier versions
          </h2>
          <p {...stylex.props(styles.earlier)}>
            Versions 0.1.0 to 0.3.1 came out in November 2026. What changed in each is in its{' '}
            <TextLink href={`${REPO_URL}/releases`}>release notes on GitHub</TextLink>.
          </p>
        </div>
      </section>
    </main>
  )
}
