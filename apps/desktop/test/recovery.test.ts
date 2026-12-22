import { mkdtemp, mkdir, readFile, readdir, writeFile } from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { describe, expect, it, vi } from 'vitest'
import { appLaunch, lastProject, restartAllowed, setAppFileAside, watchProcess, writeAppFile, windowCrashReport, writeCrashReport } from '../src/recovery.js'

describe('restartAllowed', () => {
  it('restarts a dead core, but not a fourth time within a minute (a crash loop)', () => {
    const now = 1_000_000
    expect(restartAllowed([], now)).toBe(true)
    expect(restartAllowed([now - 50_000, now - 20_000], now)).toBe(true)
    expect(restartAllowed([now - 50_000, now - 20_000, now - 1_000], now)).toBe(false)
    expect(restartAllowed([now - 90_000, now - 80_000, now - 70_000], now)).toBe(true)
  })
})

describe('watchProcess', () => {
  it('calls onGone once when a reused core exits (Restart core, or a crash), and not after stop', () => {
    vi.useFakeTimers()
    try {
      let alive = true
      let gone = 0
      const stop = watchProcess(4242, () => alive, () => gone++, 1000)
      vi.advanceTimersByTime(5000)
      expect(gone).toBe(0)
      alive = false
      vi.advanceTimersByTime(1000)
      expect(gone).toBe(1)
      vi.advanceTimersByTime(5000)
      expect(gone).toBe(1)
      stop()
      let gone2 = 0
      const stop2 = watchProcess(4243, () => false, () => gone2++, 1000)
      stop2()
      vi.advanceTimersByTime(5000)
      expect(gone2).toBe(0)
    } finally {
      vi.useRealTimers()
    }
  })
})

describe('window crash reports', () => {
  it('have the core report shape and land in <home>/crashes', async () => {
    const home = await mkdtemp(path.join(os.tmpdir(), 'ovs-desk-crash-'))
    const r = windowCrashReport({ what: 'the studio window', reason: 'crashed', exitCode: -1073741819, version: '1.2.3', url: 'http://127.0.0.1:47811/?token=secret' }, new Date('2026-12-07T10:00:00Z'))
    expect(r).toMatchObject({
      kind: 'window',
      at: '2026-12-07T10:00:00.000Z',
      version: '1.2.3',
      os: process.platform === 'win32' ? 'windows' : process.platform === 'darwin' ? 'macos' : 'linux',
      message: 'The studio window closed unexpectedly (crashed).',
      seen: false,
    })
    expect(r.context).toEqual({ reason: 'crashed', exitCode: -1073741819, url: 'http://127.0.0.1:47811/' })
    // The graphics process starts again by itself: kept, but nothing the next start tells as OVS having closed.
    expect(windowCrashReport({ what: 'the graphics process', reason: 'crashed', exitCode: 1, version: '1.2.3', helper: true }).seen).toBe(true)
    const file = await writeCrashReport(home, r)
    expect(path.dirname(file)).toBe(path.join(home, 'crashes'))
    expect(JSON.parse(await readFile(file, 'utf8'))).toEqual(r)
    expect(await readdir(path.join(home, 'crashes'))).toEqual([`${r.id}.json`])
  })
})

describe('lastProject', () => {
  it('is the newest recent project that still exists', async () => {
    const home = await mkdtemp(path.join(os.tmpdir(), 'ovs-desk-recent-'))
    expect(lastProject(home)).toBeNull()
    const proj = path.join(home, 'p')
    await mkdir(proj)
    await writeFile(path.join(proj, 'project.json'), '{}')
    await writeFile(path.join(home, 'recent.json'), JSON.stringify([{ dir: path.join(home, 'gone'), name: 'Gone', openedAt: '' }, { dir: proj, name: 'P', openedAt: '' }]))
    expect(lastProject(home)).toBe(proj)
  })
})

describe('app.json (how an agent opens OVS when it is closed)', () => {
  it('records the packaged exe alone, or electron plus the app folder in dev, and writes it into the OVS home', async () => {
    expect(appLaunch({ packaged: true, execPath: 'C:\Apps\Open VFX Studio\Open VFX Studio.exe', appPath: 'C:\Apps\Open VFX Studio\resources\app.asar' })).toEqual({
      command: 'C:\Apps\Open VFX Studio\Open VFX Studio.exe',
      args: [],
    })
    const dev = appLaunch({ packaged: false, execPath: 'C:\내 폴더\electron.exe', appPath: 'C:\내 폴더\apps\desktop' })
    expect(dev).toEqual({ command: 'C:\내 폴더\electron.exe', args: ['C:\내 폴더\apps\desktop'] })
    const home = await mkdtemp(path.join(os.tmpdir(), 'ovs-desk-app-'))
    writeAppFile(home, dev)
    expect(JSON.parse(await readFile(path.join(home, 'app.json'), 'utf8'))).toEqual(dev)
  })

  it('before an update runs, app.json is set aside (agents then do not reopen OVS from the folder being replaced)', async () => {
    const home = await mkdtemp(path.join(os.tmpdir(), 'ovs-desk-app-'))
    writeAppFile(home, { command: 'C:\\Apps\\Open VFX Studio\\Open VFX Studio.exe', args: [] })
    setAppFileAside(home)
    expect((await readdir(home)).sort()).toEqual(['app.json.updating'])
    expect(() => setAppFileAside(path.join(home, 'missing'))).not.toThrow()
  })

  it('a start after an update drops the copy the installer set aside (installer.nsh: agents do not reopen OVS mid-update)', async () => {
    const home = await mkdtemp(path.join(os.tmpdir(), 'ovs-desk-app-'))
    await writeFile(path.join(home, 'app.json.updating'), '{"command":"old","args":[]}')
    writeAppFile(home, { command: 'C:\\Apps\\Open VFX Studio\\Open VFX Studio.exe', args: [] })
    expect((await readdir(home)).sort()).toEqual(['app.json'])
  })
})
