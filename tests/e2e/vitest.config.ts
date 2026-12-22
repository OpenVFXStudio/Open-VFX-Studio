import { defineConfig } from 'vitest/config'

// Black-box end-to-end flow against `$OVS_BIN` (default: the Rust release build target/release/ovs, built
// before: tests/contract/global-setup.ts); shares tests/contract/harness.ts.
export default defineConfig({
  test: { name: 'e2e', include: ['*.test.ts'], globalSetup: ['../contract/global-setup.ts'], testTimeout: 300_000, hookTimeout: 60_000 },
})
