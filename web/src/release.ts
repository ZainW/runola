import { createServerFn } from '@tanstack/react-start'
import { SITE_URL } from './site'

export type AssetKey = 'macos-aarch64' | 'linux-x86_64'
export type Asset = { url: string; sha256: string }
export type Release = {
  version: string
  notesUrl?: string
  assets: Partial<Record<AssetKey, Asset>>
}

// The manifest scripts/mirror-release.sh puts in the RELEASES bucket, served at /releases/latest.json
// for scripts/get.sh. Its archives are served next to it.
const RELEASES = `${SITE_URL}/releases/`

function asset(raw: unknown): Asset | undefined {
  if (typeof raw !== 'object' || raw === null) return undefined
  const { url, sha256 } = raw as Record<string, unknown>
  if (typeof url !== 'string' || !url.startsWith(`${RELEASES}v`)) return undefined
  if (typeof sha256 !== 'string' || !/^[0-9a-f]{64}$/.test(sha256)) return undefined
  return { url, sha256 }
}

// The manifest ends up in links on the page, so nothing is taken from it unchecked.
function parse(raw: unknown): Release | null {
  if (typeof raw !== 'object' || raw === null) return null
  const { version, notes_url: notesUrl, assets } = raw as Record<string, unknown>
  if (typeof version !== 'string' || !/^\d+\.\d+\.\d+$/.test(version)) return null
  if (typeof assets !== 'object' || assets === null) return null
  const found = assets as Record<string, unknown>
  return {
    version,
    notesUrl: typeof notesUrl === 'string' && notesUrl.startsWith('https://') ? notesUrl : undefined,
    assets: { 'macos-aarch64': asset(found['macos-aarch64']), 'linux-x86_64': asset(found['linux-x86_64']) },
  }
}

const SAMPLE: Release = {
  version: '0.1.0',
  assets: {
    'macos-aarch64': { url: `${RELEASES}v0.1.0/runola-macos-aarch64.dmg`, sha256: '4f'.repeat(32) },
    'linux-x86_64': { url: `${RELEASES}v0.1.0/runola-linux-x86_64.tar.gz`, sha256: 'a9'.repeat(32) },
  },
}

const CACHE_KEY = new Request(`${SITE_URL}/_release-cache/latest.json`)
const CACHE_SECONDS = 300
// A slow bucket must not hold a page hostage; past this the page says there is no release yet.
const READ_TIMEOUT_MS = 1500

function releaseCache(): Cache | undefined {
  return typeof caches === 'undefined' ? undefined : (caches as CacheStorage & { default?: Cache }).default
}

async function fromBucket(): Promise<Release | null> {
  const { env } = await import('cloudflare:workers')
  const object = await env.RELEASES.get('latest.json')
  // No release has been mirrored yet.
  if (!object) return null
  let manifest: unknown
  try {
    manifest = await object.json()
  } catch (error) {
    console.error('Release manifest: latest.json is not JSON', error)
    return null
  }
  const release = parse(manifest)
  if (!release) console.error('Release manifest: latest.json is not in the shape scripts/mirror-release.sh writes')
  return release
}

async function latestRelease(): Promise<Release | null> {
  // VITE_SAMPLE_RELEASE=1 pnpm dev shows the site as it looks once a release exists.
  if (import.meta.env.DEV && import.meta.env.VITE_SAMPLE_RELEASE === '1') return SAMPLE
  const cache = releaseCache()
  if (cache) {
    try {
      const cached = await cache.match(CACHE_KEY)
      if (cached) {
        const release = parse(await cached.json())
        if (release) return release
      }
    } catch (error) {
      console.error('Release manifest: could not read the cache', error)
    }
  }
  let timer: ReturnType<typeof setTimeout> | undefined
  try {
    const release = await Promise.race([
      fromBucket(),
      new Promise<null>((resolve) => {
        timer = setTimeout(() => resolve(null), READ_TIMEOUT_MS)
      }),
    ])
    if (release && cache) {
      try {
        await cache.put(
          CACHE_KEY,
          new Response(JSON.stringify(release), {
            headers: {
              'content-type': 'application/json',
              'cache-control': `public, max-age=${CACHE_SECONDS}`,
            },
          }),
        )
      } catch (error) {
        console.error('Release manifest: could not write the cache', error)
      }
    }
    return release
  } catch (error) {
    console.error('Release manifest: could not read latest.json', error)
    return null
  } finally {
    clearTimeout(timer)
  }
}

/** The latest mirrored release, or null while there isn't one. Runs on the server. */
export const getRelease = createServerFn({ method: 'GET' }).handler(() => latestRelease())
