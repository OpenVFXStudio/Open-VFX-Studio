// Vitest globalSetup for `contract` and `e2e`: makes sure the binary under test and the scene runtime it loads exist
// before any test file (and tests/contract/harness.ts, which fails at load without them) runs.
//
// - OVS_BIN unset: target/release/ovs, which has to be built already and from today's source, so a Rust change is never
//   tested against a stale binary. Nothing is built here: a release build takes every core for minutes, unasked.
//   OVS_BIN set: used as is; the harness checks it is a real file.
// - packages/scene/dist/scene-runtime.js missing: built with packages/scene/build-runtime.mjs (P6 dev path).
import { spawnSync } from 'node:child_process'
import { existsSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { staleCore } from '../../apps/desktop/src/staleCore'

const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..')

function run(what: string, command: string, args: string[], cwd = REPO): void {
  const r = spawnSync(command, args, { cwd, stdio: 'inherit', windowsHide: true })
  if (r.error) throw new Error(`${what}: ${r.error.message}`)
  if (r.status !== 0) throw new Error(`${what} failed (exit ${r.status})`)
}

/** Why the core at `bin` cannot be tested, in one line, or null. */
export function notToTest(bin: string, repo: string): string | null {
  if (!existsSync(bin)) return `${bin} is not there. Build it: cargo build --release -p ovs (or set OVS_BIN to a built one)`
  const old = staleCore(bin, repo)
  return old && `${bin}: ${old} (or set OVS_BIN to a built one)`
}

export default function setup(): void {
  const no = process.env.OVS_BIN ? null : notToTest(path.join(REPO, 'target', 'release', process.platform === 'win32' ? 'ovs.exe' : 'ovs'), REPO)
  if (no) throw new Error(no)
  const runtime = path.join(REPO, 'packages', 'scene', 'dist', 'scene-runtime.js')
  if (!process.env.OVS_SCENE_RUNTIME && !existsSync(runtime)) run('building the scene runtime', process.execPath, [path.join(REPO, 'packages', 'scene', 'build-runtime.mjs')])
}
