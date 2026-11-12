import { cloudflare } from '@cloudflare/vite-plugin'
import stylex from '@stylexjs/unplugin'
import { tanstackStart } from '@tanstack/react-start/plugin/vite'
import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

export default defineConfig({
  server: { port: 3000 },
  ssr: { noExternal: true },
  plugins: [
    stylex.vite({ useCSSLayers: true }),
    cloudflare({ viteEnvironment: { name: 'ssr' } }),
    // Start's plugin must come before React's.
    tanstackStart(),
    react(),
  ],
})
