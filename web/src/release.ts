import { createServerFn } from '@tanstack/react-start'
import { REPO_SLUG } from './site'

export type AssetKey = 'macos-aarch64' | 'linux-x86_64'
export type Asset = { url: string; sha256: string }
export type Release = {
  version: string
  notesUrl: string
  assets: Partial<Record<AssetKey, Asset>>
}

// The manifest the Release workflow publishes, and scripts/get.sh installs from.
const MANIFEST = `https://github.com/${REPO_SLUG}/releases/latest/download/latest.json`
const RELEASES = `https://github.com/${REPO_SLUG}/releases/`
const FRESH_MS = 5 * 60_000
const RETRY_MS = 30_000

let cached: { until: number; release: Release | null } | undefined

function asset(raw: unknown): Asset | undefined {
  if (typeof raw !== 'object' || raw === null) return undefined
  const { url, sha256 } = raw as Record<string, unknown>
  if (typeof url !== 'string' || !url.startsWith(`${RELEASES}download/`)) return undefined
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
    notesUrl: typeof notesUrl === 'string' && notesUrl.startsWith(RELEASES) ? notesUrl : `${RELEASES}tag/v${version}`,
    assets: { 'macos-aarch64': asset(found['macos-aarch64']), 'linux-x86_64': asset(found['linux-x86_64']) },
  }
}

const SAMPLE: Release = {
  version: '0.1.0',
  notesUrl: `${RELEASES}tag/v0.1.0`,
  assets: {
    'macos-aarch64': { url: `${RELEASES}download/v0.1.0/runola-macos-aarch64.tar.gz`, sha256: '4f'.repeat(32) },
    'linux-x86_64': { url: `${RELEASES}download/v0.1.0/runola-linux-x86_64.tar.gz`, sha256: 'a9'.repeat(32) },
  },
}

async function latestRelease(): Promise<Release | null> {
  // VITE_SAMPLE_RELEASE=1 pnpm dev shows the site as it looks once a release exists.
  if (import.meta.env.DEV && import.meta.env.VITE_SAMPLE_RELEASE === '1') return SAMPLE
  if (cached && Date.now() < cached.until) return cached.release

  let res: Response
  let manifest: unknown
  try {
    res = await fetch(MANIFEST, {
      headers: { accept: 'application/json' },
      signal: AbortSignal.timeout(2500),
      // Cloudflare's own fetch option, which the DOM's RequestInit doesn't list: keep the answer
      // at the edge, so a fresh Worker doesn't wait on GitHub before it can render a page.
      cf: { cacheEverything: true, cacheTtlByStatus: { '200-299': 300, '404': 300 } },
    } as RequestInit)
    // The timeout covers the body too, so a manifest that is cut short lands in the catch.
    if (res.ok) manifest = await res.json()
  } catch (error) {
    // GitHub is slow or down. Keep showing what was last known and ask again soon.
    console.error('Release manifest: request failed', error)
    return remember(cached?.release ?? null, RETRY_MS)
  }
  // No release yet, or the repository is still private.
  if (res.status === 404) return remember(null, FRESH_MS)
  if (!res.ok) {
    console.error(`Release manifest: GitHub answered ${res.status}`)
    return remember(cached?.release ?? null, RETRY_MS)
  }
  const release = parse(manifest)
  if (!release) console.error('Release manifest: latest.json is not in the shape the Release workflow writes')
  return remember(release, FRESH_MS)
}

function remember(release: Release | null, forMs: number) {
  cached = { until: Date.now() + forMs, release }
  return release
}

/** The latest published release, or null while there isn't one. Runs on the server. */
export const getRelease = createServerFn({ method: 'GET' }).handler(() => latestRelease())
