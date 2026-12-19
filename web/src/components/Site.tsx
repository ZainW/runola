import * as stylex from '@stylexjs/stylex'
import { Link, useRouterState } from '@tanstack/react-router'
import { type ReactNode, useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import { color, ease, font, media, radius, shadow } from '../tokens.stylex'
import { REPO_URL } from '../site'
import { ButtonLink } from './ui'

const styles = stylex.create({
  skip: {
    position: 'absolute',
    insetInlineStart: 16,
    top: { default: -64, ':focus': 12 },
    zIndex: 20,
    paddingInline: 12,
    paddingBlock: 8,
    borderRadius: radius.control,
    backgroundColor: color.elevated,
    color: color.text,
    fontSize: 14,
  },
  header: {
    position: 'sticky',
    top: 0,
    zIndex: 10,
    display: 'flex',
    alignItems: 'center',
    // Wordmark, Download and Menu share 288px at 320 wide.
    gap: { default: 8, [media.roomy]: 28 },
    height: 60,
    paddingInline: 'max(16px, calc((100% - 1180px) / 2))',
    backgroundColor: `color-mix(in srgb, ${color.chrome} 86%, transparent)`,
    backdropFilter: 'blur(14px)',
  },
  wordmark: {
    display: 'inline-flex',
    alignItems: 'center',
    gap: 9,
    minHeight: 44,
    color: color.text,
    opacity: { default: null, ':active': 0.7 },
    fontFamily: font.serif,
    fontSize: 21,
    fontWeight: 700,
    lineHeight: 1,
    letterSpacing: '-0.01em',
  },
  // The app icon's clay disc.
  disc: {
    width: 16,
    height: 16,
    borderRadius: '50%',
    backgroundColor: color.accent,
    flexShrink: 0,
  },
  nav: {
    display: { default: 'none', [media.roomy]: 'flex' },
    gap: 4,
    marginInlineEnd: 'auto',
  },
  navLink: {
    display: 'inline-flex',
    alignItems: 'center',
    minHeight: 44,
    paddingInline: 10,
    color: { default: color.text2, ':hover': { default: null, [media.hover]: color.text }, ':active': color.text },
    fontSize: 14,
    whiteSpace: 'nowrap',
    transitionProperty: 'color',
    transitionDuration: '150ms',
    transitionTimingFunction: 'ease',
  },
  navCurrent: { color: color.text },
  // Below this width the header has no room for it; the footer links it at every width.
  navRoomier: { display: { default: 'none', '@media (min-width: 860px)': 'inline-flex' } },
  // One more word than the row holds at 700px, where it would run 42px past the edge, and at
  // 860px it would leave What’s new 2px to spare. The menu has it at every width below this.
  navRoomiest: { display: { default: 'none', '@media (min-width: 910px)': 'inline-flex' } },
  headerAction: {
    display: 'flex',
    alignItems: 'center',
    gap: 4,
    marginInlineStart: { default: 'auto', [media.roomy]: 0 },
  },

  // Below 700px the section links live behind a Menu button, in a panel that hangs from the header.
  menuButton: {
    display: { default: 'inline-flex', [media.roomy]: 'none' },
    alignItems: 'center',
    gap: 8,
    minHeight: 44,
    paddingInline: 10,
    borderRadius: 999,
    color: color.text,
    fontSize: 14,
    fontWeight: 500,
    cursor: 'pointer',
    userSelect: 'none',
    WebkitTouchCallout: 'none',
    backgroundColor: {
      default: null,
      ':hover': { default: null, [media.hover]: color.hover },
      ':active': color.hover,
    },
    scale: { default: null, ':active': { default: 0.97, [media.calm]: null } },
    transitionProperty: { default: 'background-color, scale', [media.calm]: 'background-color' },
    transitionDuration: '150ms',
    transitionTimingFunction: ease.out,
  },
  // Two strokes that cross when the panel is open.
  glyph: { position: 'relative', width: 14, height: 10, flexShrink: 0 },
  stroke: {
    position: 'absolute',
    left: 0,
    width: 14,
    height: 1.5,
    borderRadius: 1,
    backgroundColor: 'currentColor',
    transitionProperty: { default: 'transform', [media.calm]: 'none' },
    transitionDuration: '150ms',
    transitionTimingFunction: ease.out,
  },
  strokeTop: { top: 2 },
  strokeBottom: { top: 6.5 },
  strokeTopOpen: { transform: 'translateY(2.25px) rotate(45deg)' },
  strokeBottomOpen: { transform: 'translateY(-2.25px) rotate(-45deg)' },
  scrim: {
    display: { default: 'block', [media.roomy]: 'none' },
    position: 'fixed',
    zIndex: 9,
    insetInline: 0,
    top: 60,
    bottom: 0,
    backgroundColor: color.scrim,
    opacity: 0,
    visibility: 'hidden',
    // Visibility flips at the end of the fade out and at the start of the fade in.
    transitionProperty: 'opacity, visibility',
    transitionDuration: '150ms, 0s',
    transitionDelay: '0s, 150ms',
    transitionTimingFunction: 'ease',
  },
  scrimOpen: { opacity: 1, visibility: 'visible', transitionDelay: '0s' },
  panel: {
    display: { default: 'block', [media.roomy]: 'none' },
    position: 'absolute',
    insetInline: 0,
    top: '100%',
    maxHeight: 'calc(100dvh - 60px)',
    overflowY: 'auto',
    overscrollBehavior: 'contain',
    paddingInline: 16,
    paddingTop: 8,
    paddingBottom: 'calc(20px + env(safe-area-inset-bottom, 0px))',
    backgroundColor: color.elevated,
    boxShadow: shadow.raised,
    opacity: 0,
    visibility: 'hidden',
    transform: { default: 'translateY(-6px)', [media.calm]: 'none' },
    transitionProperty: 'opacity, transform, visibility',
    transitionDuration: '150ms, 150ms, 0s',
    transitionDelay: '0s, 0s, 150ms',
    transitionTimingFunction: ease.out,
  },
  panelOpen: { opacity: 1, visibility: 'visible', transform: 'none', transitionDelay: '0s' },
  group: { paddingTop: { default: 24, ':first-child': 12 } },
  groupTitle: { paddingBottom: 4, color: color.text2, fontSize: 13, fontWeight: 500 },
  item: {
    display: 'flex',
    alignItems: 'center',
    gap: 10,
    minHeight: 48,
    borderTopWidth: 1,
    borderTopStyle: 'solid',
    borderTopColor: color.line,
    color: color.text,
    fontFamily: font.serif,
    fontSize: 18,
    opacity: { default: null, ':active': 0.6 },
    transitionProperty: 'opacity',
    transitionDuration: '150ms',
    transitionTimingFunction: 'ease',
  },
  // Marks the page you're on, like the wordmark's disc.
  currentMark: {
    width: 7,
    height: 7,
    marginInlineStart: 'auto',
    borderRadius: '50%',
    backgroundColor: color.accent,
    flexShrink: 0,
  },
  aside: { marginInlineStart: 'auto', color: color.text2, fontFamily: font.sans, fontSize: 13 },
  footer: {
    display: 'grid',
    justifyItems: 'center',
    gap: 8,
    marginTop: 'clamp(96px, 14vw, 176px)',
    paddingInline: 16,
    paddingTop: 40,
    paddingBottom: 'calc(48px + env(safe-area-inset-bottom, 0px))',
    borderTopWidth: 1,
    borderTopStyle: 'solid',
    borderTopColor: color.line,
    color: color.text2,
    fontSize: 14,
    textAlign: 'center',
  },
  footerNav: { display: 'flex', flexWrap: 'wrap', justifyContent: 'center', columnGap: 4 },
})

export function SkipLink() {
  return (
    <a href="#main" {...stylex.props(styles.skip)}>
      Skip to content
    </a>
  )
}

function Wordmark() {
  return (
    <Link to="/" aria-label="Runola, home" {...stylex.props(styles.wordmark)}>
      <span {...stylex.props(styles.disc)} />
      Runola
    </Link>
  )
}

// The home page's chapters. The wide header has room for a word each; the menu says what each one is.
// `late` is the one the header only has room for from 910px.
const SECTIONS: readonly { hash: string; short: string; long: string; late?: boolean }[] = [
  { hash: 'during', short: 'During', long: 'During the call' },
  { hash: 'after', short: 'After', long: 'When the call ends' },
  { hash: 'transcript', short: 'Transcript', long: 'The transcript' },
  { hash: 'ask', short: 'Ask', long: 'Asking your meetings', late: true },
  { hash: 'audio', short: 'Privacy', long: 'Where the audio goes' },
  { hash: 'files', short: 'Files', long: 'Every meeting is a folder' },
]

const PAGES = [
  { to: '/assistants', label: 'Assistants' },
  { to: '/whats-new', label: 'What’s new' },
] as const

export function SiteHeader() {
  const location = useRouterState({ select: (state) => state.location })
  const path = location.pathname
  const [open, setOpen] = useState(false)
  const panelId = useId()
  const headerRef = useRef<HTMLElement>(null)
  const buttonRef = useRef<HTMLButtonElement>(null)

  // Any navigation closes the menu, including the browser's back button.
  useEffect(() => setOpen(false), [location.href])

  useEffect(() => {
    if (!open) return
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return
      setOpen(false)
      buttonRef.current?.focus()
    }
    const onPointer = (event: PointerEvent) => {
      if (!headerRef.current?.contains(event.target as Node)) setOpen(false)
    }
    // The menu only exists below 700px.
    const roomy = window.matchMedia('(min-width: 700px)')
    const onRoomy = () => roomy.matches && setOpen(false)
    document.addEventListener('keydown', onKey)
    document.addEventListener('pointerdown', onPointer)
    roomy.addEventListener('change', onRoomy)
    return () => {
      document.removeEventListener('keydown', onKey)
      document.removeEventListener('pointerdown', onPointer)
      roomy.removeEventListener('change', onRoomy)
    }
  }, [open])

  // The page behind the scrim stays put. Layout effect, so the lock is gone before a section link scrolls.
  useLayoutEffect(() => {
    if (!open) return
    const root = document.documentElement.style
    root.overflow = 'hidden'
    root.scrollbarGutter = 'stable'
    return () => {
      root.overflow = ''
      root.scrollbarGutter = ''
    }
  }, [open])

  const close = () => setOpen(false)

  return (
    <>
      <div aria-hidden="true" {...stylex.props(styles.scrim, open && styles.scrimOpen)} />
      <header
        ref={headerRef}
        // Tabbing out of the open menu closes it, so it never sits over the page focus moved to.
        onBlur={(event) => {
          const next = event.relatedTarget
          if (next instanceof Node && !event.currentTarget.contains(next)) setOpen(false)
        }}
        {...stylex.props(styles.header)}
      >
        <Wordmark />
        <nav aria-label="Sections" {...stylex.props(styles.nav)}>
          {SECTIONS.map((section) => (
            <Link
              key={section.hash}
              to="/"
              hash={section.hash}
              {...stylex.props(styles.navLink, section.late && styles.navRoomiest)}
            >
              {section.short}
            </Link>
          ))}
          <Link to="/assistants" {...stylex.props(styles.navLink, path === '/assistants' && styles.navCurrent)}>
            Assistants
          </Link>
          <Link
            to="/whats-new"
            {...stylex.props(styles.navLink, styles.navRoomier, path === '/whats-new' && styles.navCurrent)}
          >
            What’s new
          </Link>
        </nav>
        <span {...stylex.props(styles.headerAction)}>
          <ButtonLink to="/download" size="sm">
            Download
          </ButtonLink>
          {/* After Download, so the open panel is the next thing Tab reaches. */}
          <button
            ref={buttonRef}
            type="button"
            aria-expanded={open}
            aria-controls={panelId}
            onClick={() => setOpen((wasOpen) => !wasOpen)}
            {...stylex.props(styles.menuButton)}
          >
            <span aria-hidden="true" {...stylex.props(styles.glyph)}>
              <span {...stylex.props(styles.stroke, styles.strokeTop, open && styles.strokeTopOpen)} />
              <span {...stylex.props(styles.stroke, styles.strokeBottom, open && styles.strokeBottomOpen)} />
            </span>
            Menu
          </button>
        </span>
        <nav id={panelId} aria-label="Menu" inert={!open} {...stylex.props(styles.panel, open && styles.panelOpen)}>
          <MenuGroup title="How it works">
            {SECTIONS.map((section) => (
              <li key={section.hash}>
                <Link to="/" hash={section.hash} onClick={close} {...stylex.props(styles.item)}>
                  {section.long}
                </Link>
              </li>
            ))}
          </MenuGroup>
          <MenuGroup title="Pages">
            {PAGES.map((page) => (
              <li key={page.to}>
                <Link
                  to={page.to}
                  onClick={close}
                  aria-current={path === page.to ? 'page' : undefined}
                  {...stylex.props(styles.item)}
                >
                  {page.label}
                  {path === page.to && <span aria-hidden="true" {...stylex.props(styles.currentMark)} />}
                </Link>
              </li>
            ))}
            <li>
              <a href={REPO_URL} onClick={close} {...stylex.props(styles.item)}>
                Source
                <span {...stylex.props(styles.aside)}>GitHub</span>
              </a>
            </li>
          </MenuGroup>
        </nav>
      </header>
    </>
  )
}

function MenuGroup({ title, children }: { title: string; children: ReactNode }) {
  const titleId = useId()
  return (
    <div {...stylex.props(styles.group)}>
      <p id={titleId} {...stylex.props(styles.groupTitle)}>
        {title}
      </p>
      <ul aria-labelledby={titleId}>{children}</ul>
    </div>
  )
}

export function SiteFooter() {
  return (
    <footer {...stylex.props(styles.footer)}>
      <Wordmark />
      <nav aria-label="Pages" {...stylex.props(styles.footerNav)}>
        <Link to="/download" {...stylex.props(styles.navLink)}>
          Download
        </Link>
        <Link to="/assistants" {...stylex.props(styles.navLink)}>
          Assistants
        </Link>
        <Link to="/whats-new" {...stylex.props(styles.navLink)}>
          What’s new
        </Link>
        <a href={REPO_URL} {...stylex.props(styles.navLink)}>
          Source
        </a>
      </nav>
      <p>Everyone in the screenshots is made up.</p>
    </footer>
  )
}
