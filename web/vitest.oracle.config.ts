// The oracle files only. The site's vite.config.ts builds for the Worker with Start's and
// Cloudflare's plugins, which a Node test run cannot load, so the oracles get a config of their own.
import { fileURLToPath } from 'node:url'
import { defineConfig } from 'vitest/config'

export default defineConfig({
  resolve: {
    alias: {
      'cloudflare:workers': fileURLToPath(new URL('./tests/stubs/cloudflare-workers.ts', import.meta.url)),
      '@tanstack/react-start': fileURLToPath(new URL('./tests/stubs/react-start.ts', import.meta.url)),
    },
  },
  test: { include: ['tests/**/*.oracle.test.ts'] },
})
