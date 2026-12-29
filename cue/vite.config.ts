import { defineConfig } from 'vite'
import type { Plugin } from 'vite'
import react from '@vitejs/plugin-react'
import { createNetworkHandler } from './server/network.mjs'

/** Every browser that can open Cue reads woff2. The older copies would only make Producer larger. */
const oneFontFormat: Plugin = {
  name: 'cue-one-font-format', enforce: 'pre',
  transform: (code, id) => /@fontsource.*\.css/.test(id) ? code.replace(/,\s*url\([^)]*\.woff\)\s*format\('woff'\)/g, '') : undefined,
}

export default defineConfig(({ mode }) => ({
  plugins: [react(), { name: 'cue-network', configureServer(server) { server.middlewares.use(createNetworkHandler()) } }, ...(mode === 'producer' ? [oneFontFormat] : [])],
  server: { host: '0.0.0.0', strictPort: true },
  preview: { host: '0.0.0.0', strictPort: true },
  // Producer holds these files in its program, so their names stay the same.
  build: mode !== 'producer' ? {} : {
    outDir: '../crates/studio-app/cue', emptyOutDir: true, assetsInlineLimit: 0, modulePreload: false,
    rollupOptions: { output: { entryFileNames: 'assets/cue.js', inlineDynamicImports: true, assetFileNames: file => file.names.some(name => name.endsWith('.css')) ? 'assets/cue.css' : 'assets/[name][extname]' } },
  },
}))
