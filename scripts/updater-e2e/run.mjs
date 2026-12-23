#!/usr/bin/env node
// End-to-end checks of the in-app update on Windows, with test installers from build.mjs (their own identity), in a
// temp folder whose path has spaces and Korean (and, with --apostrophe, an apostrophe). Every program it starts runs
// from that folder with a temp OVS_HOME and user-data-dir; it never touches another OVS. At the end it uninstalls its
// installs with their own uninstaller and deletes its folders (--keep leaves them).
//   node scripts/updater-e2e/run.mjs <scenario> <old installer> <new installer> [--apostrophe] [--keep]
// Scenarios (old = the installed version, new = the update):
//   in-app        the app updates itself from a local feed (OVS_UPDATE_FEED) through the studio's own API, with an
//                 agent session's `ovs mcp` holding ovs.exe and an agent reopening OVS from app.json whenever it is
//                 closed; then a second start (what's new, retired core cleaned up, core answers)
//   two-installs  folder A is the one the registry names, the app runs from a copy in folder B: B is updated, A
//                 untouched
//   old-app       what a 0.1.5 app does (ovs.exe renamed in place to ovs.exe.old, no /D=), agents reopening OVS, then
//                 the new installer with the updater's arguments
//   early-exit    as old-app, but the new installer is stopped as soon as it starts: OVS must still start
//   heal          (old installer only) an update that gave up: ovs.exe retired, notes of a newer version; the next
//                 start puts the core back (the "update did not finish" dialog is to be seen by eye)
// The app installs the update on quit here (the Later path), not with Restart to update: after Restart to update the
// installer reopens OVS through Explorer, which does not pass on OVS_HOME, so that OVS would use the real ~/.ovs
// (app.json, session.json) of an OVS the user runs. The installer and its arguments are the same but for --force-run.
// As a guard, ~/.ovs/app.json and session.json are watched for the whole run: any change stops the run, puts them
// back and fails.
import { spawn, spawnSync } from 'node:child_process'
import { cpSync, createReadStream, existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from 'node:fs'
import http from 'node:http'
import { createRequire } from 'node:module'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const args = process.argv.slice(2).filter((a) => !a.startsWith('--'))
const flags = new Set(process.argv.slice(2).filter((a) => a.startsWith('--')))
const [scenario, oldInstaller, newInstaller] = args
const scenarios = ['in-app', 'two-installs', 'old-app', 'early-exit', 'heal']
if (process.platform !== 'win32' || !scenarios.includes(scenario) || !oldInstaller || (scenario !== 'heal' && !newInstaller)) {
  console.error(`usage (Windows): node scripts/updater-e2e/run.mjs <${scenarios.join('|')}> <old installer> <new installer> [--apostrophe] [--keep]`)
  process.exit(2)
}
for (const f of [oldInstaller, newInstaller].filter(Boolean)) {
  // Only the test identity: a real Open VFX Studio installer would update or remove the user's own install.
  if (!/^OVS-Update-Test-Setup-.+\.exe$/.test(path.basename(f)) || !existsSync(f)) throw new Error(`not a test installer from build.mjs: ${f}`)
}

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..')
const pnpmDir = path.join(repo, 'node_modules', '.pnpm')
const asar = createRequire(path.join(repo, 'package.json'))(path.join(pnpmDir, readdirSync(pnpmDir).find((d) => d.startsWith('@electron+asar@')), 'node_modules', '@electron', 'asar'))

const work = path.join(os.tmpdir(), 'ovs-updater-e2e', `${scenario}-${Date.now()}`)
// The real OVS home: must not change while this runs.
const realHome = path.join(os.homedir(), '.ovs')
const guarded = ['app.json', 'session.json'].map((n) => path.join(realHome, n))
const snapshot = () => guarded.map((f) => (existsSync(f) ? readFileSync(f) : null))
const before = snapshot()
const same = (a, b) => (a === null ? b === null : b !== null && a.equals(b))
const realHomeChanged = () => snapshot().some((b, i) => !same(before[i], b))
/** A change made by this run (not by an OVS the user runs, which may restart meanwhile): names our folder or core. */
const changedByUs = () => {
  const [app, session] = snapshot()
  const pids = new Set(mine().map((p) => p.pid))
  try {
    if (app && JSON.parse(app.toString()).command?.startsWith(work)) return true
  } catch {
    /* unreadable: not ours to judge */
  }
  try {
    if (session && pids.has(JSON.parse(session.toString()).pid)) return true
  } catch {
    /* as above */
  }
  return false
}
const putRealHomeBack = () =>
  guarded.forEach((f, i) => {
    if (before[i] === null) rmSync(f, { force: true })
    else writeFileSync(f, before[i])
  })
const leaf = flags.has('--apostrophe') ? "Josh's OVS Update Test" : 'OVS Update Test'
const instA = path.join(work, '설치 폴더 A', leaf)
const inst = path.join(work, '설치 폴더', leaf)
const home = path.join(work, 'ovs home')
const ud = path.join(work, 'user data')
mkdirSync(home, { recursive: true })
const env = { ...process.env, OVS_HOME: home, OVS_SECRETS: 'memory', OVS_UPDATE_FEED: 'http://127.0.0.1:9/' }
const res = (dir) => path.join(dir, 'resources')
const appExe = (dir) => path.join(dir, 'Open VFX Studio.exe')
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const log = (...a) => console.log(new Date().toISOString().slice(11, 23), ...a)
let failed = 0
const check = (ok, what) => {
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${what}`)
  if (!ok) failed++
}

const psq = (s) => s.replace(/'/g, "''")
const ps = (cmd) => spawnSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', `[Console]::OutputEncoding=[Text.Encoding]::UTF8; ${cmd}`], { encoding: 'utf8' }).stdout.trim()
/** Processes running from the work folder (only ours). */
const mine = () =>
  ps(`Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith('${psq(work)}\\') } | ForEach-Object { "$($_.ProcessId)|$($_.ExecutablePath)" }`)
    .split(/\r?\n/)
    .filter(Boolean)
    .map((l) => ({ pid: Number(l.split('|')[0]), exe: l.split('|')[1] }))
const stopMine = () => {
  for (const p of mine()) ps(`Stop-Process -Id ${p.pid} -Force -ErrorAction SilentlyContinue`)
}
const registryLocation = () =>
  ps(`Get-ChildItem HKCU:\\Software | Where-Object { (Get-ItemProperty $_.PSPath).ShortcutName -eq 'OVS Update Test' } | ForEach-Object { (Get-ItemProperty $_.PSPath).InstallLocation }`)
const version = (dir) => {
  try {
    asar.uncacheAll() // it keeps each archive's header: an update replaces the archive
    return JSON.parse(asar.extractFile(path.join(res(dir), 'app.asar'), 'package.json').toString()).version
  } catch {
    return null
  }
}
const versionOf = (installer) => /OVS-Update-Test-Setup-(.+)\.exe$/.exec(path.basename(installer))[1]
const ovsFiles = (dir) => (existsSync(res(dir)) ? readdirSync(res(dir)).filter((n) => n.startsWith('ovs')).sort() : [])
const retired = () => (existsSync(path.join(ud, 'retired-core')) ? readdirSync(path.join(ud, 'retired-core')) : [])
// /D= must be last and unquoted: the arguments go verbatim.
const install = (installer, dir) => spawnSync(installer, [`/S /D=${dir}`], { windowsVerbatimArguments: true, env }).status
const startApp = (dir, extra = [], appEnv = env) => {
  if (!dir.startsWith(work)) throw new Error('not our app')
  const c = spawn(appExe(dir), [`--user-data-dir=${ud}`, ...extra], { env: appEnv, stdio: 'ignore', detached: true })
  c.unref()
}
const holdCore = (dir) => {
  // An agent session's `ovs mcp`: keeps ovs.exe in use.
  const c = spawn(path.join(res(dir), 'ovs.exe'), ['mcp'], { env, stdio: ['pipe', 'ignore', 'ignore'] })
  c.stdin.write('{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"e2e","version":"1"}}}\n')
  c.exitedAt = null
  c.on('exit', () => (c.exitedAt = Date.now()))
  return c
}
/**
 * An agent reopening OVS from app.json whenever it finds it closed (open_ovs in spawn_core.rs). Each reopening is
 * kept with the version it found installed; it opens CDP on cdpPort + 1.
 */
function relauncher(appEnv = env) {
  let on = true
  const reopens = []
  ;(async () => {
    while (on) {
      try {
        const cmd = JSON.parse(readFileSync(path.join(home, 'app.json'), 'utf8')).command
        if (cmd.startsWith(work) && existsSync(cmd) && !mine().some((p) => p.exe === cmd)) {
          reopens.push({ t: Date.now(), version: version(path.dirname(cmd)) })
          spawn(cmd, [`--user-data-dir=${ud}`, `--remote-debugging-port=${cdpPort + 1}`], { env: appEnv, stdio: 'ignore', detached: true }).unref()
          log('agent reopened OVS from app.json')
        }
      } catch {
        /* no app.json */
      }
      await sleep(700)
    }
  })()
  return { stop: () => (on = false), reopens: () => reopens }
}
const cdpPort = Number(process.env.OVS_E2E_CDP_PORT ?? 9361)
async function studioPage(port = cdpPort) {
  for (let i = 0; i < 120; i++) {
    try {
      const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json()
      const p = list.find((t) => t.type === 'page' && t.url.startsWith('http://127.0.0.1') && !t.url.includes('view=recorder'))
      if (p) return p
    } catch {
      /* not up yet */
    }
    await sleep(500)
  }
  throw new Error('no studio page on CDP')
}
async function evaluate(p, expression) {
  const ws = new WebSocket(p.webSocketDebuggerUrl)
  await new Promise((ok, no) => {
    ws.onopen = ok
    ws.onerror = no
  })
  const out = await new Promise((ok) => {
    ws.onmessage = (m) => ok(JSON.parse(m.data))
    ws.send(JSON.stringify({ id: 1, method: 'Runtime.evaluate', params: { expression, returnByValue: true, awaitPromise: true } }))
  })
  ws.close()
  return out.result?.result?.value
}
const health = (p) => evaluate(p, "fetch('/api/health', { headers: { authorization: 'Bearer ' + sessionStorage.getItem('ovs.token') } }).then(r => r.ok)")
function feedServer(dir) {
  const server = http.createServer((q, s) => {
    const f = path.join(dir, path.basename(decodeURIComponent(new URL(q.url, 'http://x').pathname)))
    if (!existsSync(f) || statSync(f).isDirectory()) return s.writeHead(404).end()
    s.writeHead(200, { 'content-length': statSync(f).size })
    createReadStream(f).pipe(s)
  })
  return new Promise((ok) => server.listen(0, '127.0.0.1', () => ok(server)))
}
async function waitForInstaller(timeoutMs = 180_000) {
  const t0 = Date.now()
  let seen = false
  while (Date.now() - t0 < timeoutMs) {
    const running = ps(`@(Get-Process | Where-Object { $_.ProcessName -like 'OVS-Update-Test-Setup*' }).Count`) !== '0'
    if (running) seen = true
    if (seen && !running) break
    await sleep(500)
  }
  return seen
}
/** Updates through the studio's own API, as Restart to update does (electron-updater's own installer arguments). */
async function updateInApp(dir, feedDir, hold) {
  const server = await feedServer(feedDir)
  const appEnv = { ...env, OVS_UPDATE_FEED: `http://127.0.0.1:${server.address().port}/` }
  startApp(dir, [`--remote-debugging-port=${cdpPort}`], appEnv)
  const p = await studioPage()
  await sleep(1000)
  const mcp = hold ? holdCore(dir) : null
  const agent = relauncher(appEnv)
  await evaluate(p, 'ovsDesktop.updates.check()')
  let state = ''
  for (let i = 0; i < 240 && !state.includes('"ready"'); i++) {
    await sleep(500)
    state = (await evaluate(p, 'JSON.stringify(ovsDesktop.updates.get().state)')) ?? ''
  }
  log('update state', state)
  // Quit: the updater installs on quit (autoInstallOnAppQuit), without reopening OVS (see the top of this file).
  const tQuit = Date.now()
  const browser = await (await fetch(`http://127.0.0.1:${cdpPort}/json/version`)).json()
  const ws = new WebSocket(browser.webSocketDebuggerUrl)
  await new Promise((ok) => (ws.onopen = ok))
  ws.send(JSON.stringify({ id: 1, method: 'Browser.close' }))
  await sleep(500)
  ws.close()
  const seen = await waitForInstaller()
  await sleep(4000)
  agent.stop()
  server.close()
  return { seen, mcp, reopens: agent.reopens(), tQuit }
}
const feedFolder = (installer) => {
  const dir = path.dirname(path.resolve(installer))
  if (!existsSync(path.join(dir, 'latest.yml'))) throw new Error(`no latest.yml next to ${installer}`)
  return dir
}

const sleepSync = (ms) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms)
/**
 * Stops what this run started, uninstalls its installs with their own uninstaller (with the temp OVS_HOME) and deletes
 * its folders. On every way out: the end of the run (unless --keep), the guard, Ctrl+C. A test install left registered
 * is removed the next time any test build is installed, or by hand (README).
 */
let cleanedUp = false
function cleanUp() {
  if (cleanedUp) return
  cleanedUp = true
  stopMine()
  sleepSync(2000)
  for (const dir of [inst, instA]) {
    const un = existsSync(dir) ? readdirSync(dir).find((n) => n.startsWith('Uninstall')) : null
    if (un) spawnSync(path.join(dir, un), [`/S _?=${dir}`], { windowsVerbatimArguments: true, env })
  }
  rmSync(work, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 })
  for (const d of [path.join(process.env.APPDATA, 'ovs-update-test'), path.join(process.env.LOCALAPPDATA, 'ovs-update-test-updater')]) rmSync(d, { recursive: true, force: true })
}
for (const signal of ['SIGINT', 'SIGTERM', 'SIGBREAK']) {
  process.on(signal, () => {
    console.log(`stopped (${signal}): cleaning up`)
    if (!cleanedUp && realHomeChanged() && changedByUs()) putRealHomeBack()
    cleanUp()
    process.exit(130)
  })
}
const watch = setInterval(() => {
  if (!realHomeChanged()) return
  // Any change stops the run. Only a change that names this run's folder or core is put back: the user's own OVS
  // may have restarted meanwhile, and its new session must stay.
  const ours = changedByUs()
  console.log(`FAIL  the real ~/.ovs (app.json or session.json) changed${ours ? ' (by this run): putting them back' : ' (not by this run: left as is)'}; stopping`)
  stopMine()
  if (ours) putRealHomeBack()
  cleanUp()
  process.exit(3)
}, 300)
try {
  log('work folder', work)
  if (scenario === 'in-app') {
    check(install(oldInstaller, inst) === 0, 'old version installed')
    const { seen, mcp, reopens, tQuit } = await updateInApp(inst, feedFolder(newInstaller), true)
    check(seen, 'the app ran the installer')
    check(version(inst) === versionOf(newInstaller), `installed version is the new one (${version(inst)})`)
    check(ovsFiles(inst).join() === 'ovs.exe', `resources has ovs.exe (${ovsFiles(inst).join(', ')})`)
    check(mcp.exitedAt === null, "the agent session's ovs mcp kept running")
    check(retired().length === 1, `the old core was moved out to retired-core (${retired().join(', ')})`)
    const early = reopens.filter((r) => r.t >= tQuit && r.version !== versionOf(newInstaller))
    check(early.length === 0, `no agent reopened OVS before its files were replaced (app.json set aside; ${reopens.length} reopening(s) after)`)
    check(registryLocation() === inst, 'registry names the install folder')
    // The first start after the update shows what's new: the agent's reopening if there was one, else ours.
    const reopenedNow = mine().some((x) => x.exe === appExe(inst))
    if (!reopenedNow) startApp(inst, [`--remote-debugging-port=${cdpPort}`])
    const p = await studioPage(reopenedNow ? cdpPort + 1 : cdpPort)
    await sleep(3000)
    const info = JSON.parse(await evaluate(p, 'JSON.stringify(ovsDesktop.updates.get())'))
    check(info.whatsNew?.version === versionOf(newInstaller), "second start shows what's new")
    check((await health(p)) === true, 'the core answers')
    check(retired().length === 1, 'the retired core stays while the agent session still runs it')
    // The session restarts its ovs mcp; the next start removes the retired core.
    mcp.kill()
    stopMine()
    await sleep(2000)
    startApp(inst, [`--remote-debugging-port=${cdpPort}`])
    const again = await studioPage()
    await sleep(3000)
    check((await health(again)) === true, 'started again, the core answers')
    check(retired().length === 0, 'then the retired core is cleaned up')
  } else if (scenario === 'two-installs') {
    // A second install would uninstall the first (electron-builder): A is installed, B is a copy of it.
    check(install(oldInstaller, instA) === 0, 'old version installed in A (the registry names A)')
    cpSync(instA, inst, { recursive: true })
    check(registryLocation() === instA, 'registry names A')
    const filesA = readdirSync(instA, { recursive: true }).length
    const { seen } = await updateInApp(inst, feedFolder(newInstaller), true)
    check(seen, 'the app ran the installer')
    check(version(inst) === versionOf(newInstaller), `B is updated (${version(inst)})`)
    check(version(instA) === versionOf(oldInstaller), `A is untouched (${version(instA)})`)
    check(existsSync(instA) && readdirSync(instA, { recursive: true }).length === filesA, 'A keeps all its files')
    check(registryLocation() === inst, 'registry now names B')
  } else if (scenario === 'old-app' || scenario === 'early-exit') {
    check(install(oldInstaller, inst) === 0, 'old version installed')
    writeFileSync(path.join(home, 'app.json'), JSON.stringify({ command: appExe(inst), args: [] }))
    const mcp = holdCore(inst)
    await sleep(1500)
    renameSync(path.join(res(inst), 'ovs.exe'), path.join(res(inst), 'ovs.exe.old')) // what the 0.1.5 app does
    if (scenario === 'old-app') {
      const agent = relauncher()
      await sleep(3000)
      const t0 = Date.now()
      const code = spawnSync(newInstaller, ['--updated /S'], { windowsVerbatimArguments: true, env }).status
      agent.stop()
      log(`installer exit ${code} after ${Math.round((Date.now() - t0) / 1000)} s`)
      check(code === 0, 'installer finished')
      check(version(inst) === versionOf(newInstaller), `installed version is the new one (${version(inst)})`)
      check(existsSync(path.join(res(inst), 'ovs.exe')), 'resources has ovs.exe')
      check(mcp.exitedAt === null, "the agent session's ovs mcp kept running")
    } else {
      // Stopped right after it starts: its first step copies the core back.
      const c = spawn(newInstaller, ['--updated /S'], { windowsVerbatimArguments: true, env, stdio: 'ignore' })
      const t0 = Date.now()
      while (!existsSync(path.join(res(inst), 'ovs.exe')) && Date.now() - t0 < 20_000) await sleep(20)
      ps(`Stop-Process -Id ${c.pid} -Force -ErrorAction SilentlyContinue`)
      log(`installer stopped after ${Date.now() - t0} ms`)
      await sleep(1500)
      check(existsSync(path.join(res(inst), 'ovs.exe')), 'resources has ovs.exe again')
      check(version(inst) === versionOf(oldInstaller), 'the old version is still installed')
      startApp(inst, [`--remote-debugging-port=${cdpPort}`])
      const p = await studioPage()
      await sleep(3000)
      check((await health(p)) === true, 'OVS starts and its core answers')
    }
    mcp.kill()
  } else if (scenario === 'heal') {
    check(install(oldInstaller, inst) === 0, 'installed')
    mkdirSync(path.join(ud, 'retired-core'), { recursive: true })
    renameSync(path.join(res(inst), 'ovs.exe'), path.join(ud, 'retired-core', 'ovs-20261217-120000-000.exe'))
    writeFileSync(path.join(ud, 'updates.json'), JSON.stringify({ auto: false, beta: false, notes: { version: '99.0.0', notes: 'x' }, reopen: null }))
    startApp(inst, [`--remote-debugging-port=${cdpPort}`])
    const p = await studioPage()
    await sleep(3000)
    check(ovsFiles(inst).join() === 'ovs.exe', 'ovs.exe was put back')
    check((await health(p)) === true, 'the core answers')
    check(retired().length === 0, 'the retired copy was cleaned up')
    log('look: a dialog "The update did not finish" (Try again / Later) should be open')
    await sleep(3000)
  }
} catch (e) {
  console.log('FAIL ', e instanceof Error ? e.message : String(e))
  failed++
} finally {
  clearInterval(watch)
  const changed = realHomeChanged()
  check(!changed, 'the real ~/.ovs app.json and session.json are byte-identical to before the run')
  if (changed && changedByUs()) putRealHomeBack()
  if (flags.has('--keep')) {
    stopMine()
    console.log(`kept: ${work} (still installed and registered; remove it as the README says)`)
  } else {
    cleanUp()
    check(registryLocation() === '', 'test registry entry removed')
  }
  console.log(failed ? `${failed} check(s) failed` : 'all checks passed')
  process.exit(failed ? 1 : 0)
}
