// A recording whose files could not be finished (a full disk) does not hold the next one (recorder.ts REC_FINISH).
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { afterEach, expect, it, vi } from 'vitest'
import { SourceFiles } from '../src/recordingFiles.js'
import { REC_FINISH, REC_OPEN, type IpcResult } from '../src/recorderIpc.js'
import { RecorderLink } from '../src/recorderLink.js'
import { startRecorder } from '../src/recorder.js'

const el = vi.hoisted(() => {
  const handlers = new Map<string, (...a: unknown[]) => unknown>()
  const window: Record<string, unknown> = {}
  const any = (): unknown => new Proxy(() => undefined, { get: (_t, k) => (k === 'then' ? undefined : any()), apply: () => undefined })
  Object.assign(window, { webContents: any(), on: any(), setAlwaysOnTop: any(), setContentProtection: any(), setMenuBarVisibility: any(), isDestroyed: () => false })
  const BrowserWindow = Object.assign(function () { return window }, { fromWebContents: () => window })
  return { handlers, any, BrowserWindow }
})
vi.mock('electron', () => ({
  BrowserWindow: el.BrowserWindow,
  desktopCapturer: el.any(),
  screen: el.any(),
  session: { defaultSession: el.any() },
  ipcMain: { handle: (c: string, fn: (...a: unknown[]) => unknown) => el.handlers.set(c, fn), on: () => undefined },
}))

const dir = mkdtempSync(path.join(tmpdir(), 'ovs-rec-'))
afterEach(() => {
  vi.restoreAllMocks()
  rmSync(dir, { recursive: true, force: true })
})

it('the next recording opens after one that could not be finished', async () => {
  startRecorder({ session: () => null, origin: () => '', studio: () => null, guard: () => undefined, onCrash: () => undefined })
  const last = vi.spyOn(RecorderLink.prototype, 'lastRecording')
  const ask = (channel: string, v: unknown) => el.handlers.get(channel)!({ sender: {} }, v) as Promise<IpcResult<void>>
  const open = (id: string) => {
    last.mockReturnValue({ id, dir: `media/recordings/${id}`, project: dir })
    return ask(REC_OPEN, { rel: `media/recordings/${id}`, recordingId: id, startedAt: 1, utcOffsetMin: 0, sources: [{ kind: 'mic', file: 'mic.rec.webm', mime: 'audio/webm' }] })
  }
  expect(await open('a')).toEqual({ value: undefined })
  vi.spyOn(SourceFiles.prototype, 'finish').mockRejectedValueOnce(Object.assign(new Error('no space left'), { code: 'ENOSPC' }))
  expect(await ask(REC_FINISH, { endedEarly: {} })).toHaveProperty('error')
  expect(await open('b')).toEqual({ value: undefined })
  expect(await ask(REC_FINISH, { endedEarly: {} })).toEqual({ value: undefined })
})
