import { defineConfig } from 'vitest/config'

export default defineConfig({
  test: { name: 'scene', environment: 'jsdom', include: ['test/**/*.test.{ts,tsx}'] },
})
