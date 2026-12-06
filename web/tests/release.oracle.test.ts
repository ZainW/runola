/*
This oracle owns the download links the site takes from the release manifest, checked on what
`getRelease()` returns for the `latest.json` in the RELEASES bucket, and the `/releases/*` route
that serves those links. It owns `src/release.ts` and `src/routes/releases/$.tsx`.

```ts
getRelease() // → { version: '0.3.1', assets: { 'macos-aarch64': { url: '…/releases/v0.3.1/runola-macos-aarch64.dmg', sha256 }, … } }
getRelease() // → that platform left out, when its link is anything but its own archive of that version
getRelease() // → null, logged, when latest.json is not JSON or has no x.y.z version or no assets object
getRelease() // → null, not logged, when nothing has been mirrored yet
GET /releases/v0.3.1/runola-macos-aarch64.dmg // → 200, application/x-apple-diskimage, immutable
GET /releases/anything-else // → 404, bucket not read
```

A link that merely starts with `https://runola.wania.app/releases/v` looks safe and is not: the
route 404s `…/v0.3.1/runola-linux-x86_64.zip`, and happily serves the Linux tarball behind the
Mac's button, or 0.3.0's archive under "Version 0.3.1" with 0.3.1's checksum beside it.

Three parts make the rule. The mirror: `scripts/mirror-release.sh` copies a release into the
bucket and rewrites each asset's link to `https://runola.wania.app/releases/v<version>/<name>`,
where the name is `runola-<platform>.tar.gz`, or `.dmg` for the Mac (lines 43 and 66-67). The page:
the manifest "ends up in links on the page, so nothing is taken from it unchecked"
(`release.ts:28`). The route: it serves `latest.json` and, per version, the archives and the
signed manifest with its signature, and "nothing else in the bucket is served" (`$.tsx:1-6`).

Exact links: for every manifest, each asset `getRelease` returns has exactly its mirrored link
and a 64-character lowercase hex `sha256`; any other asset is left out, and the other platform
is unaffected. Every link is served: for every asset `getRelease` returns, the route serves that
key with the content type the mirror uploaded it with. Round trip with the mirror: for every
x.y.z version and pair of checksums, the workflow's manifest (`release.yml`, "Manifest") put
through the mirror's own jq filter comes back with the same version and checksums, the mirrored
links, and no release-notes link. Untrusted input: for every JSON value in `latest.json`,
`getRelease` returns and never throws; it returns null and logs when the manifest is not JSON,
its `version` is not `major.minor.patch` (the workflow's `^[0-9]+\.[0-9]+\.[0-9]+$`), or its
`assets` is not an object, and returns null quietly while the bucket has no `latest.json`; it
logs nothing for a usable manifest; `notesUrl` is kept only when it starts with `https://`. The
dev sample: with `VITE_SAMPLE_RELEASE=1` in development, `getRelease` returns a release with both
platforms that the exact-links law accepts, so the preview looks like a real release. Route
allow-list: for every key, the route answers 404 without reading the bucket unless the key is
`latest.json`, `v<x.y.z>/latest.json`, `v<x.y.z>/latest.json.sig` or
`v<x.y.z>/runola-<platform>.(tar.gz|dmg)`, a platform being lowercase letters, digits, `-` and
`_`; a served file carries its stored size and etag; the root `latest.json` is cached for 300
seconds and everything else is immutable.

The model rebuilds each expected link from the mirror's rule and the manifest's version, never
from `SITE_URL` or the route's pattern. Manifest histories pick, per platform, one way a link can
go wrong (another platform's archive, another version, another extension, `..`, a query, another
host, the manifest itself, GitHub's link, or a random path under `/releases/v`) and one way a
checksum can, and whether an asset carries extra fields; a constructed history enters each
kind of link and each kind of bad checksum. The driver puts the manifest in a stand-in
bucket, calls `getRelease`, counts `console.error`, then requests every returned link from the
real route. The round trip runs `jq` with the filter read from `mirror-release.sh` itself.

Limits: Start's server-function transport is stubbed; `getRelease` is called in-process. A manifest whose `assets` is
an array, or whose platforms are all rejected, shows as a release with nothing to download: what
the page should do then is not decided, so only the assets are checked there. The round trip
needs `jq` on the PATH.
*/
import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { differs, oracleProperty, pass, violation, type Observation } from '@tanstack/oracles'
import fc from 'fast-check'
import { vi } from 'vitest'
import { env } from 'cloudflare:workers'
import { getRelease } from '../src/release'
import { Route } from '../src/routes/releases/$'

// ---- The mirror's rule (scripts/mirror-release.sh), stated without production's code ----

const SITE = 'https://runola.wania.app' // mirror-release.sh: SITE="https://runola.wania.app/releases"
const PLATFORMS = ['macos-aarch64', 'linux-x86_64'] as const
type Platform = (typeof PLATFORMS)[number]
// mirror-release.sh:42: "runola-<key>.tar.gz, or .dmg for the Mac".
const EXT: Record<Platform, string> = { 'macos-aarch64': 'dmg', 'linux-x86_64': 'tar.gz' }
const other = (p: Platform): Platform => (p === 'macos-aarch64' ? 'linux-x86_64' : 'macos-aarch64')
const mirroredLink = (version: string, p: Platform) => `${SITE}/releases/v${version}/runola-${p}.${EXT[p]}`
// release.yml, "Pick the version": the only versions a release can have.
const isVersion = (v: unknown): v is string => typeof v === 'string' && /^[0-9]+\.[0-9]+\.[0-9]+$/.test(v)
// sha256sum's output, which the workflow writes.
const isSha = (s: unknown) => typeof s === 'string' && /^[0-9a-f]{64}$/.test(s)
const isObject = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null
// The content type mirror-release.sh uploads each kind of file with.
const UPLOADED_TYPE: Array<[string, string]> = [
  ['.dmg', 'application/x-apple-diskimage'],
  ['.tar.gz', 'application/gzip'],
]

// ---- The stand-in bucket and the real route ----

type Stored = { json?: () => Promise<unknown>; body: string; size: number; httpEtag: string }
const bucket = env as { RELEASES: { get: (key: string) => Promise<Stored | null> } }
type RouteGet = (ctx: { params: { _splat?: string } }) => Promise<Response>
// Read per request, so a route module that lost its handler fails the history instead of the file.
const GET: RouteGet = (ctx) => (Route.options.server as unknown as { handlers: { GET: RouteGet } }).handlers.GET(ctx)

/** Runs `getRelease` against a bucket whose `latest.json` is `manifest`, counting console.error. */
async function release(manifest: { json: unknown } | 'not json' | 'absent', observe: (c: string, v: unknown) => void) {
  const reads: string[] = []
  bucket.RELEASES = {
    get: async (key) => {
      reads.push(key)
      if (key !== 'latest.json') return { body: 'archive', size: 7, httpEtag: '"e"' }
      if (manifest === 'absent') return null
      return {
        body: '',
        size: 0,
        httpEtag: '"m"',
        json: async () => {
          if (manifest === 'not json') throw new SyntaxError('Unexpected token')
          return structuredClone(manifest.json)
        },
      }
    },
  }
  let logged = 0
  const error = console.error
  console.error = () => void logged++
  try {
    const result = await getRelease()
    // Absent and undefined fields are the same to the page.
    observe('release', result === null ? null : result === undefined ? 'undefined' : JSON.parse(JSON.stringify(result)))
  } catch (e) {
    observe('threw', String(e))
  } finally {
    console.error = error
  }
  observe('logged', logged > 0)
}

/** Requests each returned link from the real route, as a browser following it would. */
async function follow(observed: unknown, observe: (c: string, v: unknown) => void) {
  if (!isObject(observed) || !isObject(observed.assets)) return
  for (const p of PLATFORMS) {
    const a = observed.assets[p]
    if (!isObject(a) || typeof a.url !== 'string') continue
    const link = a.url
    const url = new URL(link)
    if (url.origin !== SITE || !url.pathname.startsWith('/releases/')) {
      observe('served', { link, status: 'not on this site' })
      continue
    }
    let key: string
    try {
      key = decodeURIComponent(url.pathname.slice('/releases/'.length))
    } catch {
      // A malformed escape never reaches the route: the router cannot decode it either.
      observe('served', { link, status: 'malformed escape' })
      continue
    }
    try {
      const res = await GET({ params: { _splat: key } })
      observe('served', { link, status: res.status, type: res.headers.get('content-type') })
    } catch (e) {
      observe('served', { link, status: `route threw: ${String(e)}` })
    }
  }
}

// ---- Manifest histories ----

const URL_KINDS = [
  'exact', 'otherPlatform', 'otherVersion', 'swappedExt', 'wrongExt', 'traversal', 'query', 'fragment',
  'http', 'otherHost', 'manifest', 'trailing', 'upper', 'github', 'nonString', 'missing',
] as const
type UrlSpec = (typeof URL_KINDS)[number] | { free: string }
const SHA_KINDS = ['ok', 'upper', 'short', 'long', 'nonhex', 'number', 'missing'] as const
type AssetSpec = { url: UrlSpec; sha: (typeof SHA_KINDS)[number]; hex: string; more: boolean } | 'absent' | 'notObject'
// Near the workflow's version pattern, on both sides of it ('00.3.1' matches it).
const VERSION_EDGES = ['v0.3.1', '0.3', '0.3.1.4', '0.3.1-rc.1', ' 0.3.1', '0.3.1\n', '١.٢.٣', '', '0..1', '00.3.1'] as const
type VersionSpec = readonly [number, number, number] | string | number | null
// Release-notes links on both sides of the https:// prefix.
const NOTES = ['none', 'https', 'http', 'number', 'https:x', 'https:/x', 'HTTPS://x', 'httpsx', ' https://x', 'https://'] as const
type ManifestSpec =
  | {
      kind: 'manifest'
      version: VersionSpec
      notes: (typeof NOTES)[number]
      assets: { mac: AssetSpec; linux: AssetSpec; extra: boolean } | 'null' | 'array' | 'string' | 'missing'
    }
  | { kind: 'notJson' }
  | { kind: 'absent' }
  | { kind: 'json'; value: fc.JsonValue }

const hex64 = fc.string({ unit: fc.constantFrom(...'0123456789abcdef'), minLength: 64, maxLength: 64 })
const assetSpec: fc.Arbitrary<AssetSpec> = fc.oneof(
  { weight: 8, arbitrary: fc.record({
    url: fc.oneof({ weight: 4, arbitrary: fc.constantFrom(...URL_KINDS) }, fc.record({ free: fc.string({ maxLength: 12 }) })),
    sha: fc.oneof({ weight: 4, arbitrary: fc.constant('ok' as const) }, fc.constantFrom(...SHA_KINDS)),
    hex: hex64,
    more: fc.boolean(),
  }) },
  fc.constantFrom('absent' as const, 'notObject' as const),
)
const versionSpec: fc.Arbitrary<VersionSpec> = fc.oneof(
  { weight: 6, arbitrary: fc.tuple(fc.nat(30), fc.nat(30), fc.nat(300)) },
  fc.constantFrom<VersionSpec>(...VERSION_EDGES, 3, null),
  fc.string({ maxLength: 8 }),
)
const manifestSpec: fc.Arbitrary<ManifestSpec> = fc.oneof(
  { weight: 10, arbitrary: fc.record({
    kind: fc.constant('manifest' as const),
    version: versionSpec,
    notes: fc.constantFrom(...NOTES),
    assets: fc.oneof(
      { weight: 8, arbitrary: fc.record({ mac: assetSpec, linux: assetSpec, extra: fc.boolean() }) },
      fc.constantFrom('null' as const, 'array' as const, 'string' as const, 'missing' as const),
    ),
  }) },
  fc.record({ kind: fc.constant('notJson' as const) }),
  fc.record({ kind: fc.constant('absent' as const) }),
  fc.record({ kind: fc.constant('json' as const), value: fc.jsonValue({ maxDepth: 2 }) }),
)

type ManifestPlan = { spec: ManifestSpec; manifest: { json: unknown } | 'not json' | 'absent' }

const versionText = (v: VersionSpec): unknown => (Array.isArray(v) ? v.join('.') : v)

function link(kind: UrlSpec, p: Platform, v: string): unknown {
  const exact = mirroredLink(v, p)
  const dir = `${SITE}/releases/v${v}/`
  if (typeof kind === 'object') return `${SITE}/releases/v${kind.free}`
  switch (kind) {
    case 'exact': return exact
    case 'otherPlatform': return mirroredLink(v, other(p))
    case 'otherVersion': return mirroredLink(v === '9.9.9' ? '9.9.8' : '9.9.9', p)
    case 'swappedExt': return `${dir}runola-${p}.${EXT[other(p)]}`
    case 'wrongExt': return `${dir}runola-${p}.zip`
    case 'traversal': return `${dir}../../runola-${p}.${EXT[p]}`
    case 'query': return `${exact}?x=1`
    case 'fragment': return `${exact}#top`
    case 'http': return exact.replace('https:', 'http:')
    case 'otherHost': return exact.replace('runola.wania.app', 'runola.wania.app.example.com')
    case 'manifest': return `${dir}latest.json`
    case 'trailing': return `${exact}/`
    case 'upper': return `${dir}Runola-${p}.${EXT[p]}`
    case 'github': return `https://github.com/ZainW/runola/releases/download/v${v}/runola-${p}.${EXT[p]}`
    case 'nonString': return 42
    case 'missing': return undefined
  }
}

function sha(kind: (typeof SHA_KINDS)[number], hex: string): unknown {
  switch (kind) {
    case 'ok': return hex
    case 'upper': return hex.toUpperCase()
    case 'short': return hex.slice(1)
    case 'long': return `${hex}0`
    case 'nonhex': return `g${hex.slice(1)}`
    case 'number': return 7
    case 'missing': return undefined
  }
}

function resolveManifest(spec: ManifestSpec): ManifestPlan {
  if (spec.kind === 'notJson') return { spec, manifest: 'not json' }
  if (spec.kind === 'absent') return { spec, manifest: 'absent' }
  if (spec.kind === 'json') return { spec, manifest: { json: spec.value } }
  const version = versionText(spec.version)
  // Links are built from the manifest's own version when it has one that can be a path.
  const v = typeof version === 'string' ? version : '0.0.0'
  const asset = (a: AssetSpec, p: Platform) =>
    a === 'absent' ? undefined : a === 'notObject' ? 'archive' : { url: link(a.url, p, v), sha256: sha(a.sha, a.hex), ...(a.more ? { size: 1 } : {}) }
  const assets =
    spec.assets === 'null' ? null
    : spec.assets === 'array' ? []
    : spec.assets === 'string' ? 'assets'
    : spec.assets === 'missing' ? undefined
    : {
        'macos-aarch64': asset(spec.assets.mac, 'macos-aarch64'),
        'linux-x86_64': asset(spec.assets.linux, 'linux-x86_64'),
        ...(spec.assets.extra ? { 'windows-x86_64': { url: `${SITE}/releases/v${v}/runola-windows-x86_64.zip`, sha256: 'ab'.repeat(32) } } : {}),
      }
  const notes = spec.notes === 'none' ? undefined : spec.notes === 'number' ? 5 : spec.notes === 'http' ? 'http://example.com' : spec.notes === 'https' ? `https://github.com/ZainW/runola/releases/tag/v${v}` : spec.notes
  return { spec, manifest: { json: JSON.parse(JSON.stringify({ version, notes_url: notes, assets })) } }
}

type ReleaseView = { version: string; notesUrl?: string; assets: Partial<Record<Platform, { url: string; sha256: string }>> }

/** What getRelease owes for the plan's manifest: null when the manifest is unusable, else the checked release. */
function expectedRelease(plan: ManifestPlan): ReleaseView | null {
  if (plan.manifest === 'not json' || plan.manifest === 'absent') return null
  const m = plan.manifest.json
  if (!isObject(m) || !isVersion(m.version) || !isObject(m.assets)) return null
  const assets: ReleaseView['assets'] = {}
  for (const p of PLATFORMS) {
    const raw = (m.assets as Record<string, unknown>)[p]
    if (isObject(raw) && raw.url === mirroredLink(m.version, p) && isSha(raw.sha256))
      assets[p] = { url: raw.url, sha256: raw.sha256 as string }
  }
  const notes = typeof m.notes_url === 'string' && m.notes_url.startsWith('https://') ? { notesUrl: m.notes_url } : {}
  return { version: m.version, ...notes, assets }
}

function manifestReached(plan: ManifestPlan): string[] {
  const s = plan.spec
  if (s.kind === 'notJson') return ['not JSON']
  if (s.kind === 'absent') return ['no release yet']
  if (s.kind === 'json') return [isObject(s.value) ? 'arbitrary JSON' : 'not an object']
  const out: string[] = []
  if (!isVersion(versionText(s.version))) out.push('bad version')
  else if (typeof s.assets !== 'object') out.push('assets not an object')
  else {
    if ([s.assets.mac, s.assets.linux].some((a) => typeof a === 'object' && a.url === 'exact' && a.sha !== 'ok')) out.push('bad checksum')
    const kinds = [s.assets.mac, s.assets.linux].map((a) => (typeof a === 'object' && a.sha === 'ok' ? a.url : 'other'))
    if (kinds.includes('exact')) out.push('exact link')
    if (kinds.includes('otherPlatform')) out.push('other-platform link')
    if (kinds.includes('otherVersion')) out.push('other-version link')
    if (kinds.includes('wrongExt')) out.push('unserved link')
    if (kinds.some((k) => k !== 'exact' && k !== 'other')) out.push('rejected link')
    if (kinds.includes('exact') && kinds.some((k) => k !== 'exact')) out.push('one platform kept')
  }
  return out
}

const ok = (url: UrlSpec, hex: string): AssetSpec => ({ url, sha: 'ok', hex, more: true })
const withVersion = (v: VersionSpec): readonly [number, number, number] => (Array.isArray(v) ? (v as [number, number, number]) : [0, 3, 1])
const hexOf = (a: AssetSpec) => (typeof a === 'object' ? a.hex : 'ab'.repeat(32))
const generatedHex = (g: ManifestSpec) => (g.kind === 'manifest' && typeof g.assets === 'object' ? [hexOf(g.assets.mac), hexOf(g.assets.linux)] : ['ab'.repeat(32), 'cd'.repeat(32)])
const manifestWith = (g: ManifestSpec, mac: UrlSpec, linux: UrlSpec): Extract<ManifestSpec, { kind: 'manifest' }> => {
  const [h1, h2] = generatedHex(g)
  return {
    kind: 'manifest',
    version: withVersion(g.kind === 'manifest' ? g.version : [0, 3, 1]),
    notes: g.kind === 'manifest' ? g.notes : 'none',
    assets: { mac: ok(mac, h1!), linux: ok(linux, h2!), extra: false },
  }
}

const MANIFEST_STATES = ['rejected link', 'no release yet', 'bad checksum', 'not an object', 'exact link', 'other-platform link', 'other-version link', 'unserved link', 'one platform kept', 'not JSON', 'bad version', 'assets not an object']
const manifestHistories = {
  arbitrary: manifestSpec,
  states: MANIFEST_STATES,
  measured: ['arbitrary JSON'],
  runs: 100,
  fixedSeeds: [1],
  constructed: [
    { name: 'both exact', enters: ['exact link'], build: (g: ManifestSpec): ManifestSpec => manifestWith(g, 'exact', 'exact') },
    { name: 'swapped platforms', enters: ['other-platform link'], build: (g: ManifestSpec): ManifestSpec => manifestWith(g, 'otherPlatform', 'otherPlatform') },
    { name: 'previous version', enters: ['other-version link', 'exact link', 'one platform kept'], build: (g: ManifestSpec): ManifestSpec => manifestWith(g, 'exact', 'otherVersion') },
    { name: 'zip archive', enters: ['unserved link', 'exact link', 'one platform kept'], build: (g: ManifestSpec): ManifestSpec => manifestWith(g, 'wrongExt', 'exact') },
    { name: 'not JSON', enters: ['not JSON'], build: (): ManifestSpec => ({ kind: 'notJson' }) },
    { name: 'nothing mirrored', enters: ['no release yet'], build: (): ManifestSpec => ({ kind: 'absent' }) },
    { name: 'null manifest', enters: ['not an object'], build: (): ManifestSpec => ({ kind: 'json', value: null }) },
    ...URL_KINDS.filter((k) => k !== 'exact').map((k) => ({ name: `link ${k}`, enters: ['rejected link', 'exact link', 'one platform kept'], build: (g: ManifestSpec): ManifestSpec => manifestWith(g, k, 'exact') })),
    ...SHA_KINDS.filter((k) => k !== 'ok').map((k) => ({ name: `checksum ${k}`, enters: ['bad checksum', 'exact link', 'one platform kept'], build: (g: ManifestSpec): ManifestSpec => { const m = manifestWith(g, 'exact', 'exact'); return { ...m, assets: { ...(m.assets as { mac: AssetSpec; linux: AssetSpec; extra: boolean }), linux: { url: 'exact', sha: k, hex: generatedHex(g)[1]!, more: false } } } } })),
    { name: 'uppercase checksum', enters: ['bad checksum', 'exact link', 'one platform kept'], build: (g: ManifestSpec): ManifestSpec => { const m = manifestWith(g, 'exact', 'exact'); return { ...m, assets: { ...m.assets as { mac: AssetSpec; linux: AssetSpec; extra: boolean }, mac: { url: 'exact', sha: 'upper', hex: 'ab'.repeat(32), more: false } } } } },
    { name: 'numeric checksum', enters: ['bad checksum', 'exact link', 'one platform kept'], build: (g: ManifestSpec): ManifestSpec => { const m = manifestWith(g, 'exact', 'exact'); return { ...m, assets: { ...m.assets as { mac: AssetSpec; linux: AssetSpec; extra: boolean }, linux: { url: 'exact', sha: 'number', hex: '00'.repeat(32), more: false } } } } },
    { name: 'v-prefixed version', enters: ['bad version'], build: (g: ManifestSpec): ManifestSpec => ({ ...manifestWith(g, 'exact', 'exact'), version: 'v0.3.1' }) },
    { name: 'assets null', enters: ['assets not an object'], build: (g: ManifestSpec): ManifestSpec => ({ ...manifestWith(g, 'exact', 'exact'), assets: 'null' }) },
  ],
}

const manifestDriver = async (plan: ManifestPlan, observe: (c: string, v: unknown) => void) => {
  const trace: Observation[] = []
  await release(plan.manifest, (c, v) => {
    trace.push({ checkpoint: c, value: v })
    observe(c, v)
  })
  await follow(trace.find((o) => o.checkpoint === 'release')?.value, observe)
}

const value = (obs: ReadonlyArray<Observation>, c: string) => obs.find((o) => o.checkpoint === c)?.value
const replaceValue = (trace: ReadonlyArray<Observation>, c: string, f: (v: unknown) => unknown) =>
  trace.map((o) => (o.checkpoint === c ? { ...o, value: f(o.value) } : o))
const threw = (obs: ReadonlyArray<Observation>) =>
  obs.some((o) => o.checkpoint === 'threw')
    ? violation('threw', `getRelease threw: ${String(value(obs, 'threw'))}`, 'no throw')
    : undefined

oracleProperty({
  id: 'release.exact-links',
  owns: ['src/release.ts'],
  law: {
    statement: 'For every manifest, each asset getRelease returns has exactly the link https://runola.wania.app/releases/v<version>/runola-<platform>.dmg for macos-aarch64 or .tar.gz for linux-x86_64, and a 64-character lowercase hex sha256; any other asset is left out, and the other platform is unaffected.',
    authority: 'scripts/mirror-release.sh:43 ("runola-<key>.tar.gz, or .dmg for the Mac") and :66-67 (links rebuilt under $SITE/$TAG); .github/workflows/release.yml matrix (the Mac archive is the DMG). Adopted by Zain Wania (GitHub ZainW), 2026-12-03.',
    limits: 'Only the assets are compared here; version, notes and null-ness belong to release.untrusted-manifest.',
  },
  histories: manifestHistories,
  resolve: resolveManifest,
  model: (plan) => expectedRelease(plan),
  reached: (plan) => manifestReached(plan),
  driver: manifestDriver,
  check: (_plan, obs, expected) => {
    if (expected === null) return threw(obs) ?? pass
    const got = value(obs, 'release')
    return threw(obs) ?? differs('release', 'exact links', isObject(got) ? got.assets : got, expected.assets) ?? pass
  },
  calibrations: [
    {
      name: 'buttons swapped',
      law: 'exact links',
      history: { constructed: 'both exact' },
      corrupt: (trace) =>
        replaceValue(trace, 'release', (r) => {
          const a = (r as ReleaseView).assets
          return { ...(r as ReleaseView), assets: { 'macos-aarch64': a['linux-x86_64'], 'linux-x86_64': a['macos-aarch64'] } }
        }),
    },
  ],
})

oracleProperty({
  id: 'release.links-served',
  owns: ['src/release.ts', 'src/routes/releases/$.tsx'],
  law: {
    statement: 'For every asset getRelease returns, the /releases/* route serves that key from the bucket with the content type mirror-release.sh uploaded it with.',
    authority: 'scripts/mirror-release.sh:56-58 (each archive is uploaded under v<version>/ with its content type). Adopted by Zain Wania (GitHub ZainW), 2026-12-03.',
    limits: 'The bucket holds every key the route asks for: what is checked is the route agreeing to serve the link, not the mirror having uploaded it.',
  },
  histories: manifestHistories,
  resolve: resolveManifest,
  // The relation's table: what each returned link must come back as.
  model: () => UPLOADED_TYPE,
  reached: (plan) => manifestReached(plan),
  driver: manifestDriver,
  check: (_plan, obs, types) => {
    const got = value(obs, 'release')
    const links = isObject(got) && isObject(got.assets) ? PLATFORMS.flatMap((p) => { const a = (got.assets as Record<string, unknown>)[p]; return isObject(a) ? [a.url as string] : [] }) : []
    const owed = links.map((l) => ({ link: l, status: 200, type: types.find(([ext]) => new URL(l).pathname.endsWith(ext))?.[1] ?? 'a file the mirror uploads' }))
    const served = obs.filter((o) => o.checkpoint === 'served').map((o) => o.value)
    return threw(obs) ?? differs('served', 'every link is served', served, owed) ?? pass
  },
  calibrations: [
    {
      name: 'a button that 404s',
      law: 'every link is served',
      history: { constructed: 'both exact' },
      corrupt: (trace) => {
        let first = true
        return trace.map((o) => (o.checkpoint === 'served' && first ? ((first = false), { ...o, value: { ...(o.value as object), status: 404 } }) : o))
      },
    },
  ],
})

oracleProperty({
  id: 'release.untrusted-manifest',
  owns: ['src/release.ts'],
  law: {
    statement: 'For every JSON value in latest.json, getRelease returns and never throws. It returns null and logs when the manifest is not JSON, its version is not major.minor.patch, or its assets is not an object; with no latest.json in the bucket it returns null and logs nothing; otherwise it returns that version, and notesUrl only when notes_url is a string starting with https://, and logs nothing.',
    authority: '.github/workflows/release.yml, "Pick the version" (^[0-9]+\\.[0-9]+\\.[0-9]+$). Adopted by Zain Wania (GitHub ZainW), 2026-12-03. The quiet null before the first release and logging only for an unusable manifest: decisions by Zain Wania (GitHub ZainW), 2026-12-03.',
    limits: 'Whether a release with no usable platform should count as no release is not decided; such a manifest is checked only for its version and notes.',
  },
  histories: manifestHistories,
  resolve: resolveManifest,
  model: (plan) => expectedRelease(plan),
  reached: (plan) => manifestReached(plan),
  driver: manifestDriver,
  check: (plan, obs, expected) => {
    const got = value(obs, 'release')
    const head = (r: unknown) => (isObject(r) ? { version: r.version, notesUrl: r.notesUrl } : r)
    return (
      threw(obs) ??
      differs('release', 'untrusted input', head(got), expected === null ? null : head(expected)) ??
      differs('logged', 'untrusted input', value(obs, 'logged'), expected === null && plan.manifest !== 'absent', 'logged when the manifest was usable or missing, or not logged when it was unusable') ??
      pass
    )
  },
  calibrations: [
    {
      name: 'silent rejection',
      law: 'untrusted input',
      history: { constructed: 'not JSON' },
      corrupt: (trace) => replaceValue(trace, 'logged', () => false),
    },
  ],
})

// ---- The dev sample ----

oracleProperty({
  id: 'release.dev-sample',
  owns: ['src/release.ts'],
  law: {
    statement: 'With VITE_SAMPLE_RELEASE=1 in development, getRelease returns a release with both platforms that the exact-links law accepts: an x.y.z version, each platform at its mirrored link of that version, with a 64-character lowercase hex sha256.',
    authority: 'src/release.ts:54 ("shows the site as it looks once a release exists"). Decision by Zain Wania (GitHub ZainW), 2026-12-03: the sample looks like a real mirrored release.',
    limits: 'Which version and checksums the sample uses is free; only its shape is checked.',
  },
  histories: { enumerated: [{ sample: '1' }], states: ['sample'] },
  label: () => 'sample release',
  // A relation: the sample owes whatever the exact-links rule owes a manifest with its own fields,
  // so the check rebuilds that from the observed release; there is nothing to predict in advance.
  model: () => null,
  reached: () => ['sample'],
  driver: async (_h, observe) => {
    vi.stubEnv('VITE_SAMPLE_RELEASE', '1')
    try {
      // Nothing is mirrored, so only the sample can make this a release.
      await release('absent', observe)
    } finally {
      vi.unstubAllEnvs()
    }
  },
  check: (_h, obs) => {
    const got = value(obs, 'release')
    const owed = isObject(got) ? expectedRelease({ spec: { kind: 'absent' }, manifest: { json: got } }) : null
    const both = owed !== null && PLATFORMS.every((p) => owed.assets[p])
    return (
      threw(obs) ??
      differs('release', 'dev sample', got, both ? owed : 'a release with both platforms at their mirrored links', 'the sample is not a release the mirror could have written') ??
      pass
    )
  },
  calibrations: [
    {
      name: 'sample without Linux',
      law: 'dev sample',
      history: { enumerated: 0 },
      corrupt: (trace) => replaceValue(trace, 'release', (r) => ({ ...(r as ReleaseView), assets: { 'macos-aarch64': (r as ReleaseView).assets['macos-aarch64'] } })),
    },
  ],
})

// ---- Round trip with the mirror ----

const MIRROR = readFileSync(new URL('../../scripts/mirror-release.sh', import.meta.url), 'utf8')
const MIRROR_FILTER = /'(del\(\.notes_url\)[^']*)'/.exec(MIRROR)?.[1]
const MIRROR_SITE = /^SITE="([^"]+)"/m.exec(MIRROR)?.[1]
if (!MIRROR_FILTER || !MIRROR_SITE) throw new Error('mirror-release.sh no longer has the jq filter and SITE this oracle runs')

type RoundTrip = { version: readonly [number, number, number]; mac: string; linux: string }

oracleProperty({
  id: 'release.mirror-round-trip',
  owns: ['src/release.ts'],
  law: {
    statement: "For every major.minor.patch version and pair of checksums, the workflow's manifest put through mirror-release.sh's jq filter comes back from getRelease with the same version and checksums, the mirrored links, and no release-notes link.",
    authority: '.github/workflows/release.yml, "Manifest" (what the workflow writes); scripts/mirror-release.sh:65-67 (how the mirror rewrites it). Adopted by Zain Wania (GitHub ZainW), 2026-12-03.',
    limits: 'Needs jq on the PATH. Only the jq rewrite is run; the uploads are not.',
  },
  histories: {
    arbitrary: fc.record({ version: fc.tuple(fc.nat(1000), fc.nat(1000), fc.nat(1000)), mac: hex64, linux: hex64 }),
    states: ['mirrored'],
    runs: 30,
    fixedSeeds: [1],
    constructed: [{ name: 'first release', enters: ['mirrored'], build: (g: RoundTrip): RoundTrip => ({ ...g, version: [0, 1, 0] }) }],
  },
  model: (h) => {
    const v = h.version.join('.')
    return { version: v, assets: { 'macos-aarch64': { url: mirroredLink(v, 'macos-aarch64'), sha256: h.mac }, 'linux-x86_64': { url: mirroredLink(v, 'linux-x86_64'), sha256: h.linux } } }
  },
  reached: () => ['mirrored'],
  driver: async (h, observe) => {
    const v = h.version.join('.')
    const gh = (name: string) => `https://github.com/ZainW/runola/releases/download/v${v}/${name}`
    // release.yml, "Manifest".
    const workflow = {
      version: v,
      notes_url: `https://github.com/ZainW/runola/releases/tag/v${v}`,
      assets: {
        'macos-aarch64': { url: gh('runola-macos-aarch64.dmg'), sha256: h.mac },
        'linux-x86_64': { url: gh('runola-linux-x86_64.tar.gz'), sha256: h.linux },
      },
    }
    const mirrored = execFileSync('jq', ['--arg', 'base', `${MIRROR_SITE}/v${v}`, MIRROR_FILTER], { input: JSON.stringify(workflow) }).toString()
    await release({ json: JSON.parse(mirrored) }, observe)
  },
  check: (_h, obs, expected) => threw(obs) ?? differs('release', 'round trip', value(obs, 'release'), expected) ?? pass,
  calibrations: [
    {
      name: 'notes link kept',
      law: 'round trip',
      history: { constructed: 'first release' },
      corrupt: (trace) => replaceValue(trace, 'release', (r) => ({ ...(r as object), notesUrl: 'https://github.com/ZainW/runola/releases/tag/v0.1.0' })),
    },
  ],
})

// ---- The route's allow-list ----

type KeySpec =
  | { kind: 'root' }
  | { kind: 'versioned'; prefix: string; version: readonly [number, number, number] | string; name: string | { platform: string; ext: string } }
  | { kind: 'free'; key: string }
type RouteHistory = { key: KeySpec; inBucket: boolean; size: number; etag: string }

const keySpec: fc.Arbitrary<KeySpec> = fc.oneof(
  fc.record({ kind: fc.constant('root' as const) }),
  { weight: 6, arbitrary: fc.record({
    kind: fc.constant('versioned' as const),
    prefix: fc.oneof({ weight: 6, arbitrary: fc.constant('') }, fc.constantFrom('/', 'releases/', 'x')),
    version: fc.oneof({ weight: 4, arbitrary: fc.tuple(fc.nat(30), fc.nat(30), fc.nat(300)) }, fc.constantFrom('1.2', 'a.b.c', '1.2.3.4', '', '1..3', '١.2.3')),
    name: fc.oneof(
      fc.constantFrom('latest.json', 'latest.json.sig', 'latest.json.sig.bak', 'latest.jsonx', 'xlatest.json'),
      { weight: 4, arbitrary: fc.record({
        platform: fc.oneof({ weight: 4, arbitrary: fc.constantFrom('macos-aarch64', 'linux-x86_64', 'x', 'a_b', '0') }, fc.string({ unit: fc.constantFrom(...'aZ0-_./ '), maxLength: 6 })),
        ext: fc.constantFrom('tar.gz', 'dmg', 'zip', 'json', 'tar', 'gz', ''),
      }) },
    ),
  }) },
  fc.record({ kind: fc.constant('free' as const), key: fc.string({ maxLength: 16 }) }),
)

function keyOf(k: KeySpec): string {
  if (k.kind === 'root') return 'latest.json'
  if (k.kind === 'free') return k.key
  const v = typeof k.version === 'string' ? k.version : k.version.join('.')
  const name = typeof k.name === 'string' ? k.name : `runola-${k.name.platform}${k.name.ext ? `.${k.name.ext}` : ''}`
  return `${k.prefix}v${v}/${name}`
}

const digits = (s: string) => s.length > 0 && [...s].every((c) => c >= '0' && c <= '9')
const platformName = (s: string) => s.length > 0 && [...s].every((c) => (c >= 'a' && c <= 'z') || digits(c) || c === '-' || c === '_')

/** The file the key names, as the route promises to serve it, or null when it is not one. */
function servedAs(key: string): { type: string; short: boolean } | null {
  if (key === 'latest.json') return { type: 'application/json', short: true }
  const slash = key.indexOf('/')
  if (slash < 0) return null
  const head = key.slice(0, slash)
  const rest = key.slice(slash + 1)
  const parts = head.slice(1).split('.')
  if (!head.startsWith('v') || parts.length !== 3 || !parts.every(digits)) return null
  if (rest === 'latest.json') return { type: 'application/json', short: false }
  if (rest === 'latest.json.sig') return { type: 'text/plain', short: false }
  for (const [ext, type] of [['.tar.gz', 'application/gzip'], ['.dmg', 'application/x-apple-diskimage']] as const)
    if (rest.startsWith('runola-') && rest.endsWith(ext) && platformName(rest.slice('runola-'.length, -ext.length)))
      return { type, short: false }
  return null
}

const cacheOf = (header: string | null) => ({
  maxAge: Number(/max-age=(\d+)/.exec(header ?? '')?.[1] ?? NaN),
  immutable: /\bimmutable\b/.test(header ?? ''),
})

oracleProperty({
  id: 'releases-route.allow-list',
  owns: ['src/routes/releases/$.tsx'],
  law: {
    statement: 'For every key, the /releases/* route answers 404 without reading the bucket unless the key is latest.json, v<x.y.z>/latest.json, v<x.y.z>/latest.json.sig or v<x.y.z>/runola-<platform>.(tar.gz|dmg), a platform being lowercase letters, digits, - and _. A served file has its stored size and etag and the type mirror-release.sh uploaded it with; the root latest.json is cached for 300 seconds and everything else is immutable.',
    authority: 'scripts/mirror-release.sh:1-14 and :53-67 (what the bucket holds: latest.json, and per version the archives, latest.json and its signature, with their types). Adopted by Zain Wania (GitHub ZainW), 2026-12-03.',
    limits: 'The platform character set is the release workflow\'s keys (macos-aarch64, linux-x86_64) generalised to the route\'s own description. The 404 body and the router\'s percent-decoding of the key are not checked.',
  },
  histories: {
    arbitrary: fc.record({ key: keySpec, inBucket: fc.boolean(), size: fc.nat(1_000_000), etag: fc.string({ unit: fc.constantFrom(...'0123456789abcdef'), minLength: 1, maxLength: 8 }) }),
    states: ['served archive', 'served manifest', 'served signature', 'served latest', 'refused', 'missing from bucket'],
    runs: 200,
    fixedSeeds: [1],
    constructed: [
      { name: 'mac archive', enters: ['served archive'], build: (g: RouteHistory): RouteHistory => ({ ...g, inBucket: true, key: { kind: 'versioned', prefix: '', version: [0, 3, 1], name: { platform: 'macos-aarch64', ext: 'dmg' } } }) },
      { name: 'linux archive', enters: ['served archive'], build: (g: RouteHistory): RouteHistory => ({ ...g, inBucket: true, key: { kind: 'versioned', prefix: '', version: [0, 3, 1], name: { platform: 'linux-x86_64', ext: 'tar.gz' } } }) },
      { name: 'signed manifest', enters: ['served manifest'], build: (g: RouteHistory): RouteHistory => ({ ...g, inBucket: true, key: { kind: 'versioned', prefix: '', version: [1, 0, 0], name: 'latest.json' } }) },
      { name: 'signature', enters: ['served signature'], build: (g: RouteHistory): RouteHistory => ({ ...g, inBucket: true, key: { kind: 'versioned', prefix: '', version: [1, 0, 0], name: 'latest.json.sig' } }) },
      { name: 'latest', enters: ['served latest'], build: (g: RouteHistory): RouteHistory => ({ ...g, inBucket: true, key: { kind: 'root' } }) },
      { name: 'zip', enters: ['refused'], build: (g: RouteHistory): RouteHistory => ({ ...g, inBucket: true, key: { kind: 'versioned', prefix: '', version: [0, 3, 1], name: { platform: 'linux-x86_64', ext: 'zip' } } }) },
      { name: 'not mirrored', enters: ['missing from bucket'], build: (g: RouteHistory): RouteHistory => ({ ...g, inBucket: false, key: { kind: 'versioned', prefix: '', version: [0, 3, 1], name: { platform: 'linux-x86_64', ext: 'tar.gz' } } }) },
    ],
  },
  // R2's httpEtag is a quoted hex digest.
  resolve: (h) => ({ ...h, key: keyOf(h.key), etag: `"${h.etag}"` }),
  model: (p) => {
    const as = servedAs(p.key)
    if (!as) return { reads: [], status: 404 }
    if (!p.inBucket) return { reads: [p.key], status: 404 }
    return { reads: [p.key], status: 200, type: as.type, length: String(p.size), etag: p.etag, cache: as.short ? { maxAge: 300, immutable: false } : { immutable: true } }
  },
  reached: (p) => {
    const as = servedAs(p.key)
    if (!as) return ['refused']
    if (!p.inBucket) return ['missing from bucket']
    if (as.short) return ['served latest']
    return [as.type === 'text/plain' ? 'served signature' : as.type === 'application/json' ? 'served manifest' : 'served archive']
  },
  driver: async (p, observe) => {
    const reads: string[] = []
    bucket.RELEASES = { get: async (key) => (reads.push(key), p.inBucket ? { body: 'stored', size: p.size, httpEtag: p.etag } : null) }
    try {
      const res = await GET({ params: { _splat: p.key } })
      const h = res.headers
      observe('response', res.status === 200
        ? { status: 200, type: h.get('content-type'), length: h.get('content-length'), etag: h.get('etag'), cache: cacheOf(h.get('cache-control')) }
        : { status: res.status })
    } catch (e) {
      observe('threw', String(e))
    }
    observe('reads', reads)
  },
  check: (_p, obs, e) => {
    const res = value(obs, 'response') as Record<string, unknown> | undefined
    const cache = res?.cache as { maxAge: number; immutable: boolean } | undefined
    const { reads, ...owed } = e
    const shown = res && 'cache' in owed ? { ...res, cache: owed.cache?.immutable ? { immutable: cache?.immutable } : cache } : res
    return (
      (obs.some((o) => o.checkpoint === 'threw') ? violation('threw', String(value(obs, 'threw')), 'allow-list') : undefined) ??
      differs('reads', 'allow-list', value(obs, 'reads'), reads, 'the bucket was read for a key the route does not serve, or not read for one it does') ??
      differs('response', 'allow-list', shown, owed) ??
      pass
    )
  },
  calibrations: [
    {
      name: 'latest cached forever',
      law: 'allow-list',
      history: { constructed: 'latest' },
      corrupt: (trace) => replaceValue(trace, 'response', (r) => ({ ...(r as object), cache: { maxAge: 31536000, immutable: true } })),
    },
  ],
})
