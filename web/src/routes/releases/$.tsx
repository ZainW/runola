import { createFileRoute } from '@tanstack/react-router'

// /releases/latest.json and /releases/v<version>/runola-<platform>.tar.gz, from the R2 bucket that
// scripts/mirror-release.sh fills. Nothing else in the bucket is served.
const KEY = /^(latest\.json|v\d+\.\d+\.\d+\/runola-[a-z0-9_-]+\.tar\.gz)$/

export const Route = createFileRoute('/releases/$')({
  server: {
    handlers: {
      GET: async ({ params }) => {
        const { env } = await import('cloudflare:workers')
        const key = params._splat ?? ''
        const object = KEY.test(key) ? await env.RELEASES.get(key) : null
        if (!object) return new Response('Not found\n', { status: 404 })
        const manifest = key === 'latest.json'
        return new Response(object.body, {
          headers: {
            'content-type': manifest ? 'application/json' : 'application/gzip',
            'content-length': String(object.size),
            etag: object.httpEtag,
            // A version's archive never changes; which version is latest does.
            'cache-control': manifest ? 'public, max-age=300' : 'public, max-age=31536000, immutable',
          },
        })
      },
    },
  },
})
