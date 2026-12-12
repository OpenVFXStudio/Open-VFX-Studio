import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

// Relative asset URLs are not used: core serves index.html at / and the bundle under /assets/.
export default defineConfig({
  plugins: [react()],
  build: { outDir: 'dist', emptyOutDir: true },
  // vitest runs from the repo root and picks this up through test config; tests live in vitest.config.ts.
})
