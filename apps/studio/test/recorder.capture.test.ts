// The recorder page's capture: codecs and bitrates, one MediaRecorder per source started together, chunks to the shell
// in order, pause/resume together, a source that ends early, and the camera or mic refused.
import { describe, expect, it, vi } from 'vitest'
import { AUDIO, AUDIO_BPS, pickVideo, rawFile, screenBitrate, WEBCAM_BPS } from '../src/recorder/codecs'
import { Capture, micDelay, type CaptureDeps, type ChunkData, type RecorderLike, type StreamLike, type TrackLike } from '../src/recorder/capture'
import type { RecSources } from '../src/recorder/bridge'

describe('codecs', () => {
  it('picks H.264 in Matroska, then VP9, then VP8', () => {
    expect(pickVideo(() => true)).toEqual({ mime: 'video/x-matroska;codecs=avc1', ext: 'mkv' })
    expect(pickVideo((m) => m !== 'video/x-matroska;codecs=avc1')).toEqual({ mime: 'video/webm;codecs=vp9', ext: 'webm' })
    expect(pickVideo((m) => m === 'video/webm;codecs=vp8')).toEqual({ mime: 'video/webm;codecs=vp8', ext: 'webm' })
  })

  it('throws NoCodec when none is supported', () => {
    expect(() => pickVideo(() => false)).toThrow(expect.objectContaining({ code: 'NoCodec' }))
  })

  it('records audio as Opus in WebM', () => {
    expect(AUDIO).toEqual({ mime: 'audio/webm;codecs=opus', ext: 'webm' })
    expect(WEBCAM_BPS).toBe(4_000_000)
    expect(AUDIO_BPS).toBe(160_000)
  })

  it('scales the screen bitrate by resolution, clamped to 4-40 Mbps', () => {
    expect(screenBitrate(1920, 1080)).toBe(12e6)
    expect(screenBitrate(3840, 2160)).toBe(40e6)
    expect(screenBitrate(640, 360)).toBe(4e6)
    expect(screenBitrate(2560, 1440)).toBe(Math.round((12e6 * 2560 * 1440) / (1920 * 1080)))
  })

  it('names the raw files <kind>.rec.<ext>, computer sound as sound', () => {
    expect(rawFile('screen', 'mkv')).toBe('screen.rec.mkv')
    expect(rawFile('systemSound', 'webm')).toBe('sound.rec.webm')
    expect(rawFile('webcam', 'webm')).toBe('webcam.rec.webm')
    expect(rawFile('mic', 'webm')).toBe('mic.rec.webm')
  })
})

// ── Fakes ──────────────────────────────────────────────────────────────────────────────────────────────────────────
class FakeTrack implements TrackLike {
  stopped = false
  private ended: (() => void)[] = []
  constructor(
    readonly kind: 'audio' | 'video',
    readonly label: string,
    readonly settings: { width?: number; height?: number; latency?: number } = {},
  ) {}
  stop() {
    this.stopped = true
  }
  addEventListener(_t: 'ended', fn: () => void) {
    this.ended.push(fn)
  }
  getSettings() {
    return this.settings
  }
  end() {
    for (const f of this.ended) f()
  }
}

const stream = (tracks: TrackLike[]): StreamLike => ({
  getTracks: () => tracks,
  getVideoTracks: () => tracks.filter((t) => t.kind === 'video'),
  getAudioTracks: () => tracks.filter((t) => t.kind === 'audio'),
})

class FakeRecorder implements RecorderLike {
  state: 'inactive' | 'recording' | 'paused' = 'inactive'
  ondataavailable: ((e: { data: ChunkData }) => void) | null = null
  onstart: (() => void) | null = null
  onstop: (() => void) | null = null
  onerror: (() => void) | null = null
  timeslice = 0
  constructor(
    readonly stream: StreamLike,
    readonly mime: string,
    readonly bps: number,
    private readonly log: string[],
  ) {}
  start(ms: number) {
    this.timeslice = ms
    this.state = 'recording'
    this.log.push(`start ${this.mime}`)
  }
  pause() {
    this.state = 'paused'
  }
  resume() {
    this.state = 'recording'
  }
  stop() {
    this.state = 'inactive'
    // A real recorder hands over its last chunk, then says it stopped (both later).
    setTimeout(() => {
      this.ondataavailable?.({ data: chunk(`last-${this.mime}`) })
      this.onstop?.()
    }, 0)
  }
}

const chunk = (text: string, delay = 0): ChunkData => ({
  size: text.length,
  arrayBuffer: () => new Promise((r) => setTimeout(() => r(new TextEncoder().encode(text).buffer as ArrayBuffer), delay)),
})
const text = (b: ArrayBuffer) => new TextDecoder().decode(b)

function setup(opts: { refuse?: 'webcam' | 'mic'; busy?: boolean; windowsRefuses?: boolean; supported?: (m: string) => boolean } = {}) {
  const log: string[] = []
  const recorders: FakeRecorder[] = []
  const chunks: [string, string][] = []
  const screenTrack = new FakeTrack('video', 'screen', { width: 1920, height: 1080 })
  const soundTrack = new FakeTrack('audio', 'sound')
  const camTrack = new FakeTrack('video', 'cam')
  const micTrack = new FakeTrack('audio', 'mic')
  const meter = { level: vi.fn(() => 0.5), close: vi.fn() }
  let clock = 100
  const bridge = {
    grant: vi.fn(async (_g: { screenId: string; systemSound: boolean }) => {
      log.push('grant')
    }),
    sources: vi.fn(async () => [
      { id: 'screen:1:0', name: 'Screen 1', kind: 'screen' as const },
      { id: 'window:9:0', name: 'Notes', kind: 'window' as const },
    ]),
    chunk: vi.fn(async (kind: string, data: ArrayBuffer) => {
      chunks.push([kind, text(data)])
    }),
    started: vi.fn(),
    micRefused: vi.fn(async () => opts.windowsRefuses === true),
  }
  const deny = () => Object.assign(new Error('Permission denied'), { name: 'NotAllowedError' })
  const deps: CaptureDeps = {
    getDisplayMedia: vi.fn(async (c: { video: true; audio: boolean }) => {
      log.push('getDisplayMedia')
      return stream(c.audio ? [screenTrack, soundTrack] : [screenTrack])
    }),
    getUserMedia: vi.fn(async (c: { video?: unknown; audio?: unknown }) => {
      if (c.video) {
        if (opts.refuse === 'webcam') throw deny()
        return stream([camTrack])
      }
      if (opts.refuse === 'mic') throw deny()
      if (opts.busy) throw Object.assign(new Error('Could not start audio source'), { name: 'NotReadableError' })
      return stream([micTrack])
    }),
    makeStream: (tracks) => stream(tracks),
    makeRecorder: (s, mime, bps) => {
      const r = new FakeRecorder(s, mime, bps, log)
      recorders.push(r)
      return r
    },
    makeMeter: vi.fn(() => meter),
    isTypeSupported: opts.supported ?? ((m) => m !== 'video/x-matroska;codecs=avc1'),
    now: () => clock++,
    epoch: () => 1_796_000_000_000,
    bridge,
  }
  const cap = new Capture(deps)
  return { cap, deps, bridge, log, recorders, chunks, meter, tracks: { screenTrack, soundTrack, camTrack, micTrack } }
}

const ALL: RecSources = {
  screen: { id: 'screen:1:0', name: 'Screen 1' },
  systemSound: true,
  webcam: { id: 'cam1', name: 'HD Webcam' },
  mic: { id: 'mic1', name: 'USB Mic' },
}

describe('Capture', () => {
  it('records four sources with four recorders, screen and sound from one getDisplayMedia after the grant', async () => {
    const { cap, deps, bridge, log, recorders } = setup()
    const open = vi.fn(async () => {
      log.push('open')
    })
    await cap.start(ALL, open)
    expect(bridge.grant).toHaveBeenCalledWith({ screenId: 'screen:1:0', systemSound: true })
    expect(deps.getDisplayMedia).toHaveBeenCalledTimes(1)
    expect(deps.getDisplayMedia).toHaveBeenCalledWith({ video: true, audio: true })
    expect(log.indexOf('grant')).toBeLessThan(log.indexOf('getDisplayMedia'))
    expect(deps.getUserMedia).toHaveBeenCalledWith({ video: { deviceId: { exact: 'cam1' }, width: { ideal: 1920 }, height: { ideal: 1080 } } })
    expect(deps.getUserMedia).toHaveBeenCalledWith({ audio: { deviceId: { exact: 'mic1' } } })
    expect(recorders.map((r) => [r.mime, r.bps])).toEqual([
      ['video/webm;codecs=vp9', 12e6],
      ['audio/webm;codecs=opus', 160_000],
      ['video/webm;codecs=vp9', 4_000_000],
      ['audio/webm;codecs=opus', 160_000],
    ])
    // The screen's and the sound's streams hold only their own track.
    expect(recorders[0]!.stream.getTracks().map((t) => t.kind)).toEqual(['video'])
    expect(recorders[1]!.stream.getTracks().map((t) => t.kind)).toEqual(['audio'])
    expect(open).toHaveBeenCalledWith([
      { kind: 'screen', file: 'screen.rec.webm', mime: 'video/webm;codecs=vp9' },
      { kind: 'systemSound', file: 'sound.rec.webm', mime: 'audio/webm;codecs=opus' },
      { kind: 'webcam', file: 'webcam.rec.webm', mime: 'video/webm;codecs=vp9' },
      { kind: 'mic', file: 'mic.rec.webm', mime: 'audio/webm;codecs=opus' },
    ])
    // The files are open before any recorder starts; every recorder starts with 1-second chunks.
    expect(log.indexOf('open')).toBeLessThan(log.findIndex((l) => l.startsWith('start')))
    expect(recorders.every((r) => r.timeslice === 1000 && r.state === 'recording')).toBe(true)
  })

  it('starts every recorder in one tick', async () => {
    const { cap, recorders, deps } = setup()
    let seen = -1
    const make = deps.makeRecorder
    deps.makeRecorder = (s, mime, bps) => {
      const r = make(s, mime, bps) as FakeRecorder
      const start = r.start.bind(r)
      r.start = (ms) => {
        start(ms)
        if (seen === -1) {
          seen = 0
          queueMicrotask(() => {
            seen = recorders.filter((x) => x.state === 'recording').length
          })
        }
      }
      return r
    }
    await cap.start(ALL)
    expect(seen).toBe(4)
  })

  it('reports each recorder start time to the shell: the tick they were started in, not when their start event came', async () => {
    // Chromium fires `start` once a recorder has encoded its first data: a video recorder's comes ~0.3 s after an
    // audio one's, though both files begin with the first media after start() (the recorder smoke's synced beeps).
    const { cap, recorders, bridge, deps } = setup()
    await cap.start(ALL)
    deps.now() // time goes on before the events
    recorders[3]!.onstart?.()
    deps.now()
    recorders[0]!.onstart?.()
    expect(bridge.started.mock.calls).toEqual([
      ['mic', 100],
      ['screen', 100],
    ])
  })

  const VOICE: RecSources = { screen: null, systemSound: false, webcam: null, mic: { id: 'mic1', name: 'USB Mic' } }

  it('a voice: the mic as it is, open and metered through the countdown, its files only after it', async () => {
    const { cap, deps, log, recorders, meter, tracks } = setup()
    tracks.micTrack.settings.latency = 0.01
    let go!: () => void
    const ready = new Promise<void>((r) => (go = r))
    const open = vi.fn(async () => void log.push('open'))
    const started = cap.start(VOICE, open, { ready: () => ready })
    await vi.waitFor(() => expect(cap.micLevel()).toBe(0.5))
    expect(deps.getUserMedia).toHaveBeenCalledWith({ audio: { deviceId: { exact: 'mic1' }, echoCancellation: false, noiseSuppression: false, autoGainControl: false } })
    expect(open).not.toHaveBeenCalled()
    expect(recorders).toEqual([])
    go()
    await started
    expect(log).toEqual(['open', 'start audio/webm;codecs=opus'])
    expect(deps.makeMeter).toHaveBeenCalledTimes(1)
    expect(meter.close).not.toHaveBeenCalled()
    // When its first sound was made: 10 ms before it got here.
    recorders[0]!.onstart?.()
    expect(vi.mocked(deps.bridge.started)).toHaveBeenCalledWith('mic', 100, 1_796_000_000_000 - 10)
  })

  it('a voice called off in the countdown lets the mic go and opens no file', async () => {
    const { cap, tracks, meter } = setup()
    const open = vi.fn(async () => undefined)
    await expect(cap.start(VOICE, open, { ready: () => Promise.reject({ code: 'NothingRecorded', message: 'x' }) })).rejects.toMatchObject({ code: 'NothingRecorded' })
    expect(tracks.micTrack.stopped).toBe(true)
    expect(meter.close).toHaveBeenCalled()
    expect(open).not.toHaveBeenCalled()
  })

  it('the way in: measured since the mic was opened, else what the device says, else nothing', () => {
    const track = (over: Partial<TrackLike>): TrackLike => ({ kind: 'audio', label: '', stop: () => undefined, addEventListener: () => undefined, ...over }) as TrackLike
    expect(micDelay(track({ stats: { averageLatency: 23.5 }, getSettings: () => ({ latency: 0.01 }) }))).toBe(23.5)
    expect(micDelay(track({ stats: { averageLatency: 0 }, getSettings: () => ({ latency: 0.01 }) }))).toBe(10)
    expect(micDelay(track({ getSettings: () => ({}) }))).toBe(0)
    // Not a delay anybody has: a driver that counts in another unit.
    expect(micDelay(track({ getSettings: () => ({ latency: 12 }) }))).toBe(0)
    expect(micDelay(undefined)).toBe(0)
  })

  it('a mic that Windows refuses is said to be refused, though the driver calls it busy', async () => {
    await expect(setup({ busy: true, windowsRefuses: true }).cap.start(VOICE)).rejects.toMatchObject({ code: 'NoPermission', device: 'mic' })
    await expect(setup({ busy: true }).cap.start(VOICE)).rejects.toMatchObject({ code: 'DeviceBusy', device: 'mic' })
  })

  it('forwards chunks in order per source, even when one is slow to read', async () => {
    const { cap, recorders, bridge, chunks } = setup()
    await cap.start(ALL)
    const screen = recorders[0]!
    screen.ondataavailable?.({ data: chunk('s1', 30) })
    screen.ondataavailable?.({ data: chunk('s2', 0) })
    recorders[3]!.ondataavailable?.({ data: chunk('m1', 0) })
    screen.ondataavailable?.({ data: chunk('', 0) }) // empty: not sent
    await vi.waitFor(() => expect(chunks.length).toBe(3))
    expect(chunks.filter(([k]) => k === 'screen')).toEqual([
      ['screen', 's1'],
      ['screen', 's2'],
    ])
    expect(chunks).toContainEqual(['mic', 'm1'])
    expect(bridge.chunk).toHaveBeenCalledTimes(3)
  })

  it('pauses and resumes every recorder together', async () => {
    const { cap, recorders } = setup()
    await cap.start(ALL)
    cap.pause()
    expect(recorders.map((r) => r.state)).toEqual(['paused', 'paused', 'paused', 'paused'])
    cap.resume()
    expect(recorders.map((r) => r.state)).toEqual(['recording', 'recording', 'recording', 'recording'])
  })

  it('a track that ends stops only its recorder and marks it ended early', async () => {
    const { cap, recorders, tracks } = setup()
    const ended = vi.fn()
    cap.onSourceEnded = ended
    await cap.start(ALL)
    tracks.camTrack.end()
    expect(recorders.map((r) => r.state)).toEqual(['recording', 'recording', 'inactive', 'recording'])
    expect(ended).toHaveBeenCalledWith('webcam')
    // Pausing and resuming leave the ended one alone.
    cap.pause()
    cap.resume()
    expect(recorders[2]!.state).toBe('inactive')
    await cap.stop()
    expect(cap.endedEarly()).toEqual({ webcam: true })
  })

  it('a recorder that stops by itself, or fails, is a source that ended early, told once', async () => {
    const { cap, recorders } = setup()
    const ended = vi.fn()
    cap.onSourceEnded = ended
    await cap.start(ALL)
    recorders[2]!.stop()
    recorders[3]!.onerror?.()
    recorders[3]!.onerror?.()
    await vi.waitFor(() => expect(ended).toHaveBeenCalledTimes(2))
    expect(recorders.map((r) => r.state)).toEqual(['recording', 'recording', 'inactive', 'inactive'])
    await cap.stop()
    expect(ended).toHaveBeenCalledTimes(2)
    expect(Object.keys(cap.endedEarly())).toHaveLength(2)
    expect(cap.endedEarly().webcam).toBe(true)
  })

  it('stop waits for every last chunk, then lets go of the devices', async () => {
    const { cap, recorders, chunks, tracks, meter } = setup()
    await cap.start(ALL)
    await cap.stop()
    expect(recorders.every((r) => r.state === 'inactive')).toBe(true)
    expect(chunks.map(([k]) => k).sort()).toEqual(['mic', 'screen', 'systemSound', 'webcam'])
    expect(Object.values(tracks).every((t) => t.stopped)).toBe(true)
    expect(meter.close).toHaveBeenCalled()
  })

  it('measures the mic level for the bar', async () => {
    const { cap, deps } = setup()
    expect(cap.micLevel()).toBe(0)
    await cap.start(ALL)
    expect(deps.makeMeter).toHaveBeenCalledTimes(1)
    expect(cap.micLevel()).toBe(0.5)
  })

  it('camera refused: NoPermission naming Windows camera privacy settings; nothing opened, devices released', async () => {
    const { cap, tracks } = setup({ refuse: 'webcam' })
    const open = vi.fn(async () => undefined)
    const err = await cap.start(ALL, open).catch((e) => e)
    expect(err).toMatchObject({ code: 'NoPermission', device: 'camera' })
    expect(err.message).toContain('Settings › Privacy & security › Camera')
    expect(open).not.toHaveBeenCalled()
    expect(tracks.screenTrack.stopped && tracks.soundTrack.stopped).toBe(true)
  })

  it('mic refused: NoPermission naming Windows microphone privacy settings', async () => {
    const { cap, tracks } = setup({ refuse: 'mic' })
    const err = await cap.start(ALL).catch((e) => e)
    expect(err).toMatchObject({ code: 'NoPermission', device: 'mic' })
    expect(err.message).toContain('Settings › Privacy & security › Microphone')
    expect(tracks.camTrack.stopped).toBe(true)
  })

  it('no video codec: NoCodec before any device is asked for', async () => {
    const { cap, deps } = setup({ supported: () => false })
    await expect(cap.start(ALL)).rejects.toMatchObject({ code: 'NoCodec' })
    expect(deps.getDisplayMedia).not.toHaveBeenCalled()
  })

  it('a recorder that fails to start after the files opened: the others stop, every device is let go, a new start works', async () => {
    const { cap, deps, recorders, tracks, meter } = setup()
    const make = deps.makeRecorder
    let n = 0
    deps.makeRecorder = (s, mime, bps) => {
      const r = make(s, mime, bps) as FakeRecorder
      if (++n === 3) r.start = () => {
        throw Object.assign(new Error('the window closed'), { name: 'InvalidStateError' })
      }
      return r
    }
    await expect(cap.start(ALL, async () => undefined)).rejects.toMatchObject({ code: 'InvalidStateError' })
    expect(recorders.slice(0, 2).every((r) => r.state === 'inactive')).toBe(true)
    expect(Object.values(tracks).every((t) => t.stopped)).toBe(true)
    expect(meter.close).toHaveBeenCalled()
    // Nothing left over: stop does not wait for anything, and the next start is not refused as busy.
    await cap.stop()
    deps.makeRecorder = make
    await expect(cap.start(ALL)).resolves.toBeUndefined()
  })

  it('the screen could not be had (the window closed, or no grant): NoScreen', async () => {
    const { cap, deps } = setup()
    deps.getDisplayMedia = async () => {
      throw Object.assign(new Error('Permission denied'), { name: 'NotAllowedError' })
    }
    await expect(cap.start(ALL)).rejects.toMatchObject({ code: 'NoScreen' })
  })

  it('computer sound alone: grants the primary screen and keeps only the sound', async () => {
    const { cap, bridge, recorders, tracks } = setup()
    await cap.start({ screen: null, systemSound: true, webcam: null, mic: null })
    expect(bridge.grant).toHaveBeenCalledWith({ screenId: 'screen:1:0', systemSound: true })
    expect(recorders.map((r) => r.mime)).toEqual(['audio/webm;codecs=opus'])
    expect(tracks.screenTrack.stopped).toBe(true)
  })

  it('a default device is asked for without an exact id', async () => {
    const { cap, deps } = setup()
    await cap.start({ screen: null, systemSound: false, webcam: { id: 'default', name: 'Cam' }, mic: { id: 'default', name: 'Mic' } })
    expect(deps.getUserMedia).toHaveBeenCalledWith({ video: { width: { ideal: 1920 }, height: { ideal: 1080 } } })
    expect(deps.getUserMedia).toHaveBeenCalledWith({ audio: {} })
  })

  it("records the mic with Chromium's processing on (echo cancelling keeps the speakers' sound out of it: the computer sound has its own track)", async () => {
    const { cap, deps } = setup()
    await cap.start({ screen: null, systemSound: false, webcam: null, mic: { id: 'mic1', name: 'Mic' } })
    const asked = vi.mocked(deps.getUserMedia).mock.calls.map(([c]) => c as { audio?: Record<string, unknown> }).find((c) => c.audio)!.audio!
    for (const off of ['echoCancellation', 'noiseSuppression', 'autoGainControl']) expect(asked[off], off).not.toBe(false)
  })
})
