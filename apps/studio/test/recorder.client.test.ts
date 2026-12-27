// The recorder page's client: it follows the core's commands through the shell's bridge (never the core itself) and
// answers with the right requests: source lists, the user's answer, the countdown, started/failed, pause, stop and save,
// a core restart, and a full disk.
import { describe, expect, it, vi } from 'vitest'
import { runRecorder, type CaptureLike, type RecorderDeps } from '../src/recorder/client'
import type { CoreReply, OvsRecorder, RecError, RecordingView } from '../src/recorder/bridge'

const view = (over: Partial<RecordingView> = {}): RecordingView => ({
  id: 'r1',
  phase: 'countdown',
  by: { kind: 'agent', name: 'Claude Code' },
  note: 'The export demo',
  sources: { screen: { id: 'screen:1:0', name: 'Screen 1' }, systemSound: true, webcam: null, mic: { id: 'mic1', name: 'USB Mic' } },
  timeline: true,
  sequence: 'seq1',
  dir: 'media/recordings/2026-12-09_10-00-00',
  askedAt: 1_000,
  startedAt: null,
  reason: null,
  error: null,
  utcOffsetMin: 540,
  result: null,
  elapsedMs: 0,
  at: 1_000,
  ...over,
})

type Ev = { type: string; [k: string]: unknown }

function setup(opts: { reply?: (method: string, path: string, body: unknown) => CoreReply | undefined } = {}) {
  const log: string[] = []
  let listener: ((ev: Ev) => void) | null = null
  let diskListener: ((e: RecError) => void) | null = null
  const requests: { method: string; path: string; body: unknown }[] = []
  let finishGate: Promise<void> = Promise.resolve()
  const bridge: OvsRecorder = {
    request: vi.fn(async (method: 'GET' | 'POST', path: string, body?: unknown) => {
      requests.push({ method, path, body })
      log.push(`${method} ${path}`)
      const custom = opts.reply?.(method, path, body)
      if (custom) return custom
      if (path.endsWith('/saved')) return { ok: true, status: 200, body: view({ phase: 'done' }) }
      return { ok: true, status: 200, body: {} }
    }),
    onEvent: (cb) => {
      listener = cb
      return () => {
        listener = null
      }
    },
    sources: vi.fn(async () => [
      { id: 'screen:1:0', name: 'Screen 1', kind: 'screen' as const },
      { id: 'window:7:0', name: 'Notes', kind: 'window' as const },
    ]),
    grant: vi.fn(async () => undefined),
    open: vi.fn(async () => {
      log.push('open')
    }),
    chunk: vi.fn(async () => undefined),
    started: vi.fn(),
    finish: vi.fn(async () => {
      await finishGate
      log.push('finish')
    }),
    ui: vi.fn((m: string) => {
      log.push(`ui ${m}`)
    }),
    phase: vi.fn(),
    live: vi.fn(),
    onDiskError: (cb) => {
      diskListener = cb
      return () => {
        diskListener = null
      }
    },
  }
  const capture: CaptureLike = {
    start: vi.fn(async (_s, open?: (files: { kind: 'screen' | 'systemSound' | 'webcam' | 'mic'; file: string; mime: string }[]) => Promise<void>, voice?: { ready(): Promise<void> }) => {
      log.push('capture.start')
      await voice?.ready()
      await open?.([{ kind: 'screen', file: 'screen.rec.mkv', mime: 'video/x-matroska;codecs=avc1' }])
    }),
    pause: vi.fn(() => {
      log.push('capture.pause')
    }),
    resume: vi.fn(() => {
      log.push('capture.resume')
    }),
    stop: vi.fn(async () => {
      log.push('capture.stop')
    }),
    micLevel: () => 0.25,
    endedEarly: () => ({ webcam: true }),
  }
  const waits: number[] = []
  let release: (() => void) | null = null
  let holdCountdown = false
  let beat: (() => void) | null = null
  const deps: RecorderDeps = {
    bridge,
    capture,
    enumerateDevices: async () => [
      { deviceId: 'cam1', kind: 'videoinput', label: 'HD Webcam' },
      { deviceId: 'default', kind: 'audioinput', label: 'Default - USB Mic' },
      { deviceId: 'communications', kind: 'audioinput', label: 'Communications - USB Mic' },
      { deviceId: 'mic2', kind: 'audioinput', label: 'Headset' },
      { deviceId: 'out1', kind: 'audiooutput', label: 'Speakers' },
    ],
    wait: (ms) => {
      waits.push(ms)
      if (!holdCountdown) return Promise.resolve()
      return new Promise<void>((r) => {
        release = r
      })
    },
    now: () => 5_000,
    every: (_ms, fn) => {
      beat = fn
      return () => {
        beat = null
      }
    },
  }
  const client = runRecorder(deps)
  const emit = (ev: Ev) => listener!(ev)
  const command = (c: Record<string, unknown>) => emit({ type: 'recorder_command', command: c })
  const posts = () => requests.filter((r) => r.method === 'POST')
  return {
    client,
    bridge,
    capture,
    log,
    requests,
    posts,
    waits,
    emit,
    command,
    disk: (e: RecError) => diskListener!(e),
    hold: () => {
      holdCountdown = true
    },
    tick: () => release?.(),
    beat: () => beat?.(),
    beats: () => beat !== null,
    gateFinish: () => {
      let open!: () => void
      finishGate = new Promise((r) => (open = r))
      return () => open()
    },
  }
}

const settle = () => new Promise((r) => setTimeout(r, 0))

describe('runRecorder', () => {
  it('answers a source list: screens, windows, cameras, mics and the UTC offset', async () => {
    const t = setup()
    t.command({ do: 'listSources', requestId: 'q1' })
    await vi.waitFor(() => expect(t.posts().length).toBe(1))
    expect(t.posts()[0]).toEqual({
      method: 'POST',
      path: '/api/recorder/reply',
      body: {
        requestId: 'q1',
        result: {
          screens: [{ id: 'screen:1:0', name: 'Screen 1' }],
          windows: [{ id: 'window:7:0', name: 'Notes' }],
          cameras: [{ id: 'cam1', name: 'HD Webcam' }],
          mics: [
            { id: 'default', name: 'Default mic (USB Mic)' },
            { id: 'mic2', name: 'Headset' },
          ],
          utcOffsetMin: -new Date().getTimezoneOffset(),
        },
      },
    })
  })

  it('a Mac that refuses the screen: the source list says why it is empty and where to allow it, and still has the devices', async () => {
    const t = setup()
    const refused = { code: 'NoPermission', device: 'screen', message: 'OVS may not record the screen. Allow it in System Settings › Privacy & Security › Screen & System Audio Recording, then open OVS again.' }
    vi.mocked(t.bridge.sources).mockRejectedValueOnce(refused)
    t.command({ do: 'listSources', requestId: 'q1' })
    await vi.waitFor(() => expect(t.posts().length).toBe(1))
    expect(t.posts()[0]!.body).toMatchObject({ requestId: 'q1', result: { screens: [], windows: [], cameras: [{ id: 'cam1' }], mics: [{ id: 'default' }, { id: 'mic2' }], note: refused.message } })
  })

  it('a source list that failed for another reason is empty, without a note', async () => {
    const t = setup()
    vi.mocked(t.bridge.sources).mockRejectedValueOnce({ code: 'Error', message: 'Failed to get sources.' })
    t.command({ do: 'listSources', requestId: 'q1' })
    await vi.waitFor(() => expect(t.posts().length).toBe(1))
    const { result } = t.posts()[0]!.body as { result: Record<string, unknown> }
    expect(result).toMatchObject({ screens: [], windows: [] })
    expect(result).not.toHaveProperty('note')
  })

  it('an ask shows the asking bar; Allow and Don’t allow send the user’s answer', async () => {
    const t = setup()
    t.command({ do: 'ask', recording: view({ phase: 'asking' }) })
    expect(t.client.getState()).toMatchObject({ mode: 'asking' })
    expect(t.bridge.ui).toHaveBeenLastCalledWith('asking')
    expect(t.bridge.phase).toHaveBeenLastCalledWith('asking')
    await t.client.allow()
    expect(t.posts().at(-1)).toEqual({ method: 'POST', path: '/api/recordings/r1/answer', body: { allow: true } })
    await t.client.dontAllow()
    expect(t.posts().at(-1)).toEqual({ method: 'POST', path: '/api/recordings/r1/answer', body: { allow: false } })
    // Refused (here: no answer in time): the bar goes away.
    t.emit({ type: 'recording', recording: view({ phase: 'refused', reason: 'noAnswer' }), recorder: true })
    expect(t.client.getState()).toEqual({ mode: 'hidden' })
    expect(t.bridge.ui).toHaveBeenLastCalledWith('hidden')
  })

  it('start: the bar, a 3-2-1 countdown, then capture into the opened files, then started', async () => {
    const t = setup()
    t.hold()
    t.command({ do: 'start', recording: view() })
    expect(t.bridge.ui).toHaveBeenLastCalledWith('bar')
    expect(t.client.getState()).toMatchObject({ mode: 'countdown', n: 3 })
    expect(t.bridge.phase).toHaveBeenLastCalledWith('countdown')
    t.tick()
    await settle()
    expect(t.client.getState()).toMatchObject({ mode: 'countdown', n: 2 })
    t.tick()
    await settle()
    expect(t.client.getState()).toMatchObject({ mode: 'countdown', n: 1 })
    expect(t.capture.start).not.toHaveBeenCalled()
    t.tick()
    await vi.waitFor(() => expect(t.posts().some((p) => p.path === '/api/recordings/r1/started')).toBe(true))
    expect(t.waits).toEqual([1000, 1000, 1000])
    expect(t.capture.start).toHaveBeenCalledWith(view().sources, expect.any(Function))
    expect(t.bridge.open).toHaveBeenCalledWith({
      rel: 'media/recordings/2026-12-09_10-00-00',
      recordingId: 'r1',
      startedAt: 5_000,
      utcOffsetMin: 540,
      sources: [{ kind: 'screen', file: 'screen.rec.mkv', mime: 'video/x-matroska;codecs=avc1' }],
    })
    expect(t.log.indexOf('open')).toBeLessThan(t.log.indexOf('POST /api/recordings/r1/started'))
    expect(t.client.getState()).toMatchObject({ mode: 'recording', paused: false })
    expect(t.bridge.phase).toHaveBeenLastCalledWith('recording')
  })

  const VOICE = view({ by: { kind: 'human', name: 'user' }, voice: { at: 90 }, sources: { screen: null, systemSound: false, webcam: null, mic: { id: 'mic1', name: 'USB Mic' } } })

  it('a voice: the mic first, then 3-2-1 told to the studio, which shows it; no bar of its own', async () => {
    const t = setup()
    t.hold()
    t.command({ do: 'start', recording: VOICE })
    await vi.waitFor(() => expect(t.bridge.live).toHaveBeenLastCalledWith({ count: 3, level: 0.25 }))
    expect(t.capture.start).toHaveBeenCalledTimes(1)
    expect(t.bridge.open).not.toHaveBeenCalled()
    t.tick()
    await settle()
    t.beat()
    expect(t.bridge.live).toHaveBeenLastCalledWith({ count: 2, level: 0.25 })
    t.tick()
    await settle()
    t.tick()
    await vi.waitFor(() => expect(t.posts().some((p) => p.path === '/api/recordings/r1/started')).toBe(true))
    t.beat()
    expect(t.bridge.live).toHaveBeenLastCalledWith({ count: 0, level: 0.25 })
    t.command({ do: 'stop', recording: { ...VOICE, phase: 'saving' } })
    await vi.waitFor(() => expect(t.client.getState()).toEqual({ mode: 'hidden' }))
    t.beat()
    expect(t.beats()).toBe(false)
    expect(vi.mocked(t.bridge.ui).mock.calls.flat()).not.toContain('bar')
  })

  it('a voice stopped in the countdown ends it there and then, with nothing opened', async () => {
    const t = setup()
    t.hold()
    t.command({ do: 'start', recording: VOICE })
    await vi.waitFor(() => expect(t.bridge.live).toHaveBeenCalled())
    t.command({ do: 'stop', recording: { ...VOICE, phase: 'saving' } })
    await vi.waitFor(() => expect(t.posts().at(-1)).toMatchObject({ path: '/api/recordings/r1/failed', body: { code: 'NothingRecorded' } }))
    await settle()
    expect(t.posts().filter((p) => p.path.endsWith('/failed'))).toHaveLength(1)
    expect(t.bridge.open).not.toHaveBeenCalled()
    expect(t.client.getState()).toEqual({ mode: 'hidden' })
    // The next one begins as ever.
    t.command({ do: 'start', recording: { ...VOICE, id: 'r2' } })
    await vi.waitFor(() => expect(t.capture.start).toHaveBeenCalledTimes(2))
  })

  it('a voice whose mic is refused leaves the word to the studio', async () => {
    const t = setup()
    vi.mocked(t.capture.start).mockRejectedValueOnce({ code: 'NoPermission', message: 'no', device: 'mic' })
    t.command({ do: 'start', recording: VOICE })
    await vi.waitFor(() => expect(t.posts().at(-1)).toMatchObject({ path: '/api/recordings/r1/failed', body: { code: 'NoPermission' } }))
    await vi.waitFor(() => expect(t.client.getState()).toEqual({ mode: 'hidden' }))
  })

  it('pause and resume commands drive the capture; the bar’s buttons ask the core', async () => {
    const t = setup()
    t.command({ do: 'start', recording: view() })
    await vi.waitFor(() => expect(t.client.getState()).toMatchObject({ mode: 'recording' }))
    await t.client.pause()
    expect(t.posts().at(-1)!.path).toBe('/api/recordings/r1/pause')
    expect(t.capture.pause).not.toHaveBeenCalled()
    t.command({ do: 'pause', recording: view({ phase: 'paused' }) })
    expect(t.capture.pause).toHaveBeenCalled()
    expect(t.client.getState()).toMatchObject({ mode: 'recording', paused: true })
    expect(t.bridge.phase).toHaveBeenLastCalledWith('paused')
    await t.client.resume()
    expect(t.posts().at(-1)!.path).toBe('/api/recordings/r1/resume')
    t.command({ do: 'resume', recording: view({ phase: 'recording' }) })
    expect(t.capture.resume).toHaveBeenCalled()
    expect(t.client.getState()).toMatchObject({ mode: 'recording', paused: false })
    await t.client.stop()
    expect(t.posts().at(-1)!.path).toBe('/api/recordings/r1/stop')
  })

  it('stop: capture stops, the files are finished, then saved; done hides the bar', async () => {
    const t = setup()
    t.command({ do: 'start', recording: view() })
    await vi.waitFor(() => expect(t.client.getState()).toMatchObject({ mode: 'recording' }))
    t.command({ do: 'stop', recording: view({ phase: 'saving' }) })
    expect(t.client.getState()).toMatchObject({ mode: 'saving' })
    expect(t.bridge.phase).toHaveBeenCalledWith('saving')
    await vi.waitFor(() => expect(t.client.getState()).toEqual({ mode: 'hidden' }))
    const order = ['capture.stop', 'finish', 'POST /api/recordings/r1/saved', 'ui hidden']
    expect(t.log.filter((l) => order.includes(l))).toEqual(order)
    expect(t.bridge.finish).toHaveBeenCalledWith({ endedEarly: { webcam: true } })
    expect(t.bridge.phase).toHaveBeenLastCalledWith('done')
  })

  it('a failed save shows its message', async () => {
    const t = setup({
      reply: (_m, path) => (path.endsWith('/saved') ? { ok: true, status: 200, body: view({ phase: 'failed', error: { code: 'NothingRecorded', message: 'Nothing was recorded.' } }) } : undefined),
    })
    t.command({ do: 'start', recording: view() })
    await vi.waitFor(() => expect(t.client.getState()).toMatchObject({ mode: 'recording' }))
    t.command({ do: 'stop', recording: view({ phase: 'saving' }) })
    await vi.waitFor(() => expect(t.client.getState()).toMatchObject({ mode: 'failed', error: { code: 'NothingRecorded', message: 'Nothing was recorded.' } }))
    expect(t.bridge.phase).toHaveBeenLastCalledWith('failed')
    t.client.close()
    expect(t.client.getState()).toEqual({ mode: 'hidden' })
    expect(t.bridge.ui).toHaveBeenLastCalledWith('hidden')
  })

  it('camera or mic refused: failed with NoPermission sent to the core, nothing started', async () => {
    const t = setup()
    const refused = { code: 'NoPermission', device: 'mic', message: 'OVS may not use the microphone. Allow it in Windows Settings › Privacy & security › Microphone.' }
    vi.mocked(t.capture.start).mockRejectedValueOnce(refused)
    t.command({ do: 'start', recording: view() })
    await vi.waitFor(() => expect(t.client.getState()).toMatchObject({ mode: 'failed' }))
    expect(t.posts().map((p) => p.path)).toEqual(['/api/recordings/r1/failed'])
    expect(t.posts()[0]!.body).toEqual({ code: 'NoPermission', message: refused.message })
    expect(t.client.getState()).toEqual({ mode: 'failed', error: refused })
    expect(t.bridge.open).not.toHaveBeenCalled()
    expect(t.bridge.phase).toHaveBeenLastCalledWith('failed')
  })

  it('stop during the countdown: no capture, nothing recorded, the bar goes away', async () => {
    const t = setup()
    t.hold()
    t.command({ do: 'start', recording: view() })
    t.command({ do: 'stop', recording: view({ phase: 'saving' }) })
    t.tick()
    await vi.waitFor(() => expect(t.posts().length).toBe(1))
    expect(t.posts()[0]).toMatchObject({ path: '/api/recordings/r1/failed', body: { code: 'NothingRecorded' } })
    expect(t.capture.start).not.toHaveBeenCalled()
    expect(t.client.getState()).toEqual({ mode: 'hidden' })
  })

  it('a core restart while counting down cancels it: no capture, no files', async () => {
    const t = setup()
    t.hold()
    t.command({ do: 'start', recording: view() })
    t.emit({ type: 'core_restarted', outcome: 'cancel', recording: view() })
    t.tick()
    await settle()
    await settle()
    expect(t.capture.start).not.toHaveBeenCalled()
    expect(t.bridge.open).not.toHaveBeenCalled()
    expect(t.posts()).toEqual([])
    expect(t.client.getState()).toEqual({ mode: 'hidden' })
  })

  it('a core restart while saving: the files are finished, not saved, and the bar says recovery will offer them', async () => {
    const t = setup()
    t.command({ do: 'start', recording: view() })
    await vi.waitFor(() => expect(t.client.getState()).toMatchObject({ mode: 'recording' }))
    const open = t.gateFinish()
    t.command({ do: 'stop', recording: view({ phase: 'saving' }) })
    await settle()
    t.emit({ type: 'core_restarted', outcome: 'recovery', recording: view({ phase: 'saving' }), error: { code: 'CoreRestarted', message: 'OVS restarted while saving.' } })
    open()
    await vi.waitFor(() => expect(t.bridge.finish).toHaveBeenCalled())
    await settle()
    expect(t.posts().some((p) => p.path.endsWith('/saved'))).toBe(false)
    expect(t.client.getState()).toMatchObject({ mode: 'failed', error: { code: 'CoreRestarted' } })
  })

  it('a core restart while recording that the new core adopted: capture goes on', async () => {
    const t = setup()
    t.command({ do: 'start', recording: view() })
    await vi.waitFor(() => expect(t.client.getState()).toMatchObject({ mode: 'recording' }))
    t.emit({ type: 'core_restarted', outcome: 'adopted', recording: view({ phase: 'recording' }), ok: true, status: 200, body: view({ phase: 'recording' }) })
    await settle()
    expect(t.capture.stop).not.toHaveBeenCalled()
    expect(t.client.getState()).toMatchObject({ mode: 'recording' })
  })

  it('a core restart whose adopt failed: capture stops and the files are kept for recovery', async () => {
    const t = setup()
    t.command({ do: 'start', recording: view() })
    await vi.waitFor(() => expect(t.client.getState()).toMatchObject({ mode: 'recording' }))
    t.emit({ type: 'core_restarted', outcome: 'adopted', recording: view({ phase: 'recording' }), ok: false, status: 409, body: { error: 'RecordingBusy' } })
    await vi.waitFor(() => expect(t.client.getState()).toMatchObject({ mode: 'failed', error: { code: 'CoreRestarted' } }))
    expect(t.capture.stop).toHaveBeenCalled()
    expect(t.bridge.finish).toHaveBeenCalled()
    expect(t.posts().some((p) => p.path.endsWith('/saved'))).toBe(false)
  })

  it('a full disk stops the recording (what was saved is kept)', async () => {
    const t = setup()
    t.command({ do: 'start', recording: view() })
    await vi.waitFor(() => expect(t.client.getState()).toMatchObject({ mode: 'recording' }))
    t.disk({ code: 'ENOSPC', message: 'no space left on device' })
    await vi.waitFor(() => expect(t.posts().at(-1)!.path).toBe('/api/recordings/r1/stop'))
    expect(t.client.getState()).toMatchObject({ mode: 'recording', diskFull: true })
  })

  it('a page loaded while the core says it records (the old page is gone) reports the recording lost', async () => {
    const t = setup()
    t.emit({ type: 'recording', recording: view({ phase: 'recording', startedAt: 2_000 }), recorder: true })
    await vi.waitFor(() => expect(t.posts().length).toBe(1))
    expect(t.posts()[0]).toMatchObject({ path: '/api/recordings/r1/failed', body: { code: 'RecorderLost' } })
  })

  it('a page loaded while the core asks shows the ask', () => {
    const t = setup()
    t.emit({ type: 'recording', recording: view({ phase: 'asking' }), recorder: true })
    expect(t.client.getState()).toMatchObject({ mode: 'asking' })
    expect(t.bridge.ui).toHaveBeenLastCalledWith('asking')
  })

  it('the timer counts recorded time from the core’s view', async () => {
    const t = setup()
    t.command({ do: 'start', recording: view() })
    await vi.waitFor(() => expect(t.client.getState()).toMatchObject({ mode: 'recording' }))
    t.emit({ type: 'recording', recording: view({ phase: 'recording', elapsedMs: 3_000, at: 10_000 }), recorder: true })
    expect(t.client.elapsedMs(12_500)).toBe(5_500)
    t.emit({ type: 'recording', recording: view({ phase: 'paused', elapsedMs: 4_000, at: 11_000 }), recorder: true })
    expect(t.client.elapsedMs(20_000)).toBe(4_000)
    expect(t.client.micLevel()).toBe(0.25)
  })
})

describe('runRecorder: the core or the devices end it early', () => {
  const recording = async (t: ReturnType<typeof setup>) => {
    t.command({ do: 'start', recording: view() })
    await vi.waitFor(() => expect(t.client.getState()).toMatchObject({ mode: 'recording' }))
  }
  const gone = { code: 'RecorderGone', message: 'The recorder went away.' }

  it('the core failing a recording that is capturing: capture stops, the files are kept, its message shows', async () => {
    const t = setup()
    await recording(t)
    t.emit({ type: 'recording', recording: view({ phase: 'failed', error: gone }), recorder: true })
    await vi.waitFor(() => expect(t.client.getState()).toEqual({ mode: 'failed', error: gone }))
    expect(t.capture.stop).toHaveBeenCalled()
    expect(t.bridge.finish).toHaveBeenCalled()
    expect(t.posts().map((p) => p.path)).toEqual(['/api/recordings/r1/started'])
  })

  it('the core ending it during the countdown: no capture, the bar goes', async () => {
    const t = setup()
    t.hold()
    t.command({ do: 'start', recording: view() })
    t.emit({ type: 'recording', recording: view({ phase: 'failed', error: gone }), recorder: true })
    t.tick()
    await settle()
    await settle()
    expect(t.capture.start).not.toHaveBeenCalled()
    expect(t.client.getState()).toEqual({ mode: 'hidden' })
  })

  it('the core ending it while the devices open: no files are opened, and the bar says why', async () => {
    const t = setup()
    let go!: () => void
    const gate = new Promise<void>((r) => (go = r))
    vi.mocked(t.capture.start).mockImplementationOnce(async (_s, open) => {
      await gate
      await open?.([{ kind: 'screen', file: 'screen.rec.mkv', mime: 'video/x-matroska;codecs=avc1' }])
    })
    t.command({ do: 'start', recording: view() })
    await vi.waitFor(() => expect(t.capture.start).toHaveBeenCalled())
    t.emit({ type: 'recording', recording: view({ phase: 'failed', error: gone }), recorder: true })
    go()
    await vi.waitFor(() => expect(t.client.getState()).toMatchObject({ mode: 'failed', error: gone }))
    expect(t.bridge.open).not.toHaveBeenCalled()
    expect(t.bridge.finish).not.toHaveBeenCalled()
    expect(t.posts().some((p) => p.path.endsWith('/started'))).toBe(false)
  })

  it('the core ending it after the files opened but before the recorders ran: the files are finished and kept', async () => {
    const t = setup()
    let go!: () => void
    const gate = new Promise<void>((r) => (go = r))
    vi.mocked(t.capture.start).mockImplementationOnce(async (_s, open) => {
      await open?.([{ kind: 'screen', file: 'screen.rec.mkv', mime: 'video/x-matroska;codecs=avc1' }])
      await gate
    })
    t.command({ do: 'start', recording: view() })
    await vi.waitFor(() => expect(t.bridge.open).toHaveBeenCalled())
    t.emit({ type: 'recording', recording: view({ phase: 'failed', error: gone }), recorder: true })
    go()
    await vi.waitFor(() => expect(t.client.getState()).toMatchObject({ mode: 'failed', error: gone }))
    expect(t.capture.stop).toHaveBeenCalled()
    expect(t.bridge.finish).toHaveBeenCalled()
    expect(t.posts().some((p) => p.path.endsWith('/started'))).toBe(false)
  })

  it('started refused by the core: capture stops and the files are kept', async () => {
    const t = setup({ reply: (_m, p) => (p.endsWith('/started') ? { ok: false, status: 409, body: { error: 'Conflict', message: 'cannot start while failed' } } : undefined) })
    t.command({ do: 'start', recording: view() })
    await vi.waitFor(() => expect(t.client.getState()).toMatchObject({ mode: 'failed', error: { code: 'Conflict' } }))
    expect(t.capture.stop).toHaveBeenCalled()
    expect(t.bridge.finish).toHaveBeenCalled()
  })

  it('capture failing after the files opened: the files are finished before failed is sent', async () => {
    const t = setup()
    vi.mocked(t.capture.start).mockImplementationOnce(async (_s, open) => {
      await open?.([{ kind: 'screen', file: 'screen.rec.mkv', mime: 'video/x-matroska;codecs=avc1' }])
      throw { code: 'InvalidStateError', message: 'the window closed' }
    })
    t.command({ do: 'start', recording: view() })
    await vi.waitFor(() => expect(t.client.getState()).toMatchObject({ mode: 'failed' }))
    expect(t.bridge.finish).toHaveBeenCalledWith({ endedEarly: {} })
    expect(t.log.indexOf('finish')).toBeLessThan(t.log.indexOf('POST /api/recordings/r1/failed'))
  })

  it('every source ended (the only window closed): the recording stops and saves', async () => {
    const t = setup()
    await recording(t)
    t.capture.onSourceEnded!('screen')
    t.capture.onSourceEnded!('systemSound')
    await settle()
    expect(t.posts().some((p) => p.path.endsWith('/stop'))).toBe(false)
    t.capture.onSourceEnded!('mic')
    await vi.waitFor(() => expect(t.posts().at(-1)!.path).toBe('/api/recordings/r1/stop'))
  })

  it('a failure inside the stop chain shows failed instead of an unhandled rejection', async () => {
    const t = setup()
    await recording(t)
    vi.mocked(t.capture.stop).mockRejectedValueOnce(new Error('boom'))
    t.command({ do: 'stop', recording: view({ phase: 'saving' }) })
    await vi.waitFor(() => expect(t.client.getState()).toMatchObject({ mode: 'failed', error: { message: 'boom' } }))
  })

  it('Allow and Don’t allow wait while the answer is on its way', async () => {
    const t = setup()
    t.command({ do: 'ask', recording: view({ phase: 'asking' }) })
    const p = t.client.allow()
    expect(t.client.getState()).toMatchObject({ mode: 'asking', answering: true })
    await t.client.dontAllow() // ignored while answering
    await p
    expect(t.posts().map((x) => x.body)).toEqual([{ allow: true }])
    expect(t.client.getState()).toMatchObject({ mode: 'asking', answering: false })
  })
})

// Final review 2026-12-09: commands are fire-and-forget; a lost `stop` (or `pause`) left the page capturing while the
// core waited. The page follows the core's view of its recording as well as its commands.
describe('runRecorder: the core’s view wins when a command is lost', () => {
  const recording = async (t: ReturnType<typeof setup>) => {
    t.command({ do: 'start', recording: view() })
    await vi.waitFor(() => expect(t.client.getState()).toMatchObject({ mode: 'recording' }))
  }

  it('saving in the view while capturing: the capture stops, the files are finished and saved, once', async () => {
    const t = setup()
    await recording(t)
    t.emit({ type: 'recording', recording: view({ phase: 'saving' }), recorder: true })
    expect(t.client.getState()).toMatchObject({ mode: 'saving' })
    await vi.waitFor(() => expect(t.client.getState()).toEqual({ mode: 'hidden' }))
    const order = ['capture.stop', 'finish', 'POST /api/recordings/r1/saved', 'ui hidden']
    expect(t.log.filter((l) => order.includes(l))).toEqual(order)
    // The command arriving late does nothing more.
    t.command({ do: 'stop', recording: view({ phase: 'saving' }) })
    await settle()
    expect(t.posts().filter((p) => p.path.endsWith('/saved'))).toHaveLength(1)
    expect(t.capture.stop).toHaveBeenCalledTimes(1)
  })

  it('saving in the view while paused: it is saved too', async () => {
    const t = setup()
    await recording(t)
    t.command({ do: 'pause', recording: view({ phase: 'paused' }) })
    t.emit({ type: 'recording', recording: view({ phase: 'saving' }), recorder: true })
    await vi.waitFor(() => expect(t.posts().some((p) => p.path === '/api/recordings/r1/saved')).toBe(true))
  })

  it('saving in the view while counting down: no capture, nothing recorded', async () => {
    const t = setup()
    t.hold()
    t.command({ do: 'start', recording: view() })
    t.emit({ type: 'recording', recording: view({ phase: 'saving' }), recorder: true })
    t.tick()
    await settle()
    expect(t.capture.start).not.toHaveBeenCalled()
    expect(t.posts().map((p) => [p.path, (p.body as { code?: string } | undefined)?.code])).toEqual([['/api/recordings/r1/failed', 'NothingRecorded']])
  })

  it('paused or recording in the view: the capture pauses or resumes to match, once', async () => {
    const t = setup()
    await recording(t)
    t.emit({ type: 'recording', recording: view({ phase: 'paused' }), recorder: true })
    expect(t.capture.pause).toHaveBeenCalledTimes(1)
    expect(t.client.getState()).toMatchObject({ mode: 'recording', paused: true })
    expect(t.bridge.phase).toHaveBeenLastCalledWith('paused')
    t.command({ do: 'pause', recording: view({ phase: 'paused' }) }) // the command after the event
    expect(t.capture.pause).toHaveBeenCalledTimes(1)
    t.emit({ type: 'recording', recording: view({ phase: 'recording' }), recorder: true })
    expect(t.capture.resume).toHaveBeenCalledTimes(1)
    expect(t.client.getState()).toMatchObject({ mode: 'recording', paused: false })
    expect(t.bridge.phase).toHaveBeenLastCalledWith('recording')
  })
})
