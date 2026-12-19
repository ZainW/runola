import * as stylex from '@stylexjs/stylex'
import { Link, type LinkProps } from '@tanstack/react-router'
import { useEffect, useRef, useState, type ReactNode } from 'react'
import { color, ease, font, media, radius } from '../tokens.stylex'

export const a11y = stylex.create({
  srOnly: {
    position: 'absolute',
    width: 1,
    height: 1,
    overflow: 'hidden',
    clipPath: 'inset(50%)',
    whiteSpace: 'nowrap',
  },
})

const styles = stylex.create({
  button: {
    position: 'relative',
    display: 'inline-flex',
    alignItems: 'center',
    justifyContent: 'center',
    gap: 8,
    height: 44,
    paddingInline: 22,
    borderRadius: 999,
    backgroundColor: {
      default: color.accentFill,
      ':hover': { default: null, [media.hover]: color.accentFillHover },
    },
    color: color.onAccent,
    fontFamily: font.sans,
    fontSize: 15,
    fontWeight: 500,
    lineHeight: 1,
    whiteSpace: 'nowrap',
    userSelect: 'none',
    WebkitTouchCallout: 'none',
    cursor: 'pointer',
    // The button's own text colour would vanish against the page.
    outlineColor: color.text,
    scale: { default: null, ':active': { default: 0.97, [media.calm]: null } },
    transitionProperty: { default: 'background-color, scale', [media.calm]: 'background-color' },
    transitionDuration: '150ms',
    transitionTimingFunction: ease.out,
  },
  buttonSmall: {
    height: 36,
    paddingInline: 16,
    fontSize: 14,
    // 36px tall to the eye, 44px to a thumb.
    '::before': { content: '""', position: 'absolute', insetBlock: -4, insetInline: 0 },
  },
  quiet: {
    backgroundColor: {
      default: color.elevated,
      ':hover': { default: null, [media.hover]: color.well },
    },
    color: color.text,
    boxShadow: `inset 0 0 0 1px ${color.lineStrong}`,
  },
  textLink: {
    color: color.text,
    fontWeight: 500,
    opacity: { default: null, ':active': 0.7 },
    textDecorationLine: 'underline',
    textDecorationThickness: '0.09em',
    textUnderlineOffset: '0.2em',
    textDecorationSkipInk: 'auto',
    textDecorationColor: {
      default: color.text2,
      ':hover': { default: null, [media.hover]: color.accent },
    },
    transitionProperty: 'text-decoration-color',
    transitionDuration: '150ms',
    transitionTimingFunction: 'ease',
  },
  // A link that stands by itself, not in a sentence, gets a thumb-sized target.
  textLinkAlone: { display: 'inline-flex', alignItems: 'center', minHeight: 44 },
  code: {
    paddingInline: '0.35em',
    paddingBlock: '0.1em',
    borderRadius: 4,
    backgroundColor: color.well,
    boxShadow: `inset 0 0 0 1px ${color.line}`,
    color: color.text,
    fontFamily: font.mono,
    fontSize: '0.8em',
    whiteSpace: 'nowrap',
  },
  // A path too long for a phone's line breaks where it must rather than running off the page.
  codeBreaks: { whiteSpace: 'normal', overflowWrap: 'anywhere' },
  // Every label shares one grid cell, so swapping them never changes the button's width.
  swap: { display: 'grid', justifyItems: 'center' },
  swapItem: {
    gridArea: '1 / 1',
    display: 'inline-flex',
    alignItems: 'center',
    gap: 8,
    transitionProperty: 'opacity, filter',
    transitionDuration: { default: '150ms', [media.calm]: '0ms' },
    transitionTimingFunction: 'ease',
  },
  swapHidden: { opacity: 0, filter: { default: 'blur(2px)', [media.calm]: 'none' }, visibility: 'hidden' },
  command: {
    display: 'flex',
    flexDirection: { default: 'column', [media.roomy]: 'row' },
    alignItems: { default: 'stretch', [media.roomy]: 'center' },
    gap: { default: 8, [media.roomy]: 12 },
    paddingBlock: { default: 12, [media.roomy]: 8 },
    paddingInlineStart: { default: 12, [media.roomy]: 16 },
    paddingInlineEnd: { default: 12, [media.roomy]: 8 },
    borderRadius: radius.card,
    backgroundColor: color.well,
    boxShadow: `inset 0 0 0 1px ${color.line}`,
  },
  // When the button sits beside a snippet, it lines up with the first line.
  commandTall: { alignItems: { default: 'stretch', [media.roomy]: 'flex-start' } },
  commandCopy: { display: 'flex', justifyContent: 'flex-end', flexShrink: 0 },
  commandText: {
    flexGrow: 1,
    minWidth: 0,
    color: color.text,
    fontFamily: font.mono,
    fontSize: 14,
    lineHeight: 1.5,
    // A long command wraps on a phone instead of hiding its end behind a scroll.
    whiteSpace: 'pre-wrap',
    overflowWrap: 'anywhere',
  },
  flag: { whiteSpace: 'nowrap' },
  // One command of several joined by `&&`. It moves to the next line whole; only one too long
  // for the box wraps inside itself.
  step: { display: 'inline-block', maxWidth: '100%' },
})

type Target = { to: LinkProps['to']; hash?: string; href?: never } | { href: string; to?: never; hash?: never }

/** A router link for a page of this site, a plain anchor for anywhere else. */
function Anchor({
  target,
  children,
  ...rest
}: {
  target: Target
  children: ReactNode
  className?: string
  style?: React.CSSProperties
}) {
  if (target.href !== undefined) {
    return (
      <a href={target.href} {...rest}>
        {children}
      </a>
    )
  }
  return (
    <Link to={target.to} hash={target.hash} {...rest}>
      {children}
    </Link>
  )
}

export function ButtonLink({
  size = 'md',
  variant = 'primary',
  children,
  ...target
}: Target & { size?: 'md' | 'sm'; variant?: 'primary' | 'quiet'; children: ReactNode }) {
  return (
    <Anchor
      target={target}
      {...stylex.props(styles.button, size === 'sm' && styles.buttonSmall, variant === 'quiet' && styles.quiet)}
    >
      {children}
    </Anchor>
  )
}

export function TextLink({ alone = false, children, ...target }: Target & { alone?: boolean; children: ReactNode }) {
  return (
    <Anchor target={target} {...stylex.props(styles.textLink, alone && styles.textLinkAlone)}>
      {children}
    </Anchor>
  )
}

export function Code({ children, breaks = false }: { children: ReactNode; breaks?: boolean }) {
  return <code {...stylex.props(styles.code, breaks && styles.codeBreaks)}>{children}</code>
}

function CopyIcon() {
  return (
    <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true">
      <rect x="5.5" y="5.5" width="8" height="8" rx="2" />
      <path d="M10.5 3.5v-.25A1.75 1.75 0 0 0 8.75 1.5h-5.5A1.75 1.75 0 0 0 1.5 3.25v5.5c0 .97.78 1.75 1.75 1.75h.25" />
    </svg>
  )
}

function CheckIcon() {
  return (
    <svg
      viewBox="0 0 16 16"
      width="16"
      height="16"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d="m3 8.5 3.25 3.25L13 4.75" />
    </svg>
  )
}

type CopyState = 'idle' | 'copied' | 'failed'

/** Copies `text`, and says so for a moment. */
export function CopyButton({
  text,
  variant,
  label = 'Copy',
  name,
}: {
  text: string
  variant: 'primary' | 'quiet'
  label?: string
  name?: string
}) {
  const [state, setState] = useState<CopyState>('idle')
  const timer = useRef<number | undefined>(undefined)

  useEffect(() => () => window.clearTimeout(timer.current), [])

  function show(outcome: CopyState) {
    setState(outcome)
    window.clearTimeout(timer.current)
    timer.current = window.setTimeout(() => setState('idle'), outcome === 'failed' ? 4000 : 1500)
  }

  function copy() {
    // There is no clipboard on a page that isn't served over HTTPS.
    const written = navigator.clipboard?.writeText(text) ?? Promise.reject(new Error('No clipboard'))
    written.then(
      () => show('copied'),
      () => show('failed'),
    )
  }

  return (
    <>
      <button
        type="button"
        aria-label={name}
        onClick={copy}
        {...stylex.props(styles.button, styles.buttonSmall, variant === 'quiet' && styles.quiet)}
      >
        <span {...stylex.props(styles.swap)}>
          <span {...stylex.props(styles.swapItem, state !== 'idle' && styles.swapHidden)}>
            <CopyIcon />
            {label}
          </span>
          <span {...stylex.props(styles.swapItem, state !== 'copied' && styles.swapHidden)}>
            <CheckIcon />
            Copied
          </span>
          <span {...stylex.props(styles.swapItem, state !== 'failed' && styles.swapHidden)}>Couldn’t copy</span>
        </span>
      </button>
      <span role="status" {...stylex.props(a11y.srOnly)}>
        {state === 'copied' && 'Copied'}
        {state === 'failed' && 'Couldn’t copy. Select the text and copy it by hand.'}
      </span>
    </>
  )
}

/** A button in the accent colour, for the one thing a screen asks you to do. */
export function Button({ onClick, children }: { onClick: () => void; children: ReactNode }) {
  return (
    <button type="button" onClick={onClick} {...stylex.props(styles.button)}>
      {children}
    </button>
  )
}

// A browser may break a line after a hyphen, and a `--` split in two reads as two single dashes.
function flagsKeptWhole(command: string): ReactNode[] {
  return command.split(/(\s+)/).map((part, i) =>
    part.startsWith('-') ? (
      <span key={i} {...stylex.props(styles.flag)}>
        {part}
      </span>
    ) : (
      part
    ),
  )
}

// A path too long for the line breaks after a slash, not in the middle of a name.
function slashesBreak(text: string): ReactNode[] {
  return text.split(/(?<=\/)/).flatMap((piece, i) => (i === 0 ? [piece] : [<wbr key={i} />, piece]))
}

// Commands joined by `&&` wrap between the commands, each `&&` staying at the end of its line.
function stepsKeptWhole(command: string): ReactNode[] {
  return command.split(/(?<= && )/).map((step, i) => (
    <span key={i} {...stylex.props(styles.step)}>
      {flagsKeptWhole(step).flatMap((part) => (typeof part === 'string' ? slashesBreak(part) : [part]))}
    </span>
  ))
}

/** A shell command to paste, with the button that copies it. */
export function Command({ children, variant = 'quiet' }: { children: string; variant?: 'primary' | 'quiet' }) {
  const multiline = children.includes('\n')
  return (
    <div {...stylex.props(styles.command, multiline && styles.commandTall)}>
      <code {...stylex.props(styles.commandText)}>{multiline ? children : children.includes(' && ') ? stepsKeptWhole(children) : flagsKeptWhole(children)}</code>
      <span {...stylex.props(styles.commandCopy)}>
        <CopyButton text={children} variant={variant} name={multiline ? 'Copy snippet' : `Copy: ${children}`} />
      </span>
    </div>
  )
}
