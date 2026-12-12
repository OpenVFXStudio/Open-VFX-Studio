import { defineConfig } from 'vitest/config'

// Black-box suite: talks to `$OVS_BIN` (default: the Rust release build target/release/ovs, built by
// global-setup.ts) over HTTP/WS/MCP-stdio/CLI only.
export default defineConfig({
  test: { name: 'contract', include: ['*.test.ts'], globalSetup: ['./global-setup.ts'], testTimeout: 60_000, hookTimeout: 60_000 },
})
