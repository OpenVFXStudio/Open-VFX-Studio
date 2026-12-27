// The recorder page's client (recording: Open-VFX-Studio-dev specs/2026-12-09-recording-design.md). It follows the core's
// commands as the shell forwards them (`recorder_command`: listSources, ask, start, pause, resume, stop) and the
// `recording` events, drives the capture, and answers through the bridge's `request` (the shell adds the recorder's
// key; the page never talks to the core itself). It keeps the bar's state (BarState) and tells the shell the window's
// mode (`ui`) and the recording's phase (`phase`, for the shell's close and quit rules).
import { recError, viewOf, type CaptureSource, type CoreReply, type OpenSource, type OvsRecorder, type Phase, type RecError, type RecordingView, type RecSources, type SourceKind } from './bridge'
import { Capture, browserCaptureDeps } from './capture'
import { t } from '../i18n'

/** A failure the bar shows: `code` picks the words in the user's language; `device` for camera, mic or (on a Mac) screen problems. */
export type BarError = RecError & { device?: 'camera' | 'mic' | 'screen' }

export type BarState =
  | { mode: 'hidden' }
  | { mode: 'asking'; view: RecordingView; /** The answer is on its way: the buttons wait. */ answering?: boolean }
  | { mode: 'countdown'; view: RecordingView; n: number }
  | { mode: 'recording'; view: RecordingView; paused: boolean; ended: SourceKind[]; diskFull: boolean }
  | { mode: 'saving'; view: RecordingView; diskFull: boolean }
  | { mode: 'failed'; error: BarError }

/** The part of Capture the client drives. */
export type CaptureLike = {
  start(sources: RecSources, open?: (files: OpenSource[]) => Promise<void>, voice?: { ready(): Promise<void> }): Promise<void>
  pause(): void
  resume(): void
  stop(): Promise<void>
  micLevel(): number
  endedEarly(): Partial<Record<SourceKind, boolean>>
  onSourceEnded?: (kind: SourceKind) => void
  onError?: (e: RecError) => void
}

export type MediaDevice = { deviceId: string; kind: string; label: string }

/** The cameras (`videoinput`) or mics (`audioinput`) to offer, named in the user's language (the recorder's list for
 * agents, and the studio's Record dialog). Chromium's `communications` entry repeats a device; `default` is named for
 * what it is, then the device behind it. */
export function deviceList(devices: readonly MediaDevice[], kind: 'videoinput' | 'audioinput'): { id: string; name: string }[] {
  const r = t().recording
  const cam = kind === 'videoinput'
  return devices
    .filter((x) => x.kind === kind && x.deviceId && x.deviceId !== 'communications')
    .map((x, i) => {
      if (x.deviceId === 'default') {
        const behind = x.label.replace(/^Default\s*-\s*/, '')
        return { id: x.deviceId, name: cam ? r.defaultCamera(behind) : r.defaultMic(behind) }
      }
      return { id: x.deviceId, name: x.label || (cam ? r.unnamedCamera(i + 1) : r.unnamedMic(i + 1)) }
    })
}

export type RecorderDeps = {
  bridge: OvsRecorder
  capture: CaptureLike
  enumerateDevices(): Promise<MediaDevice[]>
  /** The countdown's second (a timer in the page). */
  wait(ms: number): Promise<void>
  /** Wall clock, epoch ms (the files' start time). */
  now(): number
  /** Calls `fn` every `ms` until what it returns is called. */
  every(ms: number, fn: () => void): () => void
}

/** How often the studio hears of a voice's level. */
const LIVE_MS = 100

export const COUNTDOWN = [3, 2, 1] as const
export const ASK_TIMEOUT_MS = 120_000

const CORE_RESTARTED: RecError = { code: 'CoreRestarted', message: 'OVS restarted during the recording. What was recorded is kept; OVS offers it when the project opens.' }
const RECORDING_ENDED: RecError = { code: 'RecordingEnded', message: 'OVS ended the recording. What was recorded is kept; OVS offers it when the project opens.' }
const RECORDER_LOST: RecError = { code: 'RecorderLost', message: 'The recorder stopped while recording. What was recorded is kept; OVS offers it when the project opens.' }
const NOTHING_RECORDED: RecError = { code: 'NothingRecorded', message: 'Stopped before recording began.' }

type Stage = 'countdown' | 'capturing' | 'recording' | 'saving' | 'over'
type Session = {
  view: RecordingView
  stage: Stage
  /** The countdown is called off (stopped, or the core restarted): no capture may start. */
  cancelled: boolean
  /** Stop came while the devices were being opened. */
  stopAsked: boolean
  /** The core that knew this recording is gone: the files stay for recovery, nothing is saved. */
  restarted: boolean
  paused: boolean
  ended: SourceKind[]
  diskFull: boolean
  /** The countdown's number; 0 once it records (a voice: the studio shows it). */
  count: number
  /** Ends the countdown at once when it is called off. */
  callOff: () => void
  /** Why the core ended it while the devices were opening (begin() shows it once the files are kept). */
  endError: RecError | null
}

/** Taken over (the core restarted) or ended meanwhile (a function: the stage changes across awaits). */
const gone = (s: Session): boolean => s.restarted || s.stage === 'over'

const path = (id: string, what: string) => `/api/recordings/${encodeURIComponent(id)}/${what}`

/** A refused core call as {code, message}. */
function errorOf(r: CoreReply): RecError {
  const b = r.body as { error?: unknown; message?: unknown } | null
  return {
    code: typeof b?.error === 'string' ? b.error : r.status === 0 ? 'NoCore' : 'Error',
    message: typeof b?.message === 'string' ? b.message : `OVS answered ${r.status}.`,
  }
}

export class RecorderClient {
  private state: BarState = { mode: 'hidden' }
  private readonly listeners = new Set<() => void>()
  private session: Session | null = null
  /** The first `recording` event is the one the shell sends when the page loads. */
  private first = true
  private readonly offs: (() => void)[] = []

  constructor(private readonly d: RecorderDeps) {
    this.offs.push(d.bridge.onEvent((ev) => this.onEvent(ev)))
    this.offs.push(d.bridge.onDiskError((e) => this.guard(this.diskError(e))))
    d.capture.onSourceEnded = (kind) => this.sourceEnded(kind)
    d.capture.onError = (e) => this.guard(this.diskError(e))
  }

  // ── The bar's side ─────────────────────────────────────────────────────────────────────────────────────────────────
  getState = (): BarState => this.state

  subscribe = (fn: () => void): (() => void) => {
    this.listeners.add(fn)
    return () => this.listeners.delete(fn)
  }

  /** Recorded time (pauses excluded) at `now` (epoch ms), from the core's last view. */
  elapsedMs(now: number): number {
    const v = this.session?.view
    if (!v) return 0
    return Math.max(0, v.elapsedMs + (v.phase === 'recording' ? Math.max(0, now - v.at) : 0))
  }

  micLevel(): number {
    return this.d.capture.micLevel()
  }

  /** The user's answer to an agent's ask (only the recorder, holding its key, may give it). */
  async allow(): Promise<void> {
    await this.answer(true)
  }

  async dontAllow(): Promise<void> {
    await this.answer(false)
  }

  async pause(): Promise<void> {
    await this.ask('pause')
  }

  async resume(): Promise<void> {
    await this.ask('resume')
  }

  /** Stop asks the core; its `stop` command then stops the capture and saves. */
  async stop(): Promise<void> {
    await this.ask('stop')
  }

  /** Closes a failed bar. */
  close(): void {
    if (this.state.mode !== 'failed') return
    this.hide('idle')
  }

  dispose(): void {
    for (const off of this.offs) off()
    this.offs.length = 0
  }

  // ── Events ─────────────────────────────────────────────────────────────────────────────────────────────────────────
  private onEvent(ev: { type: string; [k: string]: unknown }): void {
    if (ev.type === 'recording') this.onRecording(viewOf(ev.recording))
    else if (ev.type === 'recorder_command') {
      const c = (ev.command ?? {}) as { do?: unknown; recording?: unknown; requestId?: unknown }
      const v = viewOf(c.recording)
      if (c.do === 'listSources' && typeof c.requestId === 'string') void this.reply(c.requestId).catch(() => undefined)
      else if (!v) return
      else if (c.do === 'ask') this.asking(v)
      else if (c.do === 'start') this.guard(this.begin(v))
      else if (c.do === 'pause') this.pausedBy(v, true)
      else if (c.do === 'resume') this.pausedBy(v, false)
      else if (c.do === 'stop') this.guard(this.end(v))
    } else if (ev.type === 'core_restarted') this.guard(this.restarted(ev))
  }

  private onRecording(v: RecordingView | null): void {
    const first = this.first
    this.first = false
    if (!v) return
    const s = this.session
    if (s && s.view.id === v.id) {
      s.view = v
      if (s.stage === 'saving' && v.phase === 'done') this.done(s)
      else if (s.stage === 'saving' && v.phase === 'failed') this.fail(s, v.error ?? { code: 'Error', message: '' })
      else if (s.stage !== 'saving' && (v.phase === 'done' || v.phase === 'failed' || v.phase === 'refused')) this.coreEnded(s, v.error ?? RECORDING_ENDED)
      // The core's view wins when its command was lost (commands are fire-and-forget; a link reconnecting as the user
      // pressed Stop, a page reloading): saving → end it; paused or recording → pause or resume the capture to match.
      else if (v.phase === 'saving' && s.stage !== 'saving') this.guard(this.end(v))
      else if ((v.phase === 'paused' || v.phase === 'recording') && (v.phase === 'paused') !== s.paused) this.pausedBy(v, v.phase === 'paused')
      else this.show(s)
      return
    }
    if (s) return
    if (v.phase === 'asking') return this.asking(v)
    // Asked and now refused (Don't allow, no answer, cancelled): the bar goes. Counting down: `start` follows.
    if (this.state.mode === 'asking' && this.state.view.id === v.id) {
      if (v.phase !== 'countdown') this.hide('refused')
      return
    }
    // The page was (re)loaded while the core thinks it captures: the old page's capture is gone; its files stay.
    if (first && (v.phase === 'countdown' || v.phase === 'recording' || v.phase === 'paused')) {
      void this.d.bridge.request('POST', path(v.id, 'failed'), RECORDER_LOST)
      this.showFailed(RECORDER_LOST)
    }
  }

  private async reply(requestId: string): Promise<void> {
    // macOS may keep the screen from OVS: the list is empty then, and `note` tells the agent why and where to allow it.
    let note: string | undefined
    const noList = (e: unknown): CaptureSource[] => {
      const { code, message } = recError(e)
      if (code === 'NoPermission') note = message
      return []
    }
    const [list, devices] = await Promise.all([this.d.bridge.sources().catch(noList), this.d.enumerateDevices().catch(() => [] as MediaDevice[])])
    const result = {
      screens: list.filter((s) => s.kind === 'screen').map(({ id, name }) => ({ id, name })),
      windows: list.filter((s) => s.kind === 'window').map(({ id, name }) => ({ id, name })),
      cameras: deviceList(devices, 'videoinput'),
      mics: deviceList(devices, 'audioinput'),
      utcOffsetMin: -new Date().getTimezoneOffset(),
      ...(note ? { note } : {}),
    }
    await this.d.bridge.request('POST', '/api/recorder/reply', { requestId, result })
  }

  private asking(v: RecordingView): void {
    if (this.session) return
    this.set({ mode: 'asking', view: v })
    this.d.bridge.ui('asking')
    this.d.bridge.phase('asking')
  }

  /** `start`: the bar, 3-2-1, then the devices, the files and every recorder; then `started` (or `failed`). */
  private async begin(v: RecordingView): Promise<void> {
    if (this.session) return
    let callOff = () => {}
    const off = new Promise<void>((r) => (callOff = r))
    const s: Session = { view: v, stage: 'countdown', cancelled: false, stopAsked: false, restarted: false, paused: false, ended: [], diskFull: false, count: 0, callOff, endError: null }
    this.session = s
    // A voice while the timeline plays: the studio is what is looked at, and it shows the countdown, the level and Stop.
    this.d.bridge.ui(v.voice ? 'hidden' : 'bar')
    this.d.bridge.phase('countdown')
    const countDown = async () => {
      for (const n of COUNTDOWN) {
        if (s.cancelled) return
        s.count = n
        this.set({ mode: 'countdown', view: s.view, n })
        if (v.voice) this.tellStudio(s)
        await Promise.race([this.d.wait(1000), off])
      }
      if (s.cancelled) return
      s.count = 0
      s.stage = 'capturing'
    }
    if (!v.voice) {
      await countDown()
      if (s.cancelled) return
    }
    // A voice opens the mic first and counts then: a refused one is known at once, and it is warm when the count ends.
    const voice = v.voice
      ? {
          ready: async () => {
            const stop = this.d.every(LIVE_MS, () => (this.session === s && s.stage !== 'saving' && s.stage !== 'over' ? this.tellStudio(s) : stop()))
            await countDown()
            if (s.cancelled) throw NOTHING_RECORDED
          },
        }
      : undefined
    let opened = false
    try {
      await this.d.capture.start(v.sources, async (files) => {
        if (s.cancelled) throw NOTHING_RECORDED
        await this.d.bridge.open({ rel: v.dir, recordingId: v.id, startedAt: Math.round(this.d.now()), utcOffsetMin: v.utcOffsetMin, sources: files })
        opened = true
      }, ...(voice ? [voice] : []))
    } catch (e) {
      // Called off in a voice's countdown: that was dealt with there.
      if (s.cancelled && s.stage === 'over' && !opened) return
      // Files already open (a recorder failed to start): finish them (`stopped`) so they are kept for recovery.
      if (opened) await this.d.bridge.finish({ endedEarly: {} }).catch(() => undefined)
      // Called off: files kept for recovery say why; none opened: the core's reason, or (a restart) nothing to say.
      if (s.cancelled) return opened ? this.fail(s, s.endError ?? CORE_RESTARTED) : s.endError ? this.fail(s, s.endError) : this.drop(s)
      const err = recError(e)
      await this.d.bridge.request('POST', path(v.id, 'failed'), { code: err.code, message: err.message })
      return this.fail(s, err)
    }
    if (s.cancelled && opened) return this.abandon(s, s.endError ?? CORE_RESTARTED)
    s.stage = 'recording'
    if (s.paused) this.d.capture.pause()
    this.show(s)
    this.d.bridge.phase(s.paused ? 'paused' : 'recording')
    const started = await this.d.bridge.request('POST', path(v.id, 'started'))
    if (s.stopAsked) return this.end(s.view)
    // The core refused (it ended the recording meanwhile): keep the files for recovery. Status 0 (no core): the shell's
    // restart handling decides.
    if (!started.ok && started.status !== 0 && s.stage === 'recording') return this.abandon(s, errorOf(started))
  }

  private tellStudio(s: Session): void {
    this.d.bridge.live?.({ count: s.count, level: this.d.capture.micLevel() })
  }

  private pausedBy(v: RecordingView, paused: boolean): void {
    const s = this.session
    if (!s || s.view.id !== v.id || (s.stage !== 'recording' && s.stage !== 'capturing')) return
    s.view = v
    // Already so (the `recording` event and the command both say it).
    if (s.stage === 'recording' && s.paused === paused) return this.show(s)
    s.paused = paused
    if (s.stage === 'capturing') return // applied once the recorders run
    if (paused) this.d.capture.pause()
    else this.d.capture.resume()
    this.show(s)
    this.d.bridge.phase(paused ? 'paused' : 'recording')
  }

  /** `stop`: every last chunk, the files finished (`stopped`), then saved. Stopped while counting down: nothing. */
  private async end(v: RecordingView): Promise<void> {
    const s = this.session
    if (!s || s.view.id !== v.id) return
    if (s.stage === 'countdown') {
      s.cancelled = true
      s.stage = 'over'
      s.callOff()
      if (this.session === s) this.session = null
      this.hide('failed')
      await this.d.bridge.request('POST', path(v.id, 'failed'), NOTHING_RECORDED)
      return
    }
    if (s.stage === 'capturing') {
      s.stopAsked = true
      return
    }
    if (s.stage !== 'recording') return
    s.view = v.phase === 'saving' ? v : s.view
    s.stage = 'saving'
    this.show(s)
    this.d.bridge.phase('saving')
    await this.d.capture.stop()
    try {
      await this.d.bridge.finish({ endedEarly: this.d.capture.endedEarly() })
    } catch (e) {
      if (gone(s)) return
      const err = recError(e)
      await this.d.bridge.request('POST', path(v.id, 'failed'), { code: err.code, message: err.message })
      return this.fail(s, err)
    }
    if (gone(s)) return
    const r = await this.d.bridge.request('POST', path(v.id, 'saved'))
    if (gone(s)) return
    const after = viewOf(r.body)
    if (!r.ok) this.fail(s, errorOf(r))
    else if (after?.phase === 'done') this.done(s)
    else if (after?.phase === 'failed') this.fail(s, after.error ?? { code: 'Error', message: '' })
    // Still saving: the `recording` event says when it is done.
  }

  /** The shell restarted the core: `adopted` goes on; `cancel` drops a countdown; `recovery` leaves a save to recovery. */
  private async restarted(ev: { [k: string]: unknown }): Promise<void> {
    const s = this.session
    const v = viewOf(ev.recording)
    if (!s || !v || s.view.id !== v.id || s.stage === 'over') return
    // Still opening the devices: begin() drops it, or keeps the files for recovery once they are open.
    if (s.stage === 'capturing' && !(ev.outcome === 'adopted' && ev.ok === true)) {
      s.cancelled = true
      return
    }
    if (ev.outcome === 'adopted') {
      const adopted = ev.ok === true ? viewOf(ev.body) : null
      if (ev.ok === true) {
        if (adopted) s.view = adopted
        return this.show(s)
      }
      return this.abandon(s, CORE_RESTARTED)
    }
    if (ev.outcome === 'cancel') {
      s.cancelled = true
      if (s.stage === 'countdown') return this.drop(s)
      if (s.stage === 'recording') return this.abandon(s, CORE_RESTARTED)
      return
    }
    if (ev.outcome === 'recovery') {
      const err = ev.error as RecError | undefined
      const shown: RecError = { code: 'CoreRestarted', message: typeof err?.message === 'string' ? err.message : CORE_RESTARTED.message }
      if (s.stage === 'saving') {
        s.restarted = true
        return this.fail(s, shown)
      }
      return this.abandon(s, shown)
    }
  }

  /** The core cannot take this recording any more: stop the capture and keep the files (`stopped`) for recovery. */
  private async abandon(s: Session, err: RecError): Promise<void> {
    if (gone(s)) return
    s.restarted = true
    s.stage = 'saving'
    this.show(s)
    this.d.bridge.phase('saving')
    await this.d.capture.stop()
    await this.d.bridge.finish({ endedEarly: this.d.capture.endedEarly() }).catch(() => undefined)
    this.fail(s, err)
  }

  /** A chunk could not be written (disk full): stop, keeping what was saved. */
  private async diskError(_e: RecError): Promise<void> {
    const s = this.session
    if (!s || s.diskFull || s.stage === 'over') return
    s.diskFull = true
    this.show(s)
    if (s.stage !== 'recording') return
    const r = await this.d.bridge.request('POST', path(s.view.id, 'stop'))
    if (!r.ok && s.stage === 'recording') await this.abandon(s, { code: 'DiskFull', message: 'The disk is full. What was recorded is kept.' })
  }

  private sourceEnded(kind: SourceKind): void {
    const s = this.session
    if (!s || s.ended.includes(kind)) return
    s.ended = [...s.ended, kind]
    this.show(s)
    // Nothing left to record (the only window closed): stop, saving what there is.
    const src = s.view.sources
    const planned: SourceKind[] = [...(src.screen ? ['screen' as const] : []), ...(src.systemSound ? ['systemSound' as const] : []), ...(src.webcam ? ['webcam' as const] : []), ...(src.mic ? ['mic' as const] : [])]
    if (s.stage === 'recording' && planned.every((k) => s.ended.includes(k))) this.guard(this.ask('stop'))
  }

  /** The core ended a recording the page still counts down, opens or captures. */
  private coreEnded(s: Session, err: RecError): void {
    if (s.stage === 'countdown') {
      s.cancelled = true
      return this.drop(s)
    }
    if (s.stage === 'capturing') {
      s.cancelled = true
      s.endError = err
      return
    }
    if (s.stage === 'recording') this.guard(this.abandon(s, err))
  }

  /** A chain the page started without waiting (commands, events): a throw shows failed instead of getting lost. */
  private guard(p: Promise<unknown>): void {
    p.catch((e: unknown) => this.crashed(e))
  }

  private async crashed(e: unknown): Promise<void> {
    const s = this.session
    if (!s || s.stage === 'over') return
    const err = recError(e)
    s.restarted = true // nothing else acts on it now
    s.stage = 'saving'
    await this.d.capture.stop().catch(() => undefined)
    await this.d.bridge.finish({ endedEarly: this.d.capture.endedEarly() }).catch(() => undefined)
    await this.d.bridge.request('POST', path(s.view.id, 'failed'), { code: err.code, message: err.message }).catch(() => undefined)
    this.fail(s, err)
  }

  // ── State ──────────────────────────────────────────────────────────────────────────────────────────────────────────
  private async answer(allow: boolean): Promise<void> {
    if (this.state.mode !== 'asking' || this.state.answering) return
    const view = this.state.view
    this.set({ mode: 'asking', view, answering: true })
    const r = await this.d.bridge.request('POST', path(view.id, 'answer'), { allow }).catch((e: unknown) => ({ ok: false, status: 0, body: recError(e) }))
    if (this.state.mode !== 'asking' || this.state.view.id !== view.id) return
    // Answered no, or too late (the ask already ended): the bar goes. Allowed: `start` follows.
    if (!allow || !r.ok) this.hide('refused')
    else this.set({ mode: 'asking', view: this.state.view, answering: false })
  }

  private async ask(what: 'pause' | 'resume' | 'stop'): Promise<void> {
    const s = this.session
    if (!s || s.stage === 'over' || s.stage === 'saving') return
    await this.d.bridge.request('POST', path(s.view.id, what))
  }

  /** The bar for the session's stage. */
  private show(s: Session): void {
    if (this.session !== s) return
    if (s.stage === 'recording') this.set({ mode: 'recording', view: s.view, paused: s.paused, ended: s.ended, diskFull: s.diskFull })
    else if (s.stage === 'saving') this.set({ mode: 'saving', view: s.view, diskFull: s.diskFull })
    else if (s.stage === 'countdown' && this.state.mode === 'countdown') this.set({ ...this.state, view: s.view })
  }

  private done(s: Session): void {
    s.stage = 'over'
    if (this.session === s) this.session = null
    this.hide('done')
  }

  private fail(s: Session, err: BarError): void {
    s.stage = 'over'
    if (this.session === s) this.session = null
    // The studio says why a voice failed, from the core's view; not when there was no core to tell.
    if (s.view.voice && err.code !== CORE_RESTARTED.code) return this.hide('failed')
    this.showFailed(err)
  }

  /** Called off with nothing captured: the bar goes. */
  private drop(s: Session): void {
    s.stage = 'over'
    s.callOff()
    if (this.session === s) this.session = null
    this.hide('idle')
  }

  private showFailed(err: BarError): void {
    this.set({ mode: 'failed', error: err })
    this.d.bridge.ui('bar')
    this.d.bridge.phase('failed')
  }

  private hide(phase: Phase): void {
    this.set({ mode: 'hidden' })
    this.d.bridge.ui('hidden')
    this.d.bridge.phase(phase)
  }

  private set(s: BarState): void {
    this.state = s
    for (const fn of [...this.listeners]) fn()
  }
}

export function runRecorder(deps: RecorderDeps): RecorderClient {
  return new RecorderClient(deps)
}

/** The recorder window's own client: Chromium's capture and devices, the page's timers and clock. */
export function runBrowserRecorder(bridge: OvsRecorder): RecorderClient {
  return runRecorder({
    bridge,
    capture: new Capture(browserCaptureDeps(bridge)),
    enumerateDevices: () => navigator.mediaDevices.enumerateDevices(),
    wait: (ms) => new Promise((r) => setTimeout(r, ms)),
    now: () => Date.now(),
    every: (ms, fn) => {
      const t = setInterval(fn, ms)
      return () => clearInterval(t)
    },
  })
}
