import * as stylex from '@stylexjs/stylex'
import { color, media, radius, shadow } from '../tokens.stylex'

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
  windowImage: {
    width: '100%',
    height: '100%',
    objectFit: 'cover',
    objectPosition: { default: '46% 0', [media.roomy]: 'center' },
  },
  column: {
    maxWidth: 378,
    marginInline: { default: 'auto', [media.wide]: 0 },
    backgroundColor: color.paper,
  },
})

export const WINDOW_SIZES = '(min-width: 1212px) 1180px, (min-width: 700px) calc(100vw - 32px), 190vw'

function windowSrcSet(name: string, theme: 'light' | 'dark') {
  return `/shots/${name}-${theme}-1240.avif 1240w, /shots/${name}-${theme}-2480.avif 2480w`
}

/** `<link rel="preload">` entries for a window screenshot that is above the fold. */
export function windowPreloads(name: 'after' | 'during') {
  return (['light', 'dark'] as const).map((theme) => ({
    rel: 'preload',
    as: 'image',
    type: 'image/avif',
    media: `(prefers-color-scheme: ${theme})`,
    imageSrcSet: windowSrcSet(name, theme),
    imageSizes: WINDOW_SIZES,
  }))
}

/** A screenshot of the whole Runola window, in the visitor's colour scheme. */
export function WindowShot({ name, alt, eager = false }: { name: 'after' | 'during'; alt: string; eager?: boolean }) {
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
          loading={eager ? 'eager' : 'lazy'}
          fetchPriority={eager ? 'high' : 'auto'}
          decoding="async"
          {...stylex.props(styles.windowImage)}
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
