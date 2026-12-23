import { defineConfig } from 'vitest/config'
import { useTestTemp } from './scripts/test-temp.mjs'

// Every project's tests, and what they start, leave nothing in the temporary folder.
useTestTemp()

// Vitest 5 replaced vitest.workspace.ts with `test.projects`.
// Workspace packages export their TypeScript sources directly, so no build step is needed.
// The core is the Rust `ovs` binary: `contract` and `e2e` run against it (built before: tests/contract/global-setup.ts).
export default defineConfig({
  test: {
    projects: [
      'packages/project',
      'packages/scene',
      'apps/studio',
      'apps/desktop',
      'tests/e2e',
      'tests/contract',
      { test: { name: 'scripts', include: ['scripts/**/*.test.ts'] } },
    ],
  },
})
