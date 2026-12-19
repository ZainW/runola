/// <reference types="vite/client" />
import * as stylex from '@stylexjs/stylex'
import { HeadContent, Scripts, createRootRoute, useRouter } from '@tanstack/react-router'
import type { ReactNode } from 'react'
import appCss from '../app.css?url'
import { SiteFooter, SiteHeader, SkipLink } from '../components/Site'
import { Button, TextLink } from '../components/ui'
import { DESCRIPTION, SITE_URL } from '../site'
import { OG_IMAGE_ALT } from '../structured-data'
import { color, font } from '../tokens.stylex'

const TITLE = 'Runola: jot a few lines, get the meeting written up'

// Runs before first paint. The hero's entrance plays on the first page view of a session
// and never again, including when the home page is reached by a later navigation.
const INTRO_GATE = `try{var d=document.documentElement;if(sessionStorage.getItem('intro')){d.dataset.intro='seen'}else{sessionStorage.setItem('intro','1');addEventListener('load',function(){setTimeout(function(){d.dataset.intro='seen'},1200)})}}catch(e){}`

export const Route = createRootRoute({
  head: () => ({
    meta: [
      { charSet: 'utf-8' },
      { name: 'viewport', content: 'width=device-width, initial-scale=1, viewport-fit=cover' },
      { title: TITLE },
      { name: 'description', content: DESCRIPTION },
      { name: 'color-scheme', content: 'light dark' },
      { name: 'theme-color', media: '(prefers-color-scheme: light)', content: '#f3f1eb' },
      { name: 'theme-color', media: '(prefers-color-scheme: dark)', content: '#131313' },
      { property: 'og:type', content: 'website' },
      { property: 'og:site_name', content: 'Runola' },
      { property: 'og:title', content: TITLE },
      { property: 'og:description', content: DESCRIPTION },
      { property: 'og:image', content: `${SITE_URL}/og.png` },
      { property: 'og:image:alt', content: OG_IMAGE_ALT },
      { property: 'og:image:width', content: '1200' },
      { property: 'og:image:height', content: '630' },
      { name: 'twitter:card', content: 'summary_large_image' },
      { name: 'twitter:title', content: TITLE },
      { name: 'twitter:description', content: DESCRIPTION },
      { name: 'twitter:image', content: `${SITE_URL}/og.png` },
      { name: 'twitter:image:alt', content: OG_IMAGE_ALT },
    ],
    links: [
      { rel: 'preload', href: '/fonts/InterVariable.woff2', as: 'font', type: 'font/woff2', crossOrigin: 'anonymous' },
      { rel: 'preload', href: '/fonts/Charter-Regular.woff2', as: 'font', type: 'font/woff2', crossOrigin: 'anonymous' },
      { rel: 'preload', href: '/fonts/Charter-Bold.woff2', as: 'font', type: 'font/woff2', crossOrigin: 'anonymous' },
      { rel: 'stylesheet', href: appCss },
      ...(import.meta.env.DEV ? [{ rel: 'stylesheet', href: '/virtual:stylex.css' }] : []),
      { rel: 'icon', href: '/favicon.svg', type: 'image/svg+xml' },
      { rel: 'icon', href: '/icon-192.png', type: 'image/png', sizes: '192x192' },
      { rel: 'icon', href: '/icon-512.png', type: 'image/png', sizes: '512x512' },
      { rel: 'apple-touch-icon', href: '/apple-touch-icon.png', sizes: '180x180' },
      { rel: 'manifest', href: '/manifest.webmanifest' },
    ],
  }),
  shellComponent: RootDocument,
  notFoundComponent: NotFound,
  errorComponent: LoadFailed,
})

function RootDocument({ children }: Readonly<{ children: ReactNode }>) {
  return (
    <html lang="en" suppressHydrationWarning>
      <head>
        <HeadContent />
        <script dangerouslySetInnerHTML={{ __html: INTRO_GATE }} />
      </head>
      <body {...stylex.props(styles.page)}>
        <SkipLink />
        <SiteHeader />
        {children}
        <SiteFooter />
        <Scripts />
      </body>
    </html>
  )
}

const styles = stylex.create({
  page: {
    backgroundColor: color.chrome,
    color: color.text,
    // In landscape the notch is at the side.
    paddingInlineStart: 'env(safe-area-inset-left)',
    paddingInlineEnd: 'env(safe-area-inset-right)',
  },
  notice: {
    maxWidth: 640,
    marginInline: 'auto',
    paddingInline: 16,
    paddingBlock: 'clamp(72px, 14vw, 160px)',
  },
  title: {
    fontFamily: font.serif,
    fontSize: 'clamp(34px, 4.6vw, 52px)',
    fontWeight: 400,
    lineHeight: 1.08,
    letterSpacing: '-0.018em',
    textWrap: 'balance',
  },
  body: {
    marginTop: 20,
    color: color.text2,
    fontFamily: font.serif,
    fontSize: 19,
    lineHeight: 1.6,
  },
  retry: { marginTop: 28 },
})

function NotFound() {
  return (
    <main id="main" {...stylex.props(styles.notice)}>
      <h1 {...stylex.props(styles.title)}>Nothing was recorded here.</h1>
      <p {...stylex.props(styles.body)}>
        This page doesn’t exist. <TextLink to="/">Go back to the Runola home page</TextLink>.
      </p>
    </main>
  )
}

function LoadFailed() {
  const router = useRouter()
  return (
    <main id="main" {...stylex.props(styles.notice)}>
      <h1 {...stylex.props(styles.title)}>This page didn’t load.</h1>
      <p {...stylex.props(styles.body)}>
        The connection dropped, or the site had a problem answering.
      </p>
      <div {...stylex.props(styles.retry)}>
        <Button onClick={() => router.invalidate()}>Try again</Button>
      </div>
    </main>
  )
}
