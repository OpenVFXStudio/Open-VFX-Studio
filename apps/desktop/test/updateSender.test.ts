// The studio's window alone may check for updates, install one, and change what is kept about them.
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

const el = vi.hoisted(() => ({
  dir: '',
  on: new Map<string, (e: unknown, v?: unknown) => void>(),
  updater: new Map<string, (i: unknown) => void>(),
  check: vi.fn(async () => undefined),
}))
vi.mock('electron', () => ({
  app: { getPath: () => el.dir, getVersion: () => '0.2.0', isPackaged: false },
  BrowserWindow: { fromWebContents: (w: { of: unknown }) => w.of },
  dialog: {},
  ipcMain: { on: (c: string, f: (e: unknown, v?: unknown) => void) => el.on.set(c, f) },
}))
vi.mock('electron-updater', () => ({ default: { autoUpdater: { on: (n: string, f: (i: unknown) => void) => el.updater.set(n, f), checkForUpdates: el.check, setFeedURL: () => undefined } } }))

beforeEach(() => {
  vi.useFakeTimers()
  el.dir = mkdtempSync(path.join(tmpdir(), 'ovs-upd-'))
  vi.stubEnv('OVS_UPDATE_FEED', 'http://127.0.0.1:1/')
})
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllEnvs()
  rmSync(el.dir, { recursive: true, force: true })
})

it('another window changes nothing', async () => {
  const { startUpdates } = await import('../src/updater.js')
  const u = await import('../src/updates.js')
  const win = { webContents: { send: () => undefined } }
  const close = vi.fn()
  startUpdates(() => win as never, () => ({}) as never, () => el.dir, close)
  el.updater.get('update-downloaded')!({ version: '0.2.1', releaseNotes: '' })
  const kept = () => JSON.parse(readFileSync(path.join(el.dir, 'updates.json'), 'utf8')).beta
  const all = (of: unknown) => {
    const e = { sender: { of } }
    el.on.get(u.UPDATE_CHECK_CHANNEL)!(e)
    el.on.get(u.UPDATE_INSTALL_CHANNEL)!(e, null)
    el.on.get(u.UPDATE_PREFS_CHANNEL)!(e, { beta: true })
    el.on.get(u.UPDATE_SEEN_CHANNEL)!(e)
    return [el.check.mock.calls.length, close.mock.calls.length, kept()]
  }
  expect(all({})).toEqual([0, 0, false])
  expect(all(win)).toEqual([1, 1, true])
})
