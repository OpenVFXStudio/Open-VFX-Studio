import { copyFileSync, existsSync, linkSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { pidAlive } from '../src/chooseCore.js'
import type { Resources } from '../src/resources.js'
import { ChildStartError, DEFAULT_STOP_GRACE_MS, startCoreChild, waitUntilReady } from '../src/spawnCore.js'

// Every process the shell spawns, so a test can show that stopping the core starts no helper (no PowerShell).
const spawned = vi.hoisted(() => [] as string[])
vi.mock('node:child_process', async (importOriginal) => {
  const real = await importOriginal<typeof import('node:child_process')>()
  const spawn = (...a: Parameters<typeof real.spawn>) => {
    spawned.push(String(a[0]))
    return (real.spawn as (...b: unknown[]) => ReturnType<typeof real.spawn>)(...a)
  }
  return { ...real, default: { ...real, spawn }, spawn }
})

const fake = fileURLToPath(new URL('./fixtures/fake-ovs.mjs', import.meta.url))
const dirs: string[] = []
const stops: (() => Promise<void>)[] = []

function tmp(name = 'ovs-spawn-'): string {
  const d = mkdtempSync(path.join(os.tmpdir(), name))
  dirs.push(d)
  return d
}
function res(dir: string, ovsBin = process.execPath): Resources {
  return {
    ovsBin,
    studioDist: path.join(dir, 'studio'),
    sceneRuntime: path.join(dir, 'scene-runtime.js'),
    chromeShell: path.join(dir, 'chrome-headless-shell', 'chrome-headless-shell.exe'),
    esbuild: path.join(dir, 'esbuild.exe'),
  }
}
/** Starts the fake core; FAKE_OVS_MODE picks its behaviour. */
async function start(home: string, mode: string, extra: Partial<Parameters<typeof startCoreChild>[1]> = {}, r = res(home)) {
  const core = await startCoreChild(r, {
    home,
    argvPrefix: [extra.argvPrefix?.[0] ?? fake],
    env: { ...process.env, FAKE_OVS_MODE: mode },
    exists: () => true,
    timeoutMs: 10_000,
    ...extra,
  })
  stops.push(core.stop)
  return core
}
const launch = (home: string) => JSON.parse(readFileSync(path.join(home, 'fake-launch.json'), 'utf8'))
const exited = (pid: number) => expect.poll(() => pidAlive(pid), { timeout: 5000 }).toBe(false)

afterEach(async () => {
  for (const s of stops.splice(0)) await s().catch(() => undefined)
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true })
})

describe('waitUntilReady', () => {
  it('asks often: the answer is there within a moment of the core being ready', async () => {
    const child = { hasExited: () => false, exited: new Promise<void>(() => undefined), stderrTail: () => '', child: {} } as never
    const at = Date.now() + 200
    let asked = 0
    await waitUntilReady(child, async () => (asked++, Date.now() >= at ? true : undefined), { name: 'x', timeoutMs: 5000 })
    // Every 15 ms (Windows' timer rounds it up): never the two or three times of a 100 ms wait.
    expect(asked).toBeGreaterThanOrEqual(5)
  })
})

describe('startCoreChild', () => {
  it('waits longer for a graceful exit than the core lets connections drain on shutdown', () => {
    const server = readFileSync(fileURLToPath(new URL('../../../crates/ovs-core/src/server.rs', import.meta.url)), 'utf8')
    const m = /pub const SHUTDOWN_DRAIN: Duration = Duration::from_secs\((\d+)\);/.exec(server)
    expect(m, 'SHUTDOWN_DRAIN in server.rs').not.toBeNull()
    const drainMs = Number(m![1]) * 1000
    expect(DEFAULT_STOP_GRACE_MS).toBeGreaterThanOrEqual(drainMs + 2000)
  })

  it('spawns `ovs core --headless --port 0` with the resource env and resolves the session', async () => {
    const home = tmp()
    const core = await start(home, 'ok')
    expect(core.session.pid).toBe(core.child.pid)
    expect(core.session.token).toBe('fake-token-123')
    const health = await fetch(`http://127.0.0.1:${core.session.port}/api/health`, { headers: { Authorization: `Bearer ${core.session.token}` } })
    expect(health.status).toBe(200)
    const l = launch(home)
    expect(l.argv).toEqual(['core', '--headless', '--port', '0', '--exit-on-stdin-eof'])
    expect(l.env).toEqual({
      OVS_HOME: home,
      OVS_STUDIO_DIST: path.join(home, 'studio'),
      OVS_SCENE_RUNTIME: path.join(home, 'scene-runtime.js'),
      OVS_CHROME: path.join(home, 'chrome-headless-shell', 'chrome-headless-shell.exe'),
      OVS_ESBUILD: path.join(home, 'esbuild.exe'),
    })
  })

  it('stop() closes the lifeline (stdin): the core exits gracefully, no helper process, session file removed', async () => {
    const home = tmp()
    const core = await start(home, 'ok')
    const pid = core.child.pid!
    expect(spawned).toContain(process.execPath) // the spy sees spawns (the fake core is run by node)
    spawned.length = 0
    const t0 = Date.now()
    await core.stop()
    await exited(pid)
    expect(Date.now() - t0).toBeLessThan(DEFAULT_STOP_GRACE_MS) // graceful, not the hard kill after the grace period
    expect(readFileSync(path.join(home, 'graceful'), 'utf8')).toBe('stdin-eof') // not a signal, on every platform
    expect(spawned).toEqual([]) // no PowerShell (or any other) helper
    expect(existsSync(path.join(home, 'session.json'))).toBe(false)
    await core.stop() // idempotent
  })

  it('the core exits by itself when its stdin closes without stop() (what a shell crash does)', async () => {
    const home = tmp()
    const core = await start(home, 'ok')
    const pid = core.child.pid!
    core.child.stdin!.destroy() // the OS closes the pipe like this when the shell process dies
    await exited(pid)
    expect(readFileSync(path.join(home, 'graceful'), 'utf8')).toBe('stdin-eof')
  })

  it('stop() kills a core that ignores the graceful request', async () => {
    const home = tmp()
    const core = await start(home, 'stubborn', { graceMs: 800 })
    const pid = core.child.pid!
    await core.stop()
    await exited(pid)
    expect(existsSync(path.join(home, 'graceful'))).toBe(false)
    expect(existsSync(path.join(home, 'session.json'))).toBe(false)
  })

  it("stop() leaves a session file that names another core's pid", async () => {
    const home = tmp()
    const core = await start(home, 'ok')
    const other = JSON.stringify({ port: 1, token: 'other', pid: 999_999 })
    writeFileSync(path.join(home, 'session.json'), other)
    await core.stop()
    expect(readFileSync(path.join(home, 'session.json'), 'utf8')).toBe(other)
  })

  it('times out with the stderr tail when health never answers, and kills the child', async () => {
    const home = tmp()
    const err = await start(home, 'nohealth', { timeoutMs: 1500 }).catch((e: unknown) => e)
    expect(err).toBeInstanceOf(ChildStartError)
    const e = err as ChildStartError
    expect(e.message).toMatch(/did not become ready within 1\.5 s/)
    expect(e.stderrTail).toContain('fake ovs: health is down')
    await exited(launch(home).pid)
    expect(existsSync(path.join(home, 'session.json'))).toBe(false)
  })

  it('fails fast with the stderr tail when the core exits during startup', async () => {
    const home = tmp()
    const t0 = Date.now()
    const err = (await start(home, 'crash', { timeoutMs: 15_000 }).catch((e: unknown) => e)) as ChildStartError
    expect(err).toBeInstanceOf(ChildStartError)
    expect(err.message).toMatch(/exited with code 3/)
    expect(err.stderrTail).toContain('fake ovs: boom, cannot bind')
    expect(Date.now() - t0).toBeLessThan(10_000)
  })

  it('works when every path has spaces and Korean characters (내 영상 프로젝트)', async () => {
    const root = path.join(tmp(), '내 영상 프로젝트', 'O V S 앱')
    mkdirSync(root, { recursive: true })
    // the "ovs" binary itself lives under the Korean path: a hard link (or copy) of node named like the real one
    const bin = path.join(root, process.platform === 'win32' ? 'ovs 코어.exe' : 'ovs 코어')
    try {
      linkSync(process.execPath, bin)
    } catch {
      copyFileSync(process.execPath, bin)
    }
    const script = path.join(root, '가짜 ovs.mjs')
    copyFileSync(fake, script)
    const home = path.join(root, '홈 폴더')
    mkdirSync(home)
    const core = await start(home, 'ok', { argvPrefix: [script] }, res(root, bin))
    expect(core.session.pid).toBe(core.child.pid)
    expect(launch(home).env).toMatchObject({ OVS_HOME: home, OVS_STUDIO_DIST: path.join(root, 'studio'), OVS_CHROME: res(root).chromeShell })
    await core.stop()
    expect(existsSync(path.join(home, 'session.json'))).toBe(false)
  })
})

