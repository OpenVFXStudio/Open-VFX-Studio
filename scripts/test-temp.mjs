// The one place where tests put their temporary files: a folder of its own for each run, `ovs-tests/<pid>-<random>` in
// the temporary folder, gone when the run ends, however its tests went. All that asks for the temporary folder in that
// process or one it starts (Rust, Node, Python, Chrome, ffmpeg, a core under test) gets this one, so no test has to
// clean up. Used by `cargo test` (cargo-run.mjs), Vitest (vitest.config.ts) and the engine's tests (test-engine.mjs).
//
// OVS_KEEP_TEST_DIRS=1 keeps the folder, to look into it; you remove it then.
import { mkdirSync, readdirSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const runs = (pid) => {
  try {
    process.kill(pid, 0)
    return true
  } catch (e) {
    return e.code === 'EPERM'
  }
}

const remove = (dir, maxRetries) => {
  try {
    rmSync(dir, { recursive: true, force: true, maxRetries, retryDelay: 100 })
  } catch {
    // Something still holds a file in it: the next run removes it.
  }
}

/** Makes this run's folder, points the process at it, and removes it when the process ends. Says where it is. */
export function useTestTemp() {
  const all = join(tmpdir(), 'ovs-tests')
  mkdirSync(all, { recursive: true })
  // Those of runs that were ended by force.
  for (const name of readdirSync(all)) {
    const pid = /^(\d+)-/.exec(name)?.[1]
    if (pid && !runs(Number(pid))) remove(join(all, name), 0)
  }
  const keep = process.env.OVS_KEEP_TEST_DIRS === '1'
  const dir = join(all, `${keep ? 'kept-' : ''}${process.pid}-${Math.random().toString(16).slice(2, 8)}`)
  mkdirSync(dir)
  for (const name of ['TMP', 'TEMP', 'TMPDIR']) process.env[name] = dir
  process.on('exit', () => (keep ? console.error(`Test files kept: ${dir}`) : remove(dir, 10)))
  return dir
}
