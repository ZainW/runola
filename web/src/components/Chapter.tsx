import * as stylex from '@stylexjs/stylex'
import type { ReactNode } from 'react'
import { color, font, media } from '../tokens.stylex'

const styles = stylex.create({
  // A reading column with room for a margin note and a wider figure.
  chapter: {
    display: { default: 'block', [media.wide]: 'grid' },
    maxWidth: { default: 720, [media.wide]: 'none' },
    marginInline: 'auto',
    paddingInline: { default: 16, [media.wide]: 0 },
    paddingTop: 'clamp(88px, 12vw, 152px)',
  },
  margin: {
    gridTemplateColumns:
      '[full-start] minmax(16px, 1fr) [wide-start] minmax(0, 80px) [text-start] minmax(0, 640px) [text-end] minmax(0, 48px) [note-start] minmax(0, 232px) [note-end wide-end] minmax(16px, 1fr) [full-end]',
  },
  // The figure stands beside the text, the way the transcript stands beside the notes.
  beside: {
    gridTemplateColumns:
      '[full-start] minmax(16px, 1fr) [wide-start] minmax(0, 80px) [text-start] minmax(0, 494px) [text-end] minmax(32px, 48px) [figure-start] minmax(0, 378px) [figure-end wide-end] minmax(16px, 1fr) [full-end]',
    gridTemplateRows: 'auto auto 1fr',
  },
  head: { gridColumn: 'text' },
  kicker: {
    display: 'flex',
    alignItems: 'center',
    gap: 8,
    marginBottom: 14,
    color: color.text2,
    fontSize: 14,
  },
  // The app's recording dot.
  dot: { width: 7, height: 7, borderRadius: '50%', backgroundColor: color.accent, flexShrink: 0 },
  time: { color: color.text, fontFamily: font.mono, fontSize: 13, fontVariantNumeric: 'tabular-nums' },
  title: {
    fontFamily: font.serif,
    fontSize: 'clamp(28px, 3.6vw, 42px)',
    fontWeight: 400,
    lineHeight: 1.12,
    letterSpacing: '-0.015em',
    textWrap: 'balance',
  },
  prose: {
    gridColumn: 'text',
    display: 'grid',
    gap: '1em',
    marginTop: 22,
    fontFamily: font.serif,
    fontSize: { default: 18, [media.wide]: 19 },
    lineHeight: 1.65,
    textWrap: 'pretty',
  },
  note: {
    display: 'grid',
    gap: '0.8em',
    alignContent: 'start',
    marginTop: { default: 28, [media.wide]: 0 },
    paddingInlineStart: 16,
    borderInlineStartWidth: 2,
    borderInlineStartStyle: 'solid',
    borderInlineStartColor: color.accentSoft,
    color: color.text2,
    fontSize: 14,
    lineHeight: 1.55,
    textWrap: 'pretty',
  },
  noteMargin: { gridColumn: 'note', gridRow: '1 / span 2', alignSelf: 'start', marginTop: { default: 28, [media.wide]: 8 } },
  noteBeside: { gridColumn: 'text', alignSelf: 'start', marginTop: 28 },
  figure: { minWidth: 0, marginTop: 48 },
  figureWide: { gridColumn: 'wide' },
  figureText: { gridColumn: 'text' },
  figureBeside: {
    gridColumn: 'figure',
    gridRow: '1 / span 3',
    alignSelf: 'start',
    marginTop: { default: 40, [media.wide]: 0 },
  },
})

export function Chapter({
  id,
  time,
  label,
  title,
  children,
  note,
  figure,
  layout = 'wide',
}: {
  id: string
  /** A moment in the meeting the page follows, shown above the title. */
  time?: string
  label?: string
  title: string
  children: ReactNode
  note?: ReactNode
  figure?: ReactNode
  /** Where the figure goes: under the text and wider than it, under and as wide, or beside it. */
  layout?: 'wide' | 'text' | 'beside'
}) {
  const beside = layout === 'beside'
  return (
    <section id={id} aria-labelledby={`${id}-title`} {...stylex.props(styles.chapter, beside ? styles.beside : styles.margin)}>
      <div {...stylex.props(styles.head)}>
        {label && (
          <p {...stylex.props(styles.kicker)}>
            <span {...stylex.props(styles.dot)} />
            {time && <span {...stylex.props(styles.time)}>{time}</span>}
            {label}
          </p>
        )}
        <h2 id={`${id}-title`} {...stylex.props(styles.title)}>
          {title}
        </h2>
      </div>
      <div {...stylex.props(styles.prose)}>{children}</div>
      {note && <aside {...stylex.props(styles.note, beside ? styles.noteBeside : styles.noteMargin)}>{note}</aside>}
      {figure && (
        <div
          {...stylex.props(
            styles.figure,
            layout === 'wide' && styles.figureWide,
            layout === 'text' && styles.figureText,
            beside && styles.figureBeside,
          )}
        >
          {figure}
        </div>
      )}
    </section>
  )
}
