// Vitest globalSetup for `contract` and `e2e`: makes sure the binary under test and the scene runtime it loads exist
// before any test file (and tests/contract/harness.ts, which fails at load without them) runs.
//
// - OVS_BIN unset: `cargo build --release -p ovs` (a no-op when target/release/ovs is fresh, so a Rust change is
//   never tested against a stale binary). OVS_BIN set: used as is; the harness checks it is a real file.
// - packages/scene/dist/scene-runtime.js missing: built with packages/scene/build-runtime.mjs (P6 dev path).
import { spawnSync } from 'node:child_process'
import { existsSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..')

function run(what: string, command: string, args: string[], cwd = REPO): void {
  const r = spawnSync(command, args, { cwd, stdio: 'inherit', windowsHide: true })
  if (r.error) throw new Error(`${what}: ${r.error.message}`)
  if (r.status !== 0) throw new Error(`${what} failed (exit ${r.status})`)
}

export default function setup(): void {
  if (!process.env.OVS_BIN) run('cargo build --release -p ovs', 'cargo', ['build', '--release', '-p', 'ovs'])
  const runtime = path.join(REPO, 'packages', 'scene', 'dist', 'scene-runtime.js')
  if (!process.env.OVS_SCENE_RUNTIME && !existsSync(runtime)) run('building the scene runtime', process.execPath, [path.join(REPO, 'packages', 'scene', 'build-runtime.mjs')])
}
