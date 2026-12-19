import type { Release } from './release'
import { DESCRIPTION, SITE_URL } from './site'

export const OG_IMAGE_ALT = 'Runola: jot a few lines in the meeting and get the meeting written up.'

// The SoftwareApplication block in every page's head. Only routes that have loaded the release
// add softwareVersion, so it is never a hard-coded version.
export function softwareApplication(release?: Release | null) {
  const data = {
    '@context': 'https://schema.org',
    '@type': 'SoftwareApplication',
    name: 'Runola',
    description: DESCRIPTION,
    operatingSystem: 'macOS, Linux',
    applicationCategory: 'BusinessApplication',
    url: `${SITE_URL}/`,
    downloadUrl: `${SITE_URL}/download`,
    offers: { '@type': 'Offer', price: '0', priceCurrency: 'USD' },
    ...(release ? { softwareVersion: release.version } : {}),
  }
  return { type: 'application/ld+json', children: JSON.stringify(data) }
}
