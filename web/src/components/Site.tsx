import * as stylex from '@stylexjs/stylex'
import { Link, useRouterState } from '@tanstack/react-router'
import { color, font, media, radius } from '../tokens.stylex'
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
    gap: 28,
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
  headerAction: { marginInlineStart: { default: 'auto', [media.roomy]: 0 } },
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

export function SiteHeader() {
  const path = useRouterState({ select: (state) => state.location.pathname })
  return (
    <header {...stylex.props(styles.header)}>
      <Wordmark />
      <nav aria-label="Sections" {...stylex.props(styles.nav)}>
        <Link to="/" hash="during" {...stylex.props(styles.navLink)}>
          During
        </Link>
        <Link to="/" hash="after" {...stylex.props(styles.navLink)}>
          After
        </Link>
        <Link to="/" hash="transcript" {...stylex.props(styles.navLink)}>
          Transcript
        </Link>
        <Link to="/" hash="audio" {...stylex.props(styles.navLink)}>
          Privacy
        </Link>
        <Link to="/" hash="files" {...stylex.props(styles.navLink)}>
          Files
        </Link>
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
      </span>
    </header>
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
