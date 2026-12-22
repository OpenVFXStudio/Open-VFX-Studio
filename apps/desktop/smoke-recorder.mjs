// The recording smoke: runs the built app (node build.mjs first) twice with OVS_RECORDER_SMOKE=1, each time with a
// temporary OVS home and Electron profile. Main records and checks (src/recorderSmoke.ts) and prints
// `OVS_RECORDER_SMOKE …` lines.
// 1. fake: Chromium's fake devices (--use-fake-device-for-media-stream --use-fake-ui-for-media-stream) for screen +
//    computer sound + webcam + mic. Chromium's fake flag replaces the screen and the computer's sound too, so:
// 2. real: no fake devices; the primary screen through desktopCapturer and the computer's sound through Windows
//    loopback (no webcam or mic: this machine may have none).
// Exits 0 only when every pass prints its `ok` line (OVS_RECORDER_SMOKE_PASSES=fake or =real runs one). Needs the release core (cargo build --release -p ovs) and the
// studio build (pnpm --filter studio build). ffmpeg is the one to be packed
// (.cache/ffmpeg) unless OVS_FFMPEG/OVS_FFPROBE are set. Only the Electron this script started is ever stopped.
import { spawn } from 'node:child_process'
import { existsSync, mkdtempSync, rmSync } from 'node:fs'
import { createRequire } from 'node:module'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const TIMEOUT_MS = 240_000
const exe = process.platform === 'win32' ? '.exe' : ''
const ovs = fileURLToPath(new URL(`../../target/release/ovs${exe}`, import.meta.url))
if (!existsSync(ovs)) {
  process.stderr.write(`OVS_RECORDER_SMOKE FAILED ${ovs} not found (run \`cargo build --release -p ovs\`)\n`)
  process.exit(1)
}
const electron = createRequire(import.meta.url)('electron')
const FAKE = ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream']

/** One run of the app; resolves with its verdict line (or '') and whether it passed. */
function pass(name, real) {
  const home = mkdtempSync(path.join(os.tmpdir(), 'ovs-recorder-smoke-home-'))
  const profile = mkdtempSync(path.join(os.tmpdir(), 'ovs-recorder-smoke-profile-'))
  const env = { ...process.env, OVS_RECORDER_SMOKE: '1', OVS_HOME: home }
  delete env.OVS_DESKTOP_SMOKE
  if (real) env.OVS_RECORDER_SMOKE_REAL = '1'
  else delete env.OVS_RECORDER_SMOKE_REAL
  // The ffmpeg the installer ships (a build from the workspace has none beside ovs).
  const realBin = fileURLToPath(new URL(`../../.cache/ffmpeg/${process.platform}-${process.arch}/bin`, import.meta.url))
  for (const [v, tool] of [['OVS_FFMPEG', 'ffmpeg'], ['OVS_FFPROBE', 'ffprobe']]) {
    const p = path.join(realBin, `${tool}${exe}`)
    if (!env[v] && existsSync(p)) env[v] = p
  }
  const verdict = real ? /^OVS_RECORDER_SMOKE real (ok|FAILED)/ : /^OVS_RECORDER_SMOKE (ok|FAILED)/
  process.stdout.write(`smoke-recorder: ${name} pass\n`)
  if (real) {
    process.stdout.write(
      'smoke-recorder: WARNING this pass records your real desktop (the primary screen) and the computer\'s sound for about 5 s; ' +
        'the files stay in a temporary folder that is deleted afterwards (kept only with OVS_RECORDER_SMOKE_KEEP=1 or on failure)\n',
    )
  }
  const args = [fileURLToPath(new URL('.', import.meta.url)), `--user-data-dir=${profile}`, ...(real ? [] : FAKE)]
  const child = spawn(electron, args, { env, stdio: ['ignore', 'pipe', 'pipe'] })
  let last = ''
  let buf = ''
  /** The scratch folder main made for the project (`OVS_RECORDER_SMOKE project <dir>`): main removes it on a normal
   * quit, but not when the run is stopped on timeout. */
  let project = ''
  let timedOut = false
  // The verdict line; until there is one, the last failure said.
  const see = (l) => {
    const p = /^OVS_RECORDER_SMOKE project (.+?) userData=/.exec(l)
    if (p) project = p[1]
    if (verdict.test(l)) last = l
    else if (/^OVS_RECORDER_SMOKE .*FAILED/.test(l) && !verdict.test(last)) last = l
  }
  child.stdout.setEncoding('utf8')
  child.stdout.on('data', (d) => {
    process.stdout.write(d)
    buf += d
    const lines = buf.split(/\r?\n/)
    buf = lines.pop() ?? ''
    for (const l of lines) see(l)
  })
  child.stderr.pipe(process.stderr)
  const timer = setTimeout(() => {
    timedOut = true
    process.stdout.write(`OVS_RECORDER_SMOKE FAILED no result within ${TIMEOUT_MS / 1000} s; stopping the Electron this smoke started (pid ${child.pid})\n`)
    child.kill()
  }, TIMEOUT_MS)
  return new Promise((resolve) => {
    let settled = false
    /** Once: removes the temporary folders (and, after a timeout, the project main could not remove), then resolves. */
    const settle = (exit, failure) => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      if (buf) see(buf)
      const folders = [home, profile]
      if (timedOut && project) {
        // main made `<tmp>/ovs-recorder-smoke-XXXX/<project>`; the whole scratch folder goes (it may hold a real capture).
        if (process.env.OVS_RECORDER_SMOKE_KEEP === '1') process.stdout.write(`OVS_RECORDER_SMOKE kept the project at ${project}\n`)
        else folders.push(path.dirname(project))
      }
      // The core lets go of its home once its shell is gone; a moment later the folders can go.
      setTimeout(() => {
        for (const d of folders) {
          try {
            rmSync(d, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 })
          } catch {
            process.stdout.write(`note: could not remove ${d}\n`)
          }
        }
        const ok = !failure && exit === 0 && /^OVS_RECORDER_SMOKE (real )?ok /.test(last)
        process.stdout.write(`smoke-recorder: ${name} pass: ${failure ?? `electron exited ${exit}`}; ${ok ? 'PASS' : 'FAIL'}\n`)
        resolve({ ok, line: (!failure && last) || `OVS_RECORDER_SMOKE ${real ? 'real ' : ''}FAILED ${failure ?? `no verdict (electron exited ${exit})`}` })
      }, 1500)
    }
    child.on('exit', (code, signal) => settle(code ?? signal, null))
    // Electron could not be started (or killed): no 'exit' may follow.
    child.on('error', (e) => {
      process.stdout.write(`OVS_RECORDER_SMOKE FAILED electron: ${e.message}\n`)
      settle(null, `electron could not run (${e.message})`)
    })
  })
}

// OVS_RECORDER_SMOKE_PASSES=fake or =real runs only that pass.
const only = process.env.OVS_RECORDER_SMOKE_PASSES
const results = []
if (only !== 'real') results.push(await pass('fake-device', false))
if (only !== 'fake') results.push(await pass('real screen and sound', true))
process.stdout.write(`\n${results.map((r) => r.line).join('\n')}\n`)
const ok = results.length > 0 && results.every((r) => r.ok)
process.stdout.write(`smoke-recorder: ${ok ? 'PASS' : 'FAIL'}\n`)
process.exit(ok ? 0 : 1)
