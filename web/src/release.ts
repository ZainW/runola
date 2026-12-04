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

// Each platform's archive, as the mirror names it: runola-<key>.tar.gz, or .dmg for the Mac.
const ARCHIVE: Record<AssetKey, string> = { 'macos-aarch64': 'dmg', 'linux-x86_64': 'tar.gz' }

// An asset is taken only at the one link the mirror gives that platform's archive of that version.
function asset(raw: unknown, version: string, key: AssetKey): Asset | undefined {
  if (typeof raw !== 'object' || raw === null) return undefined
  const { url, sha256 } = raw as Record<string, unknown>
  if (url !== `${RELEASES}v${version}/runola-${key}.${ARCHIVE[key]}`) return undefined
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
    assets: {
      'macos-aarch64': asset(found['macos-aarch64'], version, 'macos-aarch64'),
      'linux-x86_64': asset(found['linux-x86_64'], version, 'linux-x86_64'),
    },
  }
}

const SAMPLE: Release = {
  version: '0.1.0',
  assets: {
    'macos-aarch64': { url: `${RELEASES}v0.1.0/runola-macos-aarch64.dmg`, sha256: '4f'.repeat(32) },
    'linux-x86_64': { url: `${RELEASES}v0.1.0/runola-linux-x86_64.tar.gz`, sha256: 'a9'.repeat(32) },
  },
}

async function latestRelease(): Promise<Release | null> {
  // VITE_SAMPLE_RELEASE=1 pnpm dev shows the site as it looks once a release exists.
  if (import.meta.env.DEV && import.meta.env.VITE_SAMPLE_RELEASE === '1') return SAMPLE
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

/** The latest mirrored release, or null while there isn't one. Runs on the server. */
export const getRelease = createServerFn().handler(() => latestRelease())
