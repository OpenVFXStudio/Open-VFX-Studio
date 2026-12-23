// What may cross the recorder's IPC: the checks on what the recorder page and the studio send, the display-media grant,
// the camera/mic rule, the bar's place, and the studio's requests forwarded to the recorder page.
import { describe, expect, it, vi } from 'vitest'
import {
  displayGrant,
  LinkGate,
  grantRequest,
  isLive,
  liveOf,
  mediaAllowed,
  needsStop,
  openRequest,
  orderSources,
  phaseOf,
  PhaseWatch,
  recError,
  screenRefused,
  systemAllows,
  recorderBounds,
  recorderUrl,
  RECORDER_SIZES,
  toBytes,
  uiModeOf,
  unwrap,
  endsRecorderPage,
  openMatchesView,
  projectOfView,
  RECORDER_CRASHED,
  settleLostPage,
  thumbnailUrl,
  undeliverable,
  RECORDER_NOT_RUNNING,
} from '../src/recorderIpc.js'

const OPEN = {
  rel: 'media/recordings/2026-12-09_14-32-05',
  recordingId: 'r1',
  startedAt: 1_765_288_325_000,
  utcOffsetMin: 540,
  sources: [
    { kind: 'screen', file: 'screen.rec.mkv', mime: 'video/x-matroska;codecs=avc1' },
    { kind: 'mic', file: 'mic.rec.webm', mime: 'audio/webm;codecs=opus' },
  ],
}

describe('openRequest', () => {
  it('takes a well-formed request', () => {
    expect(openRequest(OPEN)).toEqual(OPEN)
  })
  it('refuses missing or odd fields', () => {
    for (const bad of [
      null,
      'x',
      { ...OPEN, rel: 3 },
      { ...OPEN, recordingId: '' },
      { ...OPEN, startedAt: 'now' },
      { ...OPEN, startedAt: Number.NaN },
      { ...OPEN, startedAt: 1_765_288_325_000.5 },
      { ...OPEN, utcOffsetMin: 1.5 },
      { ...OPEN, utcOffsetMin: 5000 },
      { ...OPEN, sources: [] },
      { ...OPEN, sources: 'screen' },
      { ...OPEN, sources: [{ kind: 'keyboard', file: 'k.rec.webm', mime: 'x' }] },
      { ...OPEN, sources: [OPEN.sources[0], OPEN.sources[0]] },
      { ...OPEN, sources: [{ kind: 'mic', file: 'mic.rec.webm', mime: 7 }] },
    ]) {
      expect(openRequest(bad), JSON.stringify(bad)).toBeNull()
    }
  })
})

describe('small checks', () => {
  it('grants: a screen or window id and the sound switch', () => {
    expect(grantRequest({ screenId: 'screen:0:0', systemSound: true })).toEqual({ screenId: 'screen:0:0', systemSound: true })
    expect(grantRequest({ screenId: 'window:1234:0' })).toEqual({ screenId: 'window:1234:0', systemSound: false })
    expect(grantRequest({ screenId: 'tab:1' })).toBeNull()
    expect(grantRequest({ screenId: 5 })).toBeNull()
    expect(grantRequest(null)).toBeNull()
  })
  it('what the page says of a voice: the count and the level, held to their range', () => {
    expect(liveOf({ count: 3, level: 0.5 })).toEqual({ count: 3, level: 0.5 })
    expect(liveOf({ count: 0, level: 7, more: 1 })).toEqual({ count: 0, level: 1 })
    for (const bad of [null, 1, {}, { count: 3 }, { count: 1.5, level: 0 }, { count: -1, level: 0 }, { count: 3, level: NaN }]) expect(liveOf(bad)).toBeNull()
  })

  it('phases and modes', () => {
    expect(phaseOf('recording')).toBe('recording')
    expect(phaseOf('idle')).toBe('idle')
    expect(phaseOf('dancing')).toBeNull()
    expect(uiModeOf('bar')).toBe('bar')
    expect(uiModeOf('asking')).toBe('asking')
    expect(uiModeOf('hidden')).toBe('hidden')
    expect(uiModeOf('huge')).toBeNull()
    expect(['countdown', 'recording', 'paused'].every((p) => isLive(phaseOf(p)!))).toBe(true)
    expect(['idle', 'asking', 'saving', 'done', 'failed', 'refused'].some((p) => isLive(phaseOf(p)!))).toBe(false)
    expect(needsStop('saving')).toBe(true)
    expect(needsStop('paused')).toBe(true)
    expect(needsStop('asking')).toBe(false)
    expect(needsStop('done')).toBe(false)
  })
  it('chunk bytes: an ArrayBuffer or a view, nothing else', () => {
    expect([...toBytes(Uint8Array.from([1, 2]).buffer)!]).toEqual([1, 2])
    expect([...toBytes(Buffer.from([3, 4]))!]).toEqual([3, 4])
    const big = new Uint8Array([0, 5, 6, 0])
    expect([...toBytes(big.subarray(1, 3))!]).toEqual([5, 6])
    expect(toBytes('abc')).toBeNull()
    expect(toBytes([1, 2])).toBeNull()
    expect(toBytes(null)).toBeNull()
  })
  it('the recorder page url carries the token', () => {
    expect(recorderUrl({ port: 4100, token: 'a b' })).toBe('http://127.0.0.1:4100/?view=recorder&token=a%20b')
  })
  it('errors become {code, message}', () => {
    expect(recError({ code: 'NoRecorder', message: 'gone' })).toEqual({ code: 'NoRecorder', message: 'gone' })
    expect(recError(new Error('boom'))).toEqual({ code: 'Error', message: 'boom' })
    expect(recError(Object.assign(new Error('full'), { code: 'ENOSPC' }))).toEqual({ code: 'ENOSPC', message: 'full' })
    expect(recError('x')).toEqual({ code: 'Error', message: 'x' })
  })
  it('unwrap: a value, or the error thrown as {code, message}', () => {
    expect(unwrap({ value: 3 })).toBe(3)
    expect(() => unwrap({ error: { code: 'Forbidden', message: 'no' } })).toThrow(expect.objectContaining({ code: 'Forbidden', message: 'no' }))
    expect(() => unwrap(undefined)).toThrow(expect.objectContaining({ code: 'Error' }))
  })
})

describe('sources', () => {
  it('lists screens (the primary first) then windows, each with its kind', () => {
    const got = orderSources(
      [
        { id: 'window:7:0', name: 'Notepad', display_id: '' },
        { id: 'screen:1:0', name: 'Screen 2', display_id: '222' },
        { id: 'screen:0:0', name: 'Screen 1', display_id: '111' },
        { id: 'window:8:0', name: '탐색기', display_id: '' },
      ],
      '111',
    )
    expect(got).toEqual([
      { id: 'screen:0:0', name: 'Screen 1', kind: 'screen' },
      { id: 'screen:1:0', name: 'Screen 2', kind: 'screen' },
      { id: 'window:7:0', name: 'Notepad', kind: 'window' },
      { id: 'window:8:0', name: '탐색기', kind: 'window' },
    ])
  })
})

describe('displayGrant', () => {
  const g = { video: { id: 'screen:0:0', name: 'Screen 1' }, systemSound: true, at: 1000 }
  it('gives the recorder exactly the granted source, loopback sound only when asked for', () => {
    expect(displayGrant(g, true, true, 2000)).toEqual({ video: { id: 'screen:0:0', name: 'Screen 1' }, audio: 'loopback' })
    expect(displayGrant({ ...g, systemSound: false }, true, true, 2000)).toEqual({ video: { id: 'screen:0:0', name: 'Screen 1' } })
    expect(displayGrant(g, true, false, 2000)).toEqual({ video: { id: 'screen:0:0', name: 'Screen 1' } })
  })
  it('gives nothing to another frame, without a grant, or for a stale grant', () => {
    expect(displayGrant(g, false, true, 2000)).toBeNull()
    expect(displayGrant(null, true, true, 2000)).toBeNull()
    expect(displayGrant(g, true, true, 1000 + 60_001)).toBeNull()
  })
})

describe('mediaAllowed', () => {
  const core = 'http://127.0.0.1:4100'
  it('camera and mic only for the core origin', () => {
    expect(mediaAllowed('media', 'http://127.0.0.1:4100/?view=recorder', core)).toBe(true)
    expect(mediaAllowed('media', 'http://127.0.0.1:4101/', core)).toBe(false)
    expect(mediaAllowed('media', 'https://example.com/', core)).toBe(false)
    expect(mediaAllowed('media', 'not a url', core)).toBe(false)
    expect(mediaAllowed('media', 'http://127.0.0.1:4100/', '')).toBe(false)
  })
  it('camera and mic for the recorder page even at an older core origin (it keeps running across a core restart)', () => {
    expect(mediaAllowed('media', 'http://127.0.0.1:4000/?view=recorder', core, true)).toBe(true)
    expect(mediaAllowed('media', 'http://127.0.0.1:4000/?view=recorder', core, false)).toBe(false)
  })
  it('other permissions as before (allowed)', () => {
    expect(mediaAllowed('notifications', 'https://example.com/', core)).toBe(true)
    expect(mediaAllowed('display-capture', 'http://127.0.0.1:4100/', core)).toBe(true)
  })
})

describe('systemAllows', () => {
  it('asks macOS for each device a page wants, and one no is a no', async () => {
    const asked: string[] = []
    const ask = (no: string) => async (k: string) => {
      asked.push(k)
      return k !== no
    }
    expect(await systemAllows('media', ['video'], ask(''))).toBe(true)
    expect(await systemAllows('media', ['audio'], ask('microphone'))).toBe(false)
    expect(await systemAllows('media', ['video', 'audio'], ask('microphone'))).toBe(false)
    expect(asked).toEqual(['camera', 'microphone', 'camera', 'microphone'])
  })
  it('asks nothing for anything else, or on a system that does not ask for its programs', async () => {
    const never = async () => {
      throw new Error('asked')
    }
    expect(await systemAllows('notifications', undefined, never)).toBe(true)
    expect(await systemAllows('media', undefined, never)).toBe(true)
    expect(await systemAllows('media', ['video'], null)).toBe(true)
  })
  it('a question that fails is a no', async () => {
    expect(await systemAllows('media', ['audio'], async () => Promise.reject(new Error('x')))).toBe(false)
  })
})

describe('screenRefused', () => {
  it('only macOS keeps the screen from a program', () => {
    expect(screenRefused('darwin', 'denied')).toEqual({ code: 'NoPermission', device: 'screen', message: expect.stringContaining('System Settings') })
    expect(screenRefused('darwin', 'not-determined')?.code).toBe('NoPermission')
    expect(screenRefused('darwin', 'granted')).toBeNull()
    expect(screenRefused('win32', 'denied')).toBeNull()
    expect(screenRefused('linux', 'unknown')).toBeNull()
  })
  it('keeps which device it was on its way to the page', () => {
    expect(recError(screenRefused('darwin', 'denied'))).toMatchObject({ code: 'NoPermission', device: 'screen' })
  })
})

describe('recorderBounds', () => {
  const area = { x: 0, y: 0, width: 1920, height: 1040 }
  it('top centre of the work area, sized for the mode', () => {
    const bar = recorderBounds('bar', area)
    expect(bar).toEqual({ x: (1920 - RECORDER_SIZES.bar.width) / 2, y: 16, ...RECORDER_SIZES.bar })
    const asking = recorderBounds('asking', { x: 1920, y: 40, width: 1280, height: 680 })
    expect(asking).toEqual({ x: 1920 + Math.round((1280 - RECORDER_SIZES.asking.width) / 2), y: 56, ...RECORDER_SIZES.asking })
    expect(recorderBounds('hidden', area)).toBeNull()
  })
})

describe('PhaseWatch', () => {
  it('waits until the phase settles, or until the time is up', async () => {
    vi.useFakeTimers()
    try {
      const w = new PhaseWatch()
      expect(w.get()).toBe('idle')
      w.set('recording')
      const done = w.settled(60_000)
      w.set('saving')
      let over = false
      void done.then(() => (over = true))
      await Promise.resolve()
      expect(over).toBe(false)
      w.set('done')
      await expect(done).resolves.toBe('done')
      w.set('recording')
      const late = w.settled(60_000)
      vi.advanceTimersByTime(60_001)
      await expect(late).resolves.toBe('recording')
      w.set('idle')
      await expect(w.settled(10)).resolves.toBe('idle')
    } finally {
      vi.useRealTimers()
    }
  })
})

describe('openMatchesView', () => {
  const view = { id: 'r1', dir: 'media/recordings/2026-12-09_14-32-05', phase: 'countdown' }
  it('opens files only for the recording the core has (its id and folder)', () => {
    expect(openMatchesView(OPEN, view)).toBe(true)
    expect(openMatchesView({ ...OPEN, recordingId: 'r2' }, view)).toBe(false)
    expect(openMatchesView({ ...OPEN, rel: 'media/recordings/other' }, view)).toBe(false)
    expect(openMatchesView(OPEN, null)).toBe(false)
    expect(openMatchesView(OPEN, { id: 'r1' })).toBe(false)
  })
})

describe('projectOfView', () => {
  it("takes the recording's own project folder from the core's view (not whatever is open at the countdown's end)", () => {
    expect(projectOfView({ id: 'r1', project: 'C:\\work\\내 프로젝트' })).toBe('C:\\work\\내 프로젝트')
    expect(projectOfView({ id: 'r1', project: '/home/me/intro' })).toBe('/home/me/intro')
    // An older core (no project), or anything not an absolute folder: ask the core which project is open.
    expect(projectOfView({ id: 'r1' })).toBeNull()
    expect(projectOfView({ id: 'r1', project: null })).toBeNull()
    expect(projectOfView({ id: 'r1', project: 'relative\\dir' })).toBeNull()
    expect(projectOfView(null)).toBeNull()
  })
})

describe('endsRecorderPage', () => {
  it('only a committed main-frame navigation ends the page (a blocked one, a frame or an in-page one does not)', () => {
    expect(endsRecorderPage({ event: 'did-navigate' })).toBe(true)
    expect(endsRecorderPage({ event: 'did-start-navigation', isMainFrame: true, isSameDocument: false })).toBe(false)
    expect(endsRecorderPage({ event: 'did-navigate-in-page', isMainFrame: true })).toBe(false)
    expect(endsRecorderPage({ event: 'did-frame-navigate', isMainFrame: false })).toBe(false)
  })
})

describe('settleLostPage', () => {
  const view = { id: 'r 1', dir: 'media/recordings/x' }
  it('while recording or paused: finishes the files first, then reports the recording failed', async () => {
    for (const phase of ['recording', 'paused'] as const) {
      const order: string[] = []
      const files = { finish: async (e: Record<string, boolean>) => void order.push(`finish ${JSON.stringify(e)}`) }
      await settleLostPage(phase, files, view, async (p, body) => void order.push(`post ${p} ${JSON.stringify(body)}`))
      expect(order).toEqual(['finish {}', `post /api/recordings/r%201/failed ${JSON.stringify(RECORDER_CRASHED)}`])
    }
    expect(RECORDER_CRASHED).toEqual({ code: 'RecorderCrashed', message: 'The recording window stopped. What was recorded is kept; OVS offers it when the project opens.' })
  })
  it('reports even when the files cannot be finished or there were none', async () => {
    const posts: string[] = []
    await settleLostPage('recording', { finish: async () => Promise.reject(new Error('ENOSPC')) }, view, async (p) => void posts.push(p))
    await settleLostPage('paused', null, view, async (p) => void posts.push(p))
    expect(posts).toHaveLength(2)
  })
  it('while the devices open after the files were (the page still says countdown): finishes them, then reports', async () => {
    // Final review 2026-12-09: the page was lost between opening the files and its recorders running.
    const order: string[] = []
    const files = { finish: async () => void order.push('finish') }
    await settleLostPage('countdown', files, view, async (p) => void order.push(`post ${p}`))
    expect(order).toEqual(['finish', 'post /api/recordings/r%201/failed'])
  })
  it('counting down with no files: reports at once (the core would wait for started)', async () => {
    const posts: unknown[] = []
    await settleLostPage('countdown', null, view, async (p, body) => void posts.push([p, body]))
    expect(posts).toEqual([['/api/recordings/r%201/failed', RECORDER_CRASHED]])
  })
  it('does nothing in other phases or without a view', async () => {
    const posts: string[] = []
    for (const phase of ['idle', 'asking', 'saving', 'done'] as const) await settleLostPage(phase, null, view, async (p) => void posts.push(p))
    await settleLostPage('recording', null, null, async (p) => void posts.push(p))
    expect(posts).toEqual([])
  })
})

describe('undeliverable', () => {
  it('names the recording of a command the page must act on (ask, start, pause, resume, stop)', () => {
    for (const d of ['ask', 'start', 'pause', 'resume', 'stop'])
      expect(undeliverable({ type: 'recorder_command', command: { do: d, recording: { id: 'r1', phase: 'countdown' } } }), d).toBe('r1')
    expect(RECORDER_NOT_RUNNING).toEqual({ code: 'RecorderLost', message: 'The recording window was not running. What was recorded is kept; OVS offers it when the project opens.' })
  })
  it('nothing for a source list (the core gives up on its own), events, or odd commands', () => {
    for (const ev of [
      { type: 'recorder_command', command: { do: 'listSources', requestId: 'q' } },
      { type: 'recording', recording: { id: 'r1', phase: 'recording' } },
      { type: 'core_restarted', outcome: 'cancel', recording: { id: 'r1' } },
      { type: 'recorder_command', command: { do: 'stop' } },
      { type: 'recorder_command', command: { do: 'stop', recording: { id: '' } } },
      { type: 'recorder_command', command: { do: 'explode', recording: { id: 'r1' } } },
      { type: 'recorder_command' },
    ])
      expect(undeliverable(ev), JSON.stringify(ev)).toBeNull()
  })
})

describe("the picker's thumbnails", () => {
  it('gives no picture for a window Windows has no picture of (an empty image is a broken picture in the dialog)', () => {
    const img = (url: string, empty = false) => ({ isEmpty: () => empty, toDataURL: () => url })
    expect(thumbnailUrl(img('data:image/png;base64,iVBORw0KGgo='))).toBe('data:image/png;base64,iVBORw0KGgo=')
    expect(thumbnailUrl(img('data:image/png;base64,', true))).toBe('')
    expect(thumbnailUrl(img('data:image/png;base64,'))).toBe('')
    expect(thumbnailUrl(undefined)).toBe('')
  })
})

// Record shows once the core has a recorder; the recorder must not register before its page can act on a command,
// or a Record pressed in the first second after launch fails (the shell answers it RecorderLost).
describe('LinkGate', () => {
  const s1 = { port: 1, token: 'a' }
  const s2 = { port: 2, token: 'b' }
  it('connects only once the page has loaded, with the latest session', () => {
    const connect = vi.fn()
    const gate = new LinkGate(connect)
    gate.session(s1)
    expect(connect).not.toHaveBeenCalled()
    const prepare = async () => undefined
    gate.session(s2, prepare)
    expect(connect).not.toHaveBeenCalled()
    gate.pageLoaded()
    expect(connect).toHaveBeenCalledTimes(1)
    expect(connect).toHaveBeenCalledWith(s2, prepare)
  })
  it('keeps a waiting reopen when a newer session comes without one', () => {
    const connect = vi.fn()
    const gate = new LinkGate(connect)
    const prepare = async () => undefined
    gate.session(s1, prepare)
    gate.session(s2)
    gate.pageLoaded()
    expect(connect).toHaveBeenCalledWith(s2, prepare)
  })
  it('passes sessions straight through after the first load, and a reload does not connect again', () => {
    const connect = vi.fn()
    const gate = new LinkGate(connect)
    gate.pageLoaded()
    expect(connect).not.toHaveBeenCalled()
    gate.session(s1)
    expect(connect).toHaveBeenCalledWith(s1, undefined)
    gate.pageLoaded()
    expect(connect).toHaveBeenCalledTimes(1)
  })
})
