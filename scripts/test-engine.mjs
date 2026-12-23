// Runs the Python engine's unit tests (engine/tests, stdlib unittest) with the engine's own Python:
// <OVS_HOME or ~/.ovs>/engine/env. Extra arguments go to unittest (e.g. `-v`).
import { spawnSync } from 'node:child_process'
import { existsSync } from 'node:fs'
import { homedir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { useTestTemp } from './test-temp.mjs'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const home = process.env.OVS_HOME || join(homedir(), '.ovs')
const env = join(home, 'engine', 'env')
const python = process.platform === 'win32' ? join(env, 'Scripts', 'python.exe') : join(env, 'bin', 'python')

if (!existsSync(python)) {
  console.error(`No engine Python at ${python}.`)
  console.error('Install any model in OVS once (the Models tab): that sets up the engine environment. Then run this again.')
  process.exit(1)
}

useTestTemp()
// No -I: the tests import our own ovs_engine from the cwd (engine/). -s keeps user site packages out.
const r = spawnSync(python, ['-s', '-m', 'unittest', 'discover', '-s', 'tests', '-t', '.', ...process.argv.slice(2)], {
  cwd: join(root, 'engine'),
  stdio: 'inherit',
  // Nothing is written into the engine environment (it belongs to OVS, not to the tests).
  env: { ...process.env, PYTHONDONTWRITEBYTECODE: '1' },
})
if (r.error) {
  console.error(`Could not start ${python}: ${r.error.message}`)
  process.exit(1)
}
process.exitCode = r.status ?? 1
