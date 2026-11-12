// The site serves the release installer at /install.sh. It is scripts/get.sh from this
// repository as it was at the last deploy: a change to get.sh reaches the site on the next
// `pnpm run deploy`.
import { copyFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

const from = fileURLToPath(new URL('../../scripts/get.sh', import.meta.url))
const to = fileURLToPath(new URL('../public/install.sh', import.meta.url))
copyFileSync(from, to)
