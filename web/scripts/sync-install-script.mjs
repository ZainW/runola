// The site serves the release installer at /install.sh. It is scripts/get.sh from this
// repository, copied at build time so the two can't drift.
import { copyFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

const from = fileURLToPath(new URL('../../scripts/get.sh', import.meta.url))
const to = fileURLToPath(new URL('../public/install.sh', import.meta.url))
copyFileSync(from, to)
