import * as stylex from '@stylexjs/stylex'
import { color, media, radius, shadow } from '../tokens.stylex'

// The size of the narrow renders, in points. They are saved at 1x and 2x.
const NARROW = { width: 420, height: 600 } as const

// The palette without its one-point border, which the frame's ring stands in for: from a
// 1240-point window, and from one 344 points wide, the narrowest that shows the whole question.
const ASK = { width: 638, height: 405 } as const
const ASK_NARROW = { width: 318, height: 486 } as const
// The wide palette and the page's 16px margins fit from here up.
const ASK_FITS = '(min-width: 670px)'

const styles = stylex.create({
  frame: {
    overflow: 'hidden',
    borderRadius: radius.window,
    backgroundColor: color.chrome,
    boxShadow: shadow.window,
  },
  // A 1240-point window is unreadable at phone width, so a phone gets a taller frame
  // filled by the middle of the window, where the notes are.
  window: { aspectRatio: { default: '4 / 5', [media.roomy]: '1240 / 820' } },
  // Where the app was also rendered 420 points wide, a phone shows that render whole instead.
  windowNarrow: {
    aspectRatio: { default: `${NARROW.width} / ${NARROW.height}`, [media.roomy]: '1240 / 820' },
    // A phone-sized window shouldn't grow wider than a phone on a tablet held upright.
    maxWidth: { default: NARROW.width, [media.roomy]: 'none' },
    marginInline: 'auto',
  },
  windowImage: {
    width: '100%',
    height: '100%',
    objectFit: 'cover',
    objectPosition: { default: '46% 0', [media.roomy]: 'center' },
  },
  windowImageNarrow: { objectPosition: 'center' },
  column: {
    maxWidth: 378,
    marginInline: { default: 'auto', [media.wide]: 0 },
    backgroundColor: color.paper,
  },
  // Below 670px the wide palette would have to shrink to letters nobody can read, so a
  // phone gets the palette as a 344-point window draws it, at its own size or a little under.
  palette: {
    maxWidth: { default: ASK_NARROW.width, '@media (min-width: 670px)': ASK.width },
    marginInline: { default: 'auto', '@media (min-width: 670px)': 0 },
    backgroundColor: color.elevated,
  },
  paletteImage: { width: '100%' },
})

export const WINDOW_SIZES = '(min-width: 1212px) 1180px, (min-width: 700px) calc(100vw - 32px), 190vw'
const NARROW_SIZES = 'min(420px, calc(100vw - 32px))'

type WindowName = 'after' | 'during'

// The scenes that also have a narrow render, `<name>-narrow-<theme>-420.avif` and `-840.avif`.
const HAS_NARROW: Record<WindowName, boolean> = { after: false, during: true }

function windowSrcSet(name: string, theme: 'light' | 'dark') {
  return `/shots/${name}-${theme}-1240.avif 1240w, /shots/${name}-${theme}-2480.avif 2480w`
}

function narrowSrcSet(name: string, theme: 'light' | 'dark') {
  return `/shots/${name}-narrow-${theme}-420.avif 420w, /shots/${name}-narrow-${theme}-840.avif 840w`
}

/** `<link rel="preload">` entries for a window screenshot that is above the fold. */
export function windowPreloads(name: WindowName) {
  return (['light', 'dark'] as const).map((theme) => ({
    rel: 'preload',
    as: 'image',
    type: 'image/avif',
    media: `(prefers-color-scheme: ${theme})`,
    imageSrcSet: windowSrcSet(name, theme),
    imageSizes: WINDOW_SIZES,
    fetchPriority: 'high' as const,
  }))
}

/** A screenshot of the whole Runola window, in the visitor's colour scheme. */
export function WindowShot({ name, alt, eager = false }: { name: WindowName; alt: string; eager?: boolean }) {
  const loading = eager ? 'eager' : 'lazy'
  const fetchPriority = eager ? 'high' : 'auto'
  if (!HAS_NARROW[name]) {
    return (
      <div {...stylex.props(styles.frame, styles.window)}>
        <picture>
          <source
            media="(prefers-color-scheme: dark)"
            type="image/avif"
            srcSet={windowSrcSet(name, 'dark')}
            sizes={WINDOW_SIZES}
          />
          <img
            src={`/shots/${name}-light-1240.avif`}
            srcSet={windowSrcSet(name, 'light')}
            sizes={WINDOW_SIZES}
            width={1240}
            height={820}
            alt={alt}
            loading={loading}
            fetchPriority={fetchPriority}
            decoding="async"
            {...stylex.props(styles.windowImage)}
          />
        </picture>
      </div>
    )
  }
  return (
    <div {...stylex.props(styles.frame, styles.windowNarrow)}>
      <picture>
        <source
          media="(min-width: 700px) and (prefers-color-scheme: dark)"
          type="image/avif"
          srcSet={windowSrcSet(name, 'dark')}
          sizes={WINDOW_SIZES}
          width={1240}
          height={820}
        />
        <source
          media="(min-width: 700px)"
          type="image/avif"
          srcSet={windowSrcSet(name, 'light')}
          sizes={WINDOW_SIZES}
          width={1240}
          height={820}
        />
        <source
          media="(prefers-color-scheme: dark)"
          type="image/avif"
          srcSet={narrowSrcSet(name, 'dark')}
          sizes={NARROW_SIZES}
          width={NARROW.width}
          height={NARROW.height}
        />
        <img
          src={`/shots/${name}-narrow-light-420.avif`}
          srcSet={narrowSrcSet(name, 'light')}
          sizes={NARROW_SIZES}
          width={NARROW.width}
          height={NARROW.height}
          alt={alt}
          loading={loading}
          fetchPriority={fetchPriority}
          decoding="async"
          {...stylex.props(styles.windowImage, styles.windowImageNarrow)}
        />
      </picture>
    </div>
  )
}

/** The transcript card on its own, at the size it has in the app. */
export function TranscriptShot({ alt }: { alt: string }) {
  return (
    <div {...stylex.props(styles.frame, styles.column)}>
      <picture>
        <source media="(prefers-color-scheme: dark)" type="image/avif" srcSet="/shots/transcript-dark.avif" />
        <img src="/shots/transcript-light.avif" width={378} height={597} alt={alt} loading="lazy" decoding="async" />
      </picture>
    </div>
  )
}

/** The ⌘K palette with an answer in it, cropped from `ask-all`, at the size it has in the app. */
export function AskShot({ alt }: { alt: string }) {
  return (
    <div {...stylex.props(styles.frame, styles.palette)}>
      <picture>
        <source
          media={`${ASK_FITS} and (prefers-color-scheme: dark)`}
          type="image/avif"
          srcSet="/shots/ask-dark-638.avif 1x, /shots/ask-dark-1276.avif 2x"
          width={ASK.width}
          height={ASK.height}
        />
        <source
          media={ASK_FITS}
          type="image/avif"
          srcSet="/shots/ask-light-638.avif 1x, /shots/ask-light-1276.avif 2x"
          width={ASK.width}
          height={ASK.height}
        />
        <source
          media="(prefers-color-scheme: dark)"
          type="image/avif"
          srcSet="/shots/ask-narrow-dark-318.avif 1x, /shots/ask-narrow-dark-636.avif 2x"
          width={ASK_NARROW.width}
          height={ASK_NARROW.height}
        />
        <img
          src="/shots/ask-narrow-light-318.avif"
          srcSet="/shots/ask-narrow-light-318.avif 1x, /shots/ask-narrow-light-636.avif 2x"
          width={ASK_NARROW.width}
          height={ASK_NARROW.height}
          alt={alt}
          loading="lazy"
          decoding="async"
          {...stylex.props(styles.paletteImage)}
        />
      </picture>
    </div>
  )
}
