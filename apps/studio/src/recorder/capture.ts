// The recorder's capture: one MediaRecorder per source (screen, computer sound, webcam, mic), all started in one tick
// on one performance.now() clock, each 1-second chunk handed to the shell in order (it appends them to the source's
// file). Screen and computer sound come from one getDisplayMedia (the shell grants exactly the chosen screen or
// window) split into two streams. Pause and resume act on every recorder together. A source whose track ends (a
// window closed, a camera unplugged) stops only its own recorder. The browser is injected (CaptureDeps) so tests use
// fakes; `browserCaptureDeps` is the real one.
import { recError, type CaptureSource, type OpenSource, type OvsRecorder, type RecError, type RecSources, type SourceKind } from './bridge'
import { AUDIO, AUDIO_BPS, CHUNK_MS, pickVideo, rawFile, screenBitrate, WEBCAM_BPS, type Codec } from './codecs'

/** What a recorder hands over: a Blob in the browser. */
export type ChunkData = { size: number; arrayBuffer(): Promise<ArrayBuffer> }
/** The part of a MediaRecorder the capture uses. */
export type RecorderLike = {
  readonly state: string
  start(timeslice: number): void
  pause(): void
  resume(): void
  stop(): void
  ondataavailable: ((e: { data: ChunkData }) => void) | null
  onstart: (() => void) | null
  onstop: (() => void) | null
  onerror: (() => void) | null
}
export type TrackLike = { readonly kind: string; stop(): void; addEventListener(type: 'ended', fn: () => void): void; getSettings?(): { width?: number; height?: number; latency?: number }; /** Chromium's own count of what the mic delivered (ms). */ readonly stats?: { readonly averageLatency?: number } }
export type StreamLike = { getTracks(): TrackLike[]; getVideoTracks(): TrackLike[]; getAudioTracks(): TrackLike[] }
/** The mic's level for the bar's meter, 0..1. */
export type Meter = { level(): number; close(): void }
type Ideal = { ideal: number }
type DeviceConstraint =
  | true
  | { deviceId?: { exact: string }; width?: Ideal; height?: Ideal; echoCancellation?: false; noiseSuppression?: false; autoGainControl?: false }
/** A webcam picture up to 1080p (Chromium's default is often 640×480). */
const CAMERA_SIZE = { width: { ideal: 1920 }, height: { ideal: 1080 } }
/* The mic keeps Chromium's processing (echo cancelling, noise suppression, automatic gain: on by default). Without a
 * headset the speakers' sound leaks into the mic; the computer sound already has its own track, so echo cancelling must
 * take it out here: it cannot be taken out in the edit. Task 12 review, 2026-12-09. A voice recorded while the timeline
 * plays is taken as it is (RAW): nothing plays meanwhile, and OVS's own noise removal, levels and tone can be undone. */
export const RAW = { echoCancellation: false, noiseSuppression: false, autoGainControl: false } as const

export type CaptureDeps = {
  getDisplayMedia(c: { video: true; audio: boolean }): Promise<StreamLike>
  getUserMedia(c: { video: DeviceConstraint } | { audio: DeviceConstraint }): Promise<StreamLike>
  makeStream(tracks: TrackLike[]): StreamLike
  makeRecorder(stream: StreamLike, mime: string, bps: number): RecorderLike
  makeMeter(stream: StreamLike): Meter
  isTypeSupported(mime: string): boolean
  /** performance.now(): every recorder's start on one clock. */
  now(): number
  /** Date.now(): the computer's clock, which the studio's window shares. */
  epoch(): number
  bridge: Pick<OvsRecorder, 'grant' | 'chunk' | 'started' | 'sources' | 'micRefused'>
}

/** How long the mic's sound takes to get here, in ms: as measured since it was opened, else as the device says. */
export function micDelay(t: TrackLike | undefined): number {
  const measured = t?.stats?.averageLatency
  const ms = typeof measured === 'number' && measured > 0 ? measured : (t?.getSettings?.().latency ?? 0) * 1000
  return ms > 0 && ms < 1000 ? ms : 0
}

/** A device the user's Windows settings refuse, missing or busy: the code says which, `device` which one. */
export type DeviceError = RecError & { device: 'camera' | 'mic' }

const WINDOWS_PLACE = { camera: 'Camera', mic: 'Microphone' } as const
const DEVICE_WORD = { camera: 'camera', mic: 'microphone' } as const

/** getUserMedia's failure in plain words (English: it goes to the core; the bar shows its own language by code). */
export function deviceError(device: 'camera' | 'mic', e: unknown): DeviceError | RecError {
  const name = (e as { name?: unknown } | null)?.name
  const word = DEVICE_WORD[device]
  if (name === 'NotAllowedError' || name === 'SecurityError')
    return { code: 'NoPermission', device, message: `OVS may not use the ${word}. Allow it in Windows Settings › Privacy & security › ${WINDOWS_PLACE[device]}.` }
  if (name === 'NotFoundError' || name === 'OverconstrainedError') return { code: 'NoDevice', device, message: `The ${word} is not connected.` }
  if (name === 'NotReadableError' || name === 'AbortError') return { code: 'DeviceBusy', device, message: `The ${word} is in use by another app. Close it there and try again.` }
  return recError(e)
}

/** getDisplayMedia's failure: the granted screen or window is gone (or the grant was used up), or it is busy. */
function displayError(e: unknown): RecError {
  const name = (e as { name?: unknown } | null)?.name
  if (name === 'NotReadableError') return { code: 'ScreenBusy', message: 'The screen could not be recorded right now.' }
  if (name === 'NotAllowedError' || name === 'NotFoundError' || name === 'AbortError' || name === 'InvalidStateError')
    return { code: 'NoScreen', message: 'The screen or window could not be recorded. It may have closed.' }
  return recError(e)
}

type Plan = { kind: SourceKind; stream: StreamLike; codec: Codec; bps: number }
/** `began`: its start() returned (only then does it say when it stopped). */
type Entry = { kind: SourceKind; rec: RecorderLike; tail: Promise<void>; stopped: Promise<void>; began: boolean }

export class Capture {
  /** A source ended before Stop (its recorder stopped; the others go on). */
  onSourceEnded?: (kind: SourceKind) => void
  /** A chunk could not be handed over (the disk is full): once. */
  onError?: (e: RecError) => void
  private entries: Entry[] = []
  private held: TrackLike[] = []
  private meter: Meter | null = null
  private early: Partial<Record<SourceKind, boolean>> = {}
  private failed = false
  private stopping = false
  /** performance.now() of the tick every recorder was started in. */
  private startedAt = 0
  /** A voice: the epoch ms at which its file's first sound was made. */
  private capturedAt: number | undefined

  constructor(private readonly deps: CaptureDeps) {}

  /**
   * Gets every source's stream, then `open`s the files (so a refused camera leaves no files behind), then starts every
   * recorder in one tick. On a failure every device is let go and the error is thrown as {code, message}.
   * `voice` (the mic alone, while the timeline plays): the mic as it is, and what to wait for once it is open (the
   * countdown), so that it is warm and its delay known when the recorder starts.
   */
  async start(sources: RecSources, open?: (files: OpenSource[]) => Promise<void>, voice?: { ready(): Promise<void> }): Promise<void> {
    if (this.entries.length) throw { code: 'Busy', message: 'A recording is already being captured.' } satisfies RecError
    const d = this.deps
    this.early = {}
    this.failed = false
    this.stopping = false
    const held: TrackLike[] = []
    const plan: Plan[] = []
    try {
      const video = sources.screen || sources.webcam ? pickVideo(d.isTypeSupported) : null
      if (sources.screen || sources.systemSound) {
        const screenId = sources.screen?.id ?? (await this.primaryScreen())
        await d.bridge.grant({ screenId, systemSound: sources.systemSound })
        const display = await d.getDisplayMedia({ video: true, audio: sources.systemSound }).catch((e: unknown) => {
          throw displayError(e)
        })
        held.push(...display.getTracks())
        const pictures = display.getVideoTracks()
        if (sources.screen && video) {
          if (!pictures.length) throw { code: 'NoScreen', message: 'The screen or window could not be recorded.' } satisfies RecError
          const size = pictures[0]!.getSettings?.() ?? {}
          plan.push({ kind: 'screen', stream: d.makeStream(pictures), codec: video, bps: screenBitrate(size.width || 1920, size.height || 1080) })
        } else for (const t of pictures) t.stop() // computer sound alone: the picture was only the way to it
        if (sources.systemSound) {
          const sound = display.getAudioTracks()
          if (!sound.length) throw { code: 'NoSystemSound', message: "The computer's sound could not be recorded." } satisfies RecError
          plan.push({ kind: 'systemSound', stream: d.makeStream(sound), codec: AUDIO, bps: AUDIO_BPS })
        }
      }
      if (sources.webcam && video) {
        const s = await this.device('camera', sources.webcam.id)
        held.push(...s.getTracks())
        plan.push({ kind: 'webcam', stream: s, codec: video, bps: WEBCAM_BPS })
      }
      if (sources.mic) {
        const s = await this.device('mic', sources.mic.id, !!voice)
        held.push(...s.getTracks())
        plan.push({ kind: 'mic', stream: s, codec: AUDIO, bps: AUDIO_BPS })
      }
      if (!plan.length) throw { code: 'NothingToRecord', message: 'No source was chosen.' } satisfies RecError
      if (voice) {
        this.watchLevel(plan)
        await voice.ready()
      }
      await open?.(plan.map((p) => ({ kind: p.kind, file: rawFile(p.kind, p.codec.ext), mime: p.codec.mime })))
    } catch (e) {
      for (const t of held) t.stop()
      this.meter?.close()
      this.meter = null
      throw recError(e)
    }
    this.held = held
    try {
      if (!voice) this.watchLevel(plan)
      this.entries = plan.map((p) => this.entry(p))
      // Together, in one tick: the files line up on one clock. Each file begins with its first media after start(),
      // so this tick is every file's start; Chromium's `start` event only says the recorder has encoded its first
      // data (a video recorder's comes ~0.3 s after an audio one's: the recorder smoke's synced beeps showed it).
      this.startedAt = d.now()
      this.capturedAt = voice ? d.epoch() - micDelay(held.find((t) => t.kind === 'audio')) : undefined
      for (const e of this.entries) {
        e.rec.start(CHUNK_MS)
        e.began = true
      }
    } catch (e) {
      // A recorder could not start (its window closed meanwhile): let go of everything; nothing keeps running.
      this.stopping = true
      for (const x of this.entries) if (x.began && x.rec.state !== 'inactive') x.rec.stop()
      this.release()
      throw recError(e)
    }
  }

  pause(): void {
    for (const e of this.entries) if (e.rec.state === 'recording') e.rec.pause()
  }

  resume(): void {
    for (const e of this.entries) if (e.rec.state === 'paused') e.rec.resume()
  }

  /** Stops every recorder, waits until each last chunk is handed over, then lets go of the devices. */
  async stop(): Promise<void> {
    this.stopping = true
    const entries = this.entries
    for (const e of entries) if (e.rec.state !== 'inactive') e.rec.stop()
    await Promise.all(entries.filter((e) => e.began).map((e) => e.stopped))
    await Promise.all(entries.map((e) => e.tail))
    this.release()
  }

  /** Lets go of the devices and the meter; no recorders are left. */
  private release(): void {
    for (const t of this.held) t.stop()
    this.meter?.close()
    this.meter = null
    this.held = []
    this.entries = []
  }

  micLevel(): number {
    return this.meter ? Math.min(1, Math.max(0, this.meter.level())) : 0
  }

  /** The sources that ended before Stop. */
  endedEarly(): Partial<Record<SourceKind, boolean>> {
    return { ...this.early }
  }

  private watchLevel(plan: readonly Plan[]): void {
    const mic = plan.find((p) => p.kind === 'mic')
    try {
      this.meter = mic ? this.deps.makeMeter(mic.stream) : null
    } catch {
      this.meter = null // no meter: the recording goes on
    }
  }

  private entry(p: Plan): Entry {
    const d = this.deps
    const rec = d.makeRecorder(p.stream, p.codec.mime, p.bps)
    let stopped = () => {}
    const e: Entry = { kind: p.kind, rec, tail: Promise.resolve(), stopped: new Promise<void>((r) => (stopped = r)), began: false }
    // The source is over before Stop: its track ended, or its encoder failed and the recorder stopped by itself.
    const over = () => {
      if (this.stopping || this.early[p.kind]) return
      this.early[p.kind] = true
      if (rec.state !== 'inactive') rec.stop()
      this.onSourceEnded?.(p.kind)
    }
    rec.onstop = () => {
      stopped()
      over()
    }
    rec.onerror = over
    rec.onstart = () => (this.capturedAt === undefined ? d.bridge.started(p.kind, this.startedAt) : d.bridge.started(p.kind, this.startedAt, this.capturedAt))
    rec.ondataavailable = (ev) => {
      const data = ev.data
      if (!data || data.size === 0) return
      // In order per source: the next chunk waits for the one before it.
      e.tail = e.tail
        .then(async () => {
          if (this.failed) return
          await d.bridge.chunk(p.kind, await data.arrayBuffer())
        })
        .catch((err) => {
          if (this.failed) return
          this.failed = true
          this.onError?.(recError(err))
        })
    }
    for (const t of p.stream.getTracks()) t.addEventListener('ended', over)
    return e
  }

  private async primaryScreen(): Promise<string> {
    const list: CaptureSource[] = await this.deps.bridge.sources()
    const s = list.find((x) => x.kind === 'screen')
    if (!s) throw { code: 'NoScreen', message: 'No screen to record the sound from.' } satisfies RecError
    return s.id
  }

  private async device(device: 'camera' | 'mic', id: string, raw = false): Promise<StreamLike> {
    const exact = id === 'default' ? {} : { deviceId: { exact: id } }
    const c: DeviceConstraint = device === 'camera' ? { ...exact, ...CAMERA_SIZE } : raw ? { ...exact, ...RAW } : exact
    try {
      return await this.deps.getUserMedia(device === 'camera' ? { video: c } : { audio: c })
    } catch (e) {
      // Some drivers say that a microphone Windows refuses is busy: Windows itself knows better.
      const refused = device === 'mic' && (await this.deps.bridge.micRefused?.().catch(() => false))
      throw deviceError(device, refused ? { name: 'NotAllowedError' } : e)
    }
  }
}

/** The mic level from Web Audio: the loudness (RMS, -60..0 dB) as 0..1. */
export function analyserMeter(stream: MediaStream): Meter {
  const ctx = new AudioContext()
  // A context made without a click may start suspended; the meter needs it running (it plays nothing).
  void ctx.resume().catch(() => undefined)
  const src = ctx.createMediaStreamSource(stream)
  const an = ctx.createAnalyser()
  an.fftSize = 1024
  src.connect(an)
  const buf = new Float32Array(an.fftSize)
  return {
    level() {
      an.getFloatTimeDomainData(buf)
      let sum = 0
      for (const v of buf) sum += v * v
      const rms = Math.sqrt(sum / buf.length)
      const db = rms > 0 ? 20 * Math.log10(rms) : -Infinity
      return Math.min(1, Math.max(0, (db + 60) / 60))
    },
    close() {
      src.disconnect()
      void ctx.close().catch(() => undefined)
    },
  }
}

/** The browser's capture, for the recorder window. */
export function browserCaptureDeps(bridge: OvsRecorder): CaptureDeps {
  const md = navigator.mediaDevices
  return {
    getDisplayMedia: (c) => md.getDisplayMedia(c) as Promise<StreamLike>,
    getUserMedia: (c) => md.getUserMedia(c) as Promise<StreamLike>,
    makeStream: (tracks) => new MediaStream(tracks as MediaStreamTrack[]) as StreamLike,
    makeRecorder: (s, mime, bps) =>
      new MediaRecorder(s as MediaStream, mime.startsWith('audio/') ? { mimeType: mime, audioBitsPerSecond: bps } : { mimeType: mime, videoBitsPerSecond: bps }) as unknown as RecorderLike,
    makeMeter: (s) => analyserMeter(s as MediaStream),
    isTypeSupported: (m) => MediaRecorder.isTypeSupported(m),
    now: () => performance.now(),
    epoch: () => Date.now(),
    bridge,
  }
}
