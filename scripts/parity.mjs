#!/usr/bin/env node
// Parity gate (plan 1b, Task 15): the black-box contract suite and the e2e agent flow against the Rust `ovs` binary.
//
//   pnpm test:parity
//
// 1. `cargo build --release -p ovs`; OVS_BIN = the absolute release binary.
// 2. The golden folder in both directions: packages/project/test/rust-written.test.ts runs `cargo test -p ovs-project
//    --test all golden_folder::` (writes target/golden-out) and opens the result with the TS store.
// 3. `vitest run --project contract --project e2e` with CONTRACT_REQUIRE_MEDIA=1 (any media / Chrome / encoder skip
//    is a failure).
// 4. The same again with every temp folder (OVS homes, projects, media) under a folder named `내 영상 프로젝트`
//    (CONTRACT_TMP_ROOT; Review Focus 2).
//
// Tools: OVS_FFMPEG / OVS_FFPROBE / OVS_CHROME are used when set, else ffmpeg / ffprobe on PATH and the Chrome the core
// finds (`pnpm fetch:chrome` dev cache, else system Chrome). Nothing machine-specific is defaulted here: if a tool is
// missing the gate stops with a message naming the variable to set. Exits non-zero on any failure, after removing its
// temp folder.
import { spawnSync } from 'node:child_process'
import { existsSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const win = process.platform === 'win32'

class GateFailure extends Error {}

/** Stops the gate: thrown, so `finally` blocks (temp folder cleanup) run before the process exits. */
function fail(msg) {
  throw new GateFailure(msg)
}

function run(title, command, args, env = {}) {
  console.log(`\n=== parity: ${title}\n$ ${command} ${args.join(' ')}`)
  const r = spawnSync(command, args, { cwd: ROOT, stdio: 'inherit', env: { ...process.env, ...env }, shell: win && command === 'pnpm' })
  if (r.error) fail(`${title}: ${r.error.message}`)
  if (r.status !== 0) fail(`${title} failed (exit ${r.status})`)
}

function main() {
  // Tools first, with a clear message (the harness's strict mode would also fail, but later and per file).
  for (const [name, envVar] of [['ffmpeg', 'OVS_FFMPEG'], ['ffprobe', 'OVS_FFPROBE']]) {
    const bin = process.env[envVar] || name
    if (spawnSync(bin, ['-version'], { windowsHide: true }).status !== 0) fail(`${name} not found (${bin}); set ${envVar} to the ${name} executable`)
  }
  const sceneRuntime = path.join(ROOT, 'packages', 'scene', 'dist', 'scene-runtime.js')
  if (!existsSync(sceneRuntime)) fail(`${sceneRuntime} is missing; run \`pnpm --filter @ovs/scene build\` first`)

  run('build the Rust binary', 'cargo', ['build', '--release', '-p', 'ovs'])
  const bin = path.join(ROOT, 'target', 'release', win ? 'ovs.exe' : 'ovs')
  if (!existsSync(bin)) fail(`${bin} was not built`)
  const gate = { OVS_BIN: bin, CONTRACT_REQUIRE_MEDIA: '1' }

  run('golden folder, both directions (Rust writes target/golden-out, the TS store opens it)', 'pnpm', ['vitest', 'run', '--project', '@ovs/project', 'rust-written'])

  run('contract + e2e against the Rust core', 'pnpm', ['vitest', 'run', '--project', 'contract', '--project', 'e2e'], gate)

  const base = mkdtempSync(path.join(tmpdir(), 'ovs-parity-'))
  try {
    const korean = path.join(base, '내 영상 프로젝트')
    run(`contract + e2e with every temp folder under ${korean}`, 'pnpm', ['vitest', 'run', '--project', 'contract', '--project', 'e2e'], { ...gate, CONTRACT_TMP_ROOT: korean })
  } finally {
    rmSync(base, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
  }

  console.log('\nparity: all green against', bin)
}

try {
  main()
} catch (e) {
  console.error(`\nparity: ${e instanceof GateFailure ? e.message : (e?.stack ?? e)}`)
  process.exitCode = 1
}
