import * as stylex from '@stylexjs/stylex'
import { Fragment, type KeyboardEvent, useState } from 'react'
import { chart as mark, color, font, media, radius, shadow } from '../tokens.stylex'
import { a11y } from './ui'

// The figures for Runola 0.4.0, which swapped Cohere Transcribe 03-2026 for Cohere Transcribe 2 and added
// Transcribe 2 Nano. Every number is from the transcribe.cpp maintainers' runs: Q8_0 models, the FLEURS test set,
// speed on an AMD Ryzen 4750U laptop processor.

const styles = stylex.create({
  card: {
    overflow: 'hidden',
    borderRadius: radius.window,
    backgroundColor: color.paper,
    boxShadow: shadow.raised,
  },
  caption: {
    maxWidth: 640,
    marginTop: 14,
    color: color.text2,
    fontSize: 14,
    lineHeight: 1.5,
    textWrap: 'pretty',
  },

  // The model picker.
  pickerHead: {
    display: { default: 'none', [media.roomy]: 'grid' },
    gridTemplateColumns: 'minmax(0, 1.35fr) minmax(0, 1fr) minmax(0, 1fr) minmax(0, 0.85fr)',
    columnGap: 28,
    paddingInline: 24,
    paddingTop: 16,
    paddingBottom: 10,
    color: color.text2,
    fontSize: 13,
    fontWeight: 500,
  },
  model: {
    display: 'grid',
    gridTemplateColumns: { default: 'minmax(0, 1fr)', [media.roomy]: 'minmax(0, 1.35fr) minmax(0, 1fr) minmax(0, 1fr) minmax(0, 0.85fr)' },
    alignItems: 'start',
    columnGap: 28,
    rowGap: 14,
    paddingInline: { default: 18, [media.roomy]: 24 },
    paddingBlock: { default: 18, [media.roomy]: 20 },
    borderTopWidth: 1,
    borderTopStyle: 'solid',
    borderTopColor: color.line,
  },
  modelFirst: { borderTopWidth: { default: 0, [media.roomy]: 1 } },
  nameLine: { display: 'flex', flexWrap: 'wrap', alignItems: 'baseline', columnGap: 8, rowGap: 4 },
  name: { margin: 0, fontSize: 16, fontWeight: 600, lineHeight: 1.35 },
  tag: {
    paddingInline: 7,
    paddingBlock: 1,
    borderRadius: 999,
    color: color.text2,
    boxShadow: `inset 0 0 0 1px ${color.lineStrong}`,
    fontSize: 12,
    fontWeight: 500,
    lineHeight: 1.5,
    whiteSpace: 'nowrap',
  },
  // The darker clay step: plain clay on its own tint is short of 4.5:1 at this size.
  tagNew: { color: color.accentFillHover, backgroundColor: color.accentSoft, boxShadow: 'none' },
  about: { marginTop: 4, color: color.text2, fontSize: 14, lineHeight: 1.45, textWrap: 'pretty' },
  measure: { display: 'grid', gap: 7 },
  measureTop: { display: 'flex', alignItems: 'baseline', justifyContent: 'space-between', gap: 12 },
  measureLabel: { color: color.text2, fontSize: 13 },
  // On a wide screen the column heads say it once.
  measureLabelWide: {
    position: { default: null, [media.roomy]: 'absolute' },
    width: { default: null, [media.roomy]: 1 },
    height: { default: null, [media.roomy]: 1 },
    overflow: { default: null, [media.roomy]: 'hidden' },
    clipPath: { default: null, [media.roomy]: 'inset(50%)' },
    whiteSpace: { default: null, [media.roomy]: 'nowrap' },
  },
  figure: { fontSize: 15, fontWeight: 600, fontVariantNumeric: 'tabular-nums', whiteSpace: 'nowrap' },
  figureNote: { color: color.text2, fontSize: 13, fontWeight: 400 },
  track: { height: 6, borderRadius: 999, backgroundColor: color.line, overflow: 'hidden' },
  fill: { height: '100%', borderRadius: 999, backgroundColor: color.text2 },
  fillWidth: (share: string) => ({ width: share }),
  languages: { fontSize: 15, lineHeight: 1.4 },
  languagesNote: { display: 'block', color: color.text2, fontSize: 13 },

  // The error chart.
  chartBody: { paddingInline: { default: 16, [media.roomy]: 24 }, paddingBlock: { default: 18, [media.roomy]: 22 } },
  chartTitle: { fontSize: 15, fontWeight: 600, lineHeight: 1.4, textWrap: 'balance' },
  readoutTitle: { marginTop: 14, color: color.text2, fontSize: 13, fontWeight: 500, lineHeight: 1.5, whiteSpace: 'nowrap' },
  readout: {
    display: 'flex',
    flexWrap: 'wrap',
    columnGap: { default: 20, [media.roomy]: 36 },
    rowGap: 10,
    marginTop: { default: 14, [media.roomy]: 8 },
  },
  // Below 700px every row prints its own numbers, so the readout shrinks to a key. Its title and
  // values stay for screen readers.
  roomyOnly: {
    position: { default: 'absolute', [media.roomy]: 'static' },
    width: { default: 1, [media.roomy]: 'auto' },
    height: { default: 1, [media.roomy]: 'auto' },
    overflow: { default: 'hidden', [media.roomy]: 'visible' },
    clipPath: { default: 'inset(50%)', [media.roomy]: 'none' },
  },
  stat: { display: 'grid', gap: 2 },
  statName: { display: 'flex', alignItems: 'center', gap: 7, color: color.text2, fontSize: 13, whiteSpace: 'nowrap' },
  // Room for 13.60%, so hovering a row never moves its neighbours.
  statValue: {
    minWidth: '4.3em',
    fontSize: { default: 22, [media.roomy]: 26 },
    fontWeight: 600,
    lineHeight: 1.2,
    letterSpacing: '-0.01em',
    fontVariantNumeric: 'tabular-nums',
  },
  // The column heads over the numbers each row prints below 700px.
  numbersHead: {
    display: { default: 'grid', [media.roomy]: 'none' },
    gridTemplateColumns: 'minmax(0, 1fr) repeat(3, 46px)',
    justifyItems: 'end',
    marginTop: 18,
    paddingBottom: 2,
    color: color.text2,
    fontSize: 12,
  },
  numbersHeadLabel: { justifySelf: 'start' },
  headDot: { display: 'flex', alignItems: 'center', height: 14 },
  plot: { marginTop: { default: 4, [media.roomy]: 22 }, paddingInlineEnd: { default: 0, [media.roomy]: 14 } },
  // Below 700px a row is its name and three numbers, with the lane full width underneath.
  row: {
    display: 'grid',
    gridTemplateColumns: { default: 'minmax(0, 1fr) repeat(3, 46px)', [media.roomy]: '132px minmax(0, 1fr)' },
    gridTemplateAreas: { default: '"label now nano old" "lane lane lane lane"', [media.roomy]: '"label lane"' },
    alignItems: 'center',
    rowGap: 2,
    height: { default: 'auto', [media.roomy]: { default: 30, [media.coarse]: 44 } },
    paddingBlock: { default: 6, [media.roomy]: 0 },
    marginInline: -8,
    paddingInline: 8,
    borderRadius: 6,
    backgroundColor: { default: null, ':hover': { default: null, [media.hover]: color.hover } },
    cursor: 'default',
    outlineOffset: 0,
  },
  rowActive: { backgroundColor: color.hover },
  rowAverage: { height: { default: 'auto', [media.roomy]: { default: 36, [media.coarse]: 44 } }, marginBottom: 8 },
  rowLabel: {
    gridArea: 'label',
    color: color.text2,
    fontSize: 14,
    whiteSpace: 'nowrap',
    overflow: 'hidden',
    textOverflow: 'ellipsis',
  },
  rowLabelAverage: { color: color.text, fontWeight: 600 },
  num: {
    display: { default: 'block', [media.roomy]: 'none' },
    justifySelf: 'end',
    fontSize: 13,
    lineHeight: 1.4,
    fontVariantNumeric: 'tabular-nums',
  },
  numNow: { gridArea: 'now', color: color.text, fontWeight: 600 },
  numNano: { gridArea: 'nano', color: color.text },
  numOld: { gridArea: 'old', color: color.text2 },
  // Gridlines every 2 points on a wide screen, every 4 on a phone.
  lane: {
    gridArea: 'lane',
    position: 'relative',
    height: { default: 16, [media.roomy]: '100%' },
    backgroundImage: `linear-gradient(to right, ${color.line} 1px, transparent 1px)`,
    backgroundSize: { default: '25% 100%', [media.roomy]: '12.5% 100%' },
    boxShadow: `inset -1px 0 0 ${color.line}`,
  },
  span: { position: 'absolute', top: 'calc(50% - 1px)', height: 2, backgroundColor: color.lineStrong },
  spanAt: (left: string, width: string) => ({ left, width }),
  dot: {
    position: 'absolute',
    top: '50%',
    width: 10,
    height: 10,
    borderRadius: '50%',
    translate: '-50% -50%',
  },
  dotAt: (left: string) => ({ left }),
  // A ring the colour of the card keeps a dot clear of the one it overlaps.
  dotNano: { backgroundColor: mark.nano, boxShadow: `0 0 0 2px ${color.paper}` },
  dotNew: { backgroundColor: color.accent, boxShadow: `0 0 0 2px ${color.paper}` },
  dotOld: { borderWidth: 2, borderStyle: 'solid', borderColor: mark.old, backgroundColor: color.paper },
  key: { position: 'relative', top: 'auto', flexShrink: 0, translate: 'none' },
  axis: {
    display: 'grid',
    gridTemplateColumns: { default: '0 minmax(0, 1fr)', [media.roomy]: '132px minmax(0, 1fr)' },
    height: 24,
  },
  ticks: { position: 'relative' },
  tick: {
    position: 'absolute',
    top: 6,
    translate: '-50% 0',
    color: color.text2,
    fontSize: 12,
    fontVariantNumeric: 'tabular-nums',
  },
  tickWideOnly: { display: { default: 'none', [media.roomy]: 'block' } },
  // Below 700px the lane runs from padding to padding, so the end ticks sit inside it instead of straddling it.
  tickStart: { translate: { default: '0 0', [media.roomy]: '-50% 0' } },
  tickEnd: { translate: { default: '-100% 0', [media.roomy]: '-50% 0' } },
  tickAt: (left: string) => ({ left }),
  footnote: { marginTop: 14, color: color.text2, fontSize: 13, lineHeight: 1.5 },
  numbers: {
    borderTopWidth: 1,
    borderTopStyle: 'solid',
    borderTopColor: color.line,
  },
  numbersToggle: {
    display: 'flex',
    alignItems: 'center',
    gap: 8,
    minHeight: 44,
    paddingInline: { default: 16, [media.roomy]: 24 },
    backgroundColor: { default: null, ':active': color.hover },
    color: color.text2,
    fontSize: 14,
    cursor: 'pointer',
    listStyleType: 'none',
    userSelect: 'none',
    '::-webkit-details-marker': { display: 'none' },
  },
  tableScroll: { overflowX: 'auto' },
  table: {
    width: '100%',
    borderCollapse: 'collapse',
    fontSize: { default: 13, [media.roomy]: 14 },
    fontVariantNumeric: 'tabular-nums',
  },
  th: {
    paddingInline: { default: 4, [media.roomy]: 24 },
    paddingBlock: 8,
    color: color.text2,
    fontWeight: 500,
    textAlign: 'end',
    whiteSpace: 'normal',
    verticalAlign: 'bottom',
    lineHeight: 1.3,
    borderTopWidth: 1,
    borderTopStyle: 'solid',
    borderTopColor: color.line,
  },
  td: {
    paddingInline: { default: 4, [media.roomy]: 24 },
    paddingBlock: 7,
    textAlign: 'end',
    borderTopWidth: 1,
    borderTopStyle: 'solid',
    borderTopColor: color.line,
  },
  start: { textAlign: 'start', fontWeight: 400, paddingInlineStart: { default: 12, [media.roomy]: 24 } },
  end: { paddingInlineEnd: { default: 12, [media.roomy]: 24 } },

  // Words and speakers.
  timing: { paddingInline: { default: 16, [media.roomy]: 24 }, paddingTop: 22, paddingBottom: 20 },
  timingTail: { paddingTop: 0 },
  lanes: { position: 'relative', height: 22 },
  turn: { position: 'absolute', top: 0, height: '100%', borderTopWidth: 2, borderTopStyle: 'solid' },
  turnAt: (left: string, width: string) => ({ left, width }),
  turnPriya: { borderTopColor: color.accent },
  turnTom: { borderTopColor: mark.nano },
  turnName: { display: 'block', paddingTop: 3, color: color.text2, fontSize: 12, fontWeight: 500, lineHeight: 1.3 },
  wave: { display: 'block', width: '100%', height: 48, marginTop: 4 },
  bar: { fill: color.text3 },
  barPriya: { fill: color.accent },
  barTom: { fill: mark.nano },
  words: { position: 'relative', height: { default: 58, [media.roomy]: 36 } },
  word: { position: 'absolute', top: 0, display: 'grid', justifyItems: 'start' },
  wordAt: (left: string) => ({ left }),
  stem: { width: 1, height: 8 },
  // On a phone every other word drops a line, so neighbours never overlap.
  stemLow: { height: { default: 30, [media.roomy]: 8 } },
  stemPriya: { backgroundColor: color.accent },
  stemTom: { backgroundColor: mark.nano },
  wordText: { marginTop: 2, fontSize: 13, lineHeight: 1.2, whiteSpace: 'nowrap' },
  seconds: { position: 'relative', height: 18, marginTop: 6 },
  second: { position: 'absolute', top: 0, color: color.text2, fontFamily: font.mono, fontSize: 11, translate: '-50% 0' },
  secondAt: (left: string) => ({ left }),
  lines: {
    display: 'grid',
    gridTemplateColumns: 'auto auto minmax(0, 1fr)',
    columnGap: 14,
    rowGap: 6,
    alignItems: 'baseline',
    marginTop: 16,
    paddingTop: 16,
    borderTopWidth: 1,
    borderTopStyle: 'solid',
    borderTopColor: color.line,
  },
  lineTime: { color: color.text2, fontFamily: font.mono, fontSize: 12, fontVariantNumeric: 'tabular-nums' },
  lineWho: { display: 'flex', alignItems: 'center', gap: 6, color: color.text2, fontSize: 14, fontWeight: 500 },
  lineSwatch: { width: 8, height: 8, borderRadius: 2, flexShrink: 0 },
  swatchPriya: { backgroundColor: color.accent },
  swatchTom: { backgroundColor: mark.nano },
  lineText: { fontFamily: font.serif, fontSize: 17, lineHeight: 1.45 },
})

const percent = (share: number) => `${(share * 100).toFixed(3)}%`

type Model = {
  name: string
  tag: string
  fresh: boolean
  about: string
  downloadMb: number
  download: string
  speed: number
  languages: string
  finds: string
}

const MODELS: readonly Model[] = [
  {
    name: 'Parakeet TDT 0.6b v3',
    tag: 'The default',
    fresh: false,
    about: 'Also makes the rough transcript you can show during a call.',
    downloadMb: 880,
    download: '880 MB',
    speed: 13.7,
    languages: '25 European',
    finds: 'Finds the language itself',
  },
  {
    name: 'Cohere Transcribe 2',
    tag: 'New',
    fresh: true,
    about: 'The fewest mistakes of the three. Replaces 03-2026.',
    downloadMb: 2500,
    download: '2.5 GB',
    speed: 5.1,
    languages: '14',
    finds: 'Finds it, or you pick',
  },
  {
    name: 'Cohere Transcribe 2 Nano',
    tag: 'New',
    fresh: true,
    about: 'A quarter of the size, and the fastest.',
    downloadMb: 670,
    download: '670 MB',
    speed: 18.9,
    languages: '14',
    finds: 'Finds it, or you pick',
  },
]

const LARGEST_MB = 2500
const FASTEST = 18.9

function Measure({ label, value, note, share }: { label: string; value: string; note?: string; share: number }) {
  return (
    <div {...stylex.props(styles.measure)}>
      <div {...stylex.props(styles.measureTop)}>
        <span {...stylex.props(styles.measureLabel, styles.measureLabelWide)}>{label}</span>
        <span {...stylex.props(styles.figure)}>
          {value}
          {note && <span {...stylex.props(styles.figureNote)}> {note}</span>}
        </span>
      </div>
      <div {...stylex.props(styles.track)} aria-hidden="true">
        <div {...stylex.props(styles.fill, styles.fillWidth(percent(share)))} />
      </div>
    </div>
  )
}

/** The three models Settings → Transcription offers for the words, side by side. */
export function ModelPicker() {
  return (
    <figure>
      <div {...stylex.props(styles.card)} data-export="models">
        <div {...stylex.props(styles.pickerHead)} aria-hidden="true">
          <span>Model</span>
          <span>Download</span>
          <span>Speed</span>
          <span>Languages</span>
        </div>
        {MODELS.map((model, index) => (
          <div key={model.name} {...stylex.props(styles.model, index === 0 && styles.modelFirst)}>
            <div>
              <div {...stylex.props(styles.nameLine)}>
                <h4 {...stylex.props(styles.name)}>{model.name}</h4>
                <span {...stylex.props(styles.tag, model.fresh && styles.tagNew)}>{model.tag}</span>
              </div>
              <p {...stylex.props(styles.about)}>{model.about}</p>
            </div>
            <Measure label="Download" value={model.download} share={model.downloadMb / LARGEST_MB} />
            <Measure
              label="Speed"
              value={`${model.speed}×`}
              note="real time"
              share={model.speed / FASTEST}
            />
            <p {...stylex.props(styles.languages)}>
              {model.languages} languages
              <span {...stylex.props(styles.languagesNote)}>{model.finds}</span>
            </p>
          </div>
        ))}
      </div>
      <figcaption {...stylex.props(styles.caption)}>
        Speed is the model alone on an AMD Ryzen 4750U laptop processor: at 5.1×, an hour of audio takes about 12
        minutes; at 18.9×, about 3. Each download includes the 139 MB model that tells the voices apart.
      </figcaption>
    </figure>
  )
}

type Language = { name: string; byCharacter?: boolean; old: number; now: number; nano: number }

// Word error rate on FLEURS, in percent; character error rate for Chinese, Japanese and Korean.
// Sorted by Transcribe 2, fewest mistakes first.
const LANGUAGES: readonly Language[] = [
  { name: 'Italian', old: 3.24, now: 1.99, nano: 2.25 },
  { name: 'Spanish', old: 3.97, now: 2.92, nano: 3.31 },
  { name: 'Japanese', byCharacter: true, old: 5.13, now: 3.14, nano: 4.57 },
  { name: 'English', old: 5.08, now: 3.27, nano: 4.05 },
  { name: 'German', old: 5.06, now: 3.31, nano: 4.4 },
  { name: 'Portuguese', old: 5.18, now: 3.54, nano: 4.16 },
  { name: 'French', old: 5.23, now: 3.68, nano: 4.86 },
  { name: 'Polish', old: 6.15, now: 3.72, nano: 6.34 },
  { name: 'Korean', byCharacter: true, old: 6.57, now: 4.05, nano: 4.77 },
  { name: 'Vietnamese', old: 7.39, now: 4.15, nano: 6.71 },
  { name: 'Dutch', old: 7.16, now: 4.48, nano: 5.38 },
  { name: 'Greek', old: 8.96, now: 5.32, nano: 8.07 },
  { name: 'Chinese', byCharacter: true, old: 11.18, now: 7.63, nano: 10.04 },
  { name: 'Arabic', old: 13.6, now: 9.19, nano: 10.42 },
]

const AVERAGE: Language = { name: 'Average', old: 6.71, now: 4.31, nano: 5.67 }

// The x axis runs from 0 to 16 percent.
const DOMAIN = 16
const at = (value: number) => percent(value / DOMAIN)
const shown = (value: number) => `${value.toFixed(2)}%`
const bare = (value: number) => value.toFixed(2)

function describe(language: Language) {
  return `${language.name}: Transcribe 2 ${shown(language.now)}, Nano ${shown(language.nano)}, 03-2026 ${shown(language.old)}`
}

function Row({
  language,
  average = false,
  active,
  current,
  onHover,
  onFocusRow,
}: {
  language: Language
  average?: boolean
  active: boolean
  current: boolean
  onHover: (language: Language | null) => void
  onFocusRow: (language: Language | null) => void
}) {
  const low = Math.min(language.old, language.now, language.nano)
  const high = Math.max(language.old, language.now, language.nano)
  return (
    // Focusable so a keyboard or a tap reads a row's numbers into the readout, the way hovering
    // does. One row at a time takes Tab; the arrow keys move between them.
    <li
      tabIndex={current ? 0 : -1}
      data-row
      aria-label={describe(language)}
      // A finger lifting fires pointerleave at once; on touch the row's focus drives the readout instead.
      onPointerEnter={(event) => event.pointerType === 'mouse' && onHover(language)}
      onPointerLeave={(event) => event.pointerType === 'mouse' && onHover(null)}
      onFocus={() => onFocusRow(language)}
      onBlur={() => onFocusRow(null)}
      {...stylex.props(styles.row, average && styles.rowAverage, active && styles.rowActive)}
    >
      <span {...stylex.props(styles.rowLabel, average && styles.rowLabelAverage)} aria-hidden="true">
        {language.name}
        {language.byCharacter && '*'}
      </span>
      <span aria-hidden="true" {...stylex.props(styles.num, styles.numNow)}>
        {bare(language.now)}
      </span>
      <span aria-hidden="true" {...stylex.props(styles.num, styles.numNano)}>
        {bare(language.nano)}
      </span>
      <span aria-hidden="true" {...stylex.props(styles.num, styles.numOld)}>
        {bare(language.old)}
      </span>
      <span {...stylex.props(styles.lane)} aria-hidden="true">
        <span {...stylex.props(styles.span, styles.spanAt(at(low), at(high - low)))} />
        <span {...stylex.props(styles.dot, styles.dotOld, styles.dotAt(at(language.old)))} />
        <span {...stylex.props(styles.dot, styles.dotNano, styles.dotAt(at(language.nano)))} />
        <span {...stylex.props(styles.dot, styles.dotNew, styles.dotAt(at(language.now)))} />
      </span>
    </li>
  )
}

const TICKS = [0, 2, 4, 6, 8, 10, 12, 14, 16]

/** Errors per language for the removed model, Transcribe 2 and Nano, with the average on top. */
export function ErrorChart() {
  const [hovered, setHovered] = useState<Language | null>(null)
  const [focused, setFocused] = useState<Language | null>(null)
  const [current, setCurrent] = useState(0)
  const shownRow = hovered ?? focused
  const shownLanguage = shownRow ?? AVERAGE
  const rows = [AVERAGE, ...LANGUAGES]
  // The list is one Tab stop: up and down, Home and End move through the rows.
  const onKeyDown = (event: KeyboardEvent<HTMLUListElement>) => {
    const next = {
      ArrowDown: Math.min(current + 1, rows.length - 1),
      ArrowUp: Math.max(current - 1, 0),
      Home: 0,
      End: rows.length - 1,
    }[event.key]
    if (next === undefined) return
    event.preventDefault()
    setHovered(null)
    setCurrent(next)
    event.currentTarget.querySelectorAll<HTMLElement>('[data-row]')[next]?.focus()
  }
  return (
    <figure>
      <div {...stylex.props(styles.card)} data-export="errors">
        <div {...stylex.props(styles.chartBody)}>
          <p {...stylex.props(styles.chartTitle)}>Error rate, lower is better</p>
          <p {...stylex.props(styles.readoutTitle, styles.roomyOnly)}>
            {shownRow
              ? `${shownRow.name}${shownRow.byCharacter ? ', by character' : ''}`
              : 'Average of the 14 languages'}
          </p>
          <dl {...stylex.props(styles.readout)}>
            <div {...stylex.props(styles.stat)}>
              <dt {...stylex.props(styles.statName)}>
                <span {...stylex.props(styles.dot, styles.key, styles.dotNew)} />
                Transcribe 2
              </dt>
              <dd {...stylex.props(styles.statValue, styles.roomyOnly)}>{shown(shownLanguage.now)}</dd>
            </div>
            <div {...stylex.props(styles.stat)}>
              <dt {...stylex.props(styles.statName)}>
                <span {...stylex.props(styles.dot, styles.key, styles.dotNano)} />
                Nano
              </dt>
              <dd {...stylex.props(styles.statValue, styles.roomyOnly)}>{shown(shownLanguage.nano)}</dd>
            </div>
            <div {...stylex.props(styles.stat)}>
              <dt {...stylex.props(styles.statName)}>
                <span {...stylex.props(styles.dot, styles.key, styles.dotOld)} />
                03-2026, removed
              </dt>
              <dd {...stylex.props(styles.statValue, styles.roomyOnly)}>{shown(shownLanguage.old)}</dd>
            </div>
          </dl>

          <div aria-hidden="true" {...stylex.props(styles.numbersHead)}>
            <span {...stylex.props(styles.numbersHeadLabel)}>% errors</span>
            {[styles.dotNew, styles.dotNano, styles.dotOld].map((dot, index) => (
              <span key={index} {...stylex.props(styles.headDot)}>
                <span {...stylex.props(styles.dot, styles.key, dot)} />
              </span>
            ))}
          </div>

          <ul {...stylex.props(styles.plot)} aria-label="Error rate by language" onKeyDown={onKeyDown}>
            {rows.map((language, index) => (
              <Row
                key={language.name}
                language={language}
                average={index === 0}
                active={shownRow === language}
                current={index === current}
                onHover={setHovered}
                onFocusRow={(focused) => {
                  if (focused) setCurrent(index)
                  setFocused(focused)
                }}
              />
            ))}
            <li {...stylex.props(styles.axis)} aria-hidden="true">
              <span />
              <span {...stylex.props(styles.ticks)}>
                {TICKS.map((tick) => (
                  <span
                    key={tick}
                    {...stylex.props(
                      styles.tick,
                      tick % 4 === 0 ? null : styles.tickWideOnly,
                      tick === 0 && styles.tickStart,
                      tick === DOMAIN && styles.tickEnd,
                      styles.tickAt(at(tick)),
                    )}
                  >
                    {tick}%
                  </span>
                ))}
              </span>
            </li>
          </ul>
          <p {...stylex.props(styles.footnote)}>
            *Counted by character, not by word. FLEURS test set, models quantised to Q8_0.
          </p>
        </div>
        <details {...stylex.props(styles.numbers)}>
          <summary {...stylex.props(styles.numbersToggle)}>
            <span data-open-mark aria-hidden="true">
              +
            </span>
            Every number as a table
          </summary>
          <div {...stylex.props(styles.tableScroll)}>
            <table {...stylex.props(styles.table)}>
              <caption {...stylex.props(a11y.srOnly)}>Error rate by language on FLEURS, lower is better</caption>
              <thead>
                <tr>
                  <th scope="col" {...stylex.props(styles.th, styles.start)}>
                    Language
                  </th>
                  <th scope="col" {...stylex.props(styles.th)}>
                    Transcribe 2
                  </th>
                  <th scope="col" {...stylex.props(styles.th)}>
                    Nano
                  </th>
                  <th scope="col" {...stylex.props(styles.th, styles.end)}>
                    03-2026
                  </th>
                </tr>
              </thead>
              <tbody>
                {[AVERAGE, ...LANGUAGES].map((language) => (
                  <tr key={language.name}>
                    <th scope="row" {...stylex.props(styles.td, styles.start)}>
                      {language.name}
                      {language.byCharacter && '*'}
                    </th>
                    <td {...stylex.props(styles.td)}>{shown(language.now)}</td>
                    <td {...stylex.props(styles.td)}>{shown(language.nano)}</td>
                    <td {...stylex.props(styles.td, styles.end)}>{shown(language.old)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </details>
      </div>
      <figcaption {...stylex.props(styles.caption)}>
        FLEURS is a set of sentences read aloud in many languages. All three models were measured by the
        transcribe.cpp maintainers with the same setup.
      </figcaption>
    </figure>
  )
}

type Speaker = 'Priya' | 'Tom'

// Six seconds of a call. Tom asks a question in the gap between two of Priya's sentences.
const SECONDS = 6
const TURNS: readonly { who: Speaker; from: number; to: number }[] = [
  { who: 'Priya', from: 0.2, to: 2.75 },
  { who: 'Tom', from: 2.95, to: 4.45 },
  { who: 'Priya', from: 4.75, to: 5.8 },
]
const WORDS: readonly { text: string; at: number; who: Speaker }[] = [
  { text: 'We', at: 0.3, who: 'Priya' },
  { text: 'start', at: 0.85, who: 'Priya' },
  { text: 'Thursday.', at: 1.5, who: 'Priya' },
  { text: 'Which', at: 3.05, who: 'Tom' },
  { text: 'Thursday?', at: 3.55, who: 'Tom' },
  { text: 'This', at: 4.85, who: 'Priya' },
  { text: 'one.', at: 5.3, who: 'Priya' },
]
const LINES: readonly { time: string; who: Speaker; text: string }[] = [
  { time: '0:00', who: 'Priya', text: 'We start Thursday.' },
  { time: '0:03', who: 'Tom', text: 'Which Thursday?' },
  { time: '0:04', who: 'Priya', text: 'This one.' },
]

// A waveform that is the same on every render: loud while someone talks, near flat in the gaps.
const BARS = 150
const WAVE = Array.from({ length: BARS }, (_, index) => {
  const time = ((index + 0.5) / BARS) * SECONDS
  const turn = TURNS.find((t) => time >= t.from && time <= t.to)
  if (!turn) return { height: 1.5, who: null }
  const swell = Math.abs(Math.sin(index * 0.9) * 0.6 + Math.sin(index * 0.23) * 0.4)
  return { height: 6 + 30 * swell, who: turn.who }
})

const share = (seconds: number) => percent(seconds / SECONDS)

/** A few seconds of a call: each word's time, the voice heard then, and the transcript lines that come out. */
export function WordTimings() {
  return (
    <figure>
      <div {...stylex.props(styles.card)}>
        <div
          role="img"
          aria-label="Six seconds of a call. Priya says “We start Thursday”, Tom asks “Which Thursday?”, Priya answers “This one”. Each word is marked at the moment it was said, under the voice speaking then."
          {...stylex.props(styles.timing)}
        >
          <div {...stylex.props(styles.lanes)}>
            {TURNS.map((turn) => (
              <div
                key={turn.from}
                {...stylex.props(
                  styles.turn,
                  turn.who === 'Priya' ? styles.turnPriya : styles.turnTom,
                  styles.turnAt(share(turn.from), share(turn.to - turn.from)),
                )}
              >
                <span {...stylex.props(styles.turnName)}>{turn.who}</span>
              </div>
            ))}
          </div>
          <svg viewBox={`0 0 ${BARS} 40`} preserveAspectRatio="none" {...stylex.props(styles.wave)} aria-hidden="true">
            {WAVE.map((bar, index) => (
              <rect
                key={index}
                x={index + 0.2}
                y={20 - bar.height / 2}
                width={0.6}
                height={bar.height}
                {...stylex.props(
                  styles.bar,
                  bar.who === 'Priya' && styles.barPriya,
                  bar.who === 'Tom' && styles.barTom,
                )}
              />
            ))}
          </svg>
          <div {...stylex.props(styles.words)}>
            {WORDS.map((word, index) => (
              <div key={word.at} {...stylex.props(styles.word, styles.wordAt(share(word.at)))}>
                <span
                  {...stylex.props(
                    styles.stem,
                    index % 2 === 1 && styles.stemLow,
                    word.who === 'Priya' ? styles.stemPriya : styles.stemTom,
                  )}
                />
                <span {...stylex.props(styles.wordText)}>{word.text}</span>
              </div>
            ))}
          </div>
          <div {...stylex.props(styles.seconds)}>
            {[0, 1, 2, 3, 4, 5, 6].map((second) => (
              <span key={second} {...stylex.props(styles.second, styles.secondAt(share(second)))}>
                {second === 0 || second === SECONDS ? `${second}s` : second}
              </span>
            ))}
          </div>
        </div>
        <div {...stylex.props(styles.timing, styles.timingTail)}>
          <div {...stylex.props(styles.lines)}>
            {LINES.map((line) => (
              <Fragment key={line.time}>
                <span {...stylex.props(styles.lineTime)}>{line.time}</span>
                <span {...stylex.props(styles.lineWho)}>
                  <span
                    {...stylex.props(styles.lineSwatch, line.who === 'Priya' ? styles.swatchPriya : styles.swatchTom)}
                    aria-hidden="true"
                  />
                  {line.who}
                </span>
                <span {...stylex.props(styles.lineText)}>{line.text}</span>
              </Fragment>
            ))}
          </div>
        </div>
      </div>
      <figcaption {...stylex.props(styles.caption)}>
        Each word carries the moment it was said, so it joins the voice heard at that moment, and Tom’s question
        becomes his own line.
      </figcaption>
    </figure>
  )
}
