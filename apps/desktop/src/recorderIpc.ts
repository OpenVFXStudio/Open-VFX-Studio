// The recorder window's IPC (recording: Open-VFX-Studio-dev specs/2026-12-09-recording-design.md): its channels and the
// pure checks on what crosses them. Pure here (no electron or node import) so the preloads can bundle it and the rules
// are testable; recorder.ts wires them to Electron.
//
// Recorder page → main (only from the recorder window): REC_SOURCES, REC_GRANT, REC_OPEN, REC_CHUNK, REC_STARTED,
// REC_FINISH, REC_UI, REC_PHASE, REC_CORE, REC_LIVE, REC_MIC_REFUSED. Main → recorder page: REC_EVENT, REC_DISK_ERROR. The page never talks to
// the core itself: main holds its registration and event connection (recorderLink.ts). Studio → main (only from the studio window): STUDIO_REC_SOURCES, STUDIO_REC_START, STUDIO_REC_ANSWER.
// Main → studio: STUDIO_REC_LIVE (REC_LIVE passed on).

export const REC_SOURCES = 'ovs:rec-sources'
export const REC_GRANT = 'ovs:rec-grant'
export const REC_OPEN = 'ovs:rec-open'
export const REC_CHUNK = 'ovs:rec-chunk'
export const REC_STARTED = 'ovs:rec-started'
export const REC_FINISH = 'ovs:rec-finish'
export const REC_UI = 'ovs:rec-ui'
export const REC_PHASE = 'ovs:rec-phase'
/** The page's call to the core through main: (method, path, body) → {ok, status, body}. */
export const REC_CORE = 'ovs:rec-request-core'
/** A core event for the recorder (`recording`, `recorder_command`), as the core sent it. */
export const REC_EVENT = 'ovs:rec-event'
export const REC_DISK_ERROR = 'ovs:rec-disk-error'
/** A voice being recorded, ten times a second: the countdown's number (0: it records) and the mic's level. */
export const REC_LIVE = 'ovs:rec-live'
/** Whether Windows (or macOS) refuses the microphone to every app like OVS. */
export const REC_MIC_REFUSED = 'ovs:rec-mic-refused'
export const STUDIO_REC_LIVE = 'ovs:recorder-live'
export const STUDIO_REC_SOURCES = 'ovs:recorder-sources'
export const STUDIO_REC_START = 'ovs:recorder-start'
export const STUDIO_REC_ANSWER = 'ovs:recorder-answer'

export type SourceKind = 'screen' | 'systemSound' | 'webcam' | 'mic'
export const SOURCE_KINDS: readonly SourceKind[] = ['screen', 'systemSound', 'webcam', 'mic']
export const isSourceKind = (v: unknown): v is SourceKind => SOURCE_KINDS.includes(v as SourceKind)

/** The core's phases (crates/ovs-core/src/recording/state.rs), plus `idle` for no recording. */
export type Phase = 'idle' | 'asking' | 'countdown' | 'recording' | 'paused' | 'saving' | 'done' | 'failed' | 'refused'
const PHASES: readonly Phase[] = ['idle', 'asking', 'countdown', 'recording', 'paused', 'saving', 'done', 'failed', 'refused']
export const phaseOf = (v: unknown): Phase | null => (PHASES.includes(v as Phase) ? (v as Phase) : null)
/** Capturing (or about to): closing the studio asks first. */
export const isLive = (p: Phase): boolean => p === 'countdown' || p === 'recording' || p === 'paused'
/** Quitting or closing waits for these to end (stopping the live ones first). */
export const needsStop = (p: Phase): boolean => isLive(p) || p === 'saving'
const isSettled = (p: Phase): boolean => !needsStop(p)

export type UiMode = 'hidden' | 'asking' | 'bar'
export const uiModeOf = (v: unknown): UiMode | null => (v === 'hidden' || v === 'asking' || v === 'bar' ? v : null)

/** `device`: what the system keeps from OVS (`NoPermission`). */
export type RecError = { code: string; message: string; device?: 'screen' }
/** What a main-process handler answers: the page's side unwraps it (`unwrap`). */
export type IpcResult<T> = { value: T } | { error: RecError }

export type CoreSessionInfo = { port: number; token: string }
/** A screen or window the recorder can capture. */
export type CaptureSource = { id: string; name: string; kind: 'screen' | 'window' }
/** The studio's picker also gets a thumbnail (a 320 px data URL). */
export type StudioCaptureSource = CaptureSource & { thumbnail: string }
/** A source's thumbnail as a data URL, or '' when Windows has no picture of it (an empty image's data URL has no data
 * and shows as a broken picture; the dialog shows its own empty tile for ''). */
export function thumbnailUrl(img: { isEmpty(): boolean; toDataURL(): string } | undefined): string {
  if (!img || img.isEmpty()) return ''
  const url = img.toDataURL()
  return url.endsWith(',') ? '' : url
}

export type VoiceLive = { count: number; level: number }
/** What the page says of a voice, or null when it is not that. */
export function liveOf(v: unknown): VoiceLive | null {
  const o = v as Partial<Record<keyof VoiceLive, unknown>> | null
  if (!o || typeof o !== 'object' || typeof o.count !== 'number' || typeof o.level !== 'number' || !Number.isFinite(o.level)) return null
  if (!Number.isInteger(o.count) || o.count < 0 || o.count > 9) return null
  return { count: o.count, level: Math.min(1, Math.max(0, o.level)) }
}

export type OpenSource = { kind: SourceKind; file: string; mime: string }
export type OpenRequest = { rel: string; recordingId: string; startedAt: number; utcOffsetMin: number; sources: OpenSource[] }

const str = (v: unknown, max = 256): v is string => typeof v === 'string' && v.length > 0 && v.length <= max

/** The recorder page's `open` request, or null when it is not one. Paths and file names are checked again on disk. */
export function openRequest(v: unknown): OpenRequest | null {
  const r = v as Partial<Record<keyof OpenRequest, unknown>> | null
  if (!r || typeof r !== 'object') return null
  const { rel, recordingId, startedAt, utcOffsetMin, sources } = r
  if (!str(rel, 512) || !str(recordingId, 128)) return null
  if (typeof startedAt !== 'number' || !Number.isInteger(startedAt)) return null
  if (typeof utcOffsetMin !== 'number' || !Number.isInteger(utcOffsetMin) || Math.abs(utcOffsetMin) > 18 * 60) return null
  if (!Array.isArray(sources) || sources.length === 0 || sources.length > SOURCE_KINDS.length) return null
  const out: OpenSource[] = []
  for (const s of sources as unknown[]) {
    const o = s as Partial<Record<keyof OpenSource, unknown>> | null
    if (!o || !isSourceKind(o.kind) || !str(o.file, 128) || !str(o.mime, 128)) return null
    if (out.some((x) => x.kind === o.kind)) return null
    out.push({ kind: o.kind, file: o.file, mime: o.mime })
  }
  return { rel, recordingId, startedAt, utcOffsetMin, sources: out }
}

/** The page's grant: which screen or window the next getDisplayMedia gets, and whether with the computer's sound. */
export function grantRequest(v: unknown): { screenId: string; systemSound: boolean } | null {
  const r = v as { screenId?: unknown; systemSound?: unknown } | null
  if (!r || !str(r.screenId) || !/^(screen|window):/.test(r.screenId)) return null
  return { screenId: r.screenId, systemSound: r.systemSound === true }
}

/** The most one chunk may be (a 1-second chunk is a few MB). */
export const MAX_CHUNK = 64 * 1024 * 1024
/** A chunk's bytes: an ArrayBuffer or a typed-array view (no copy); anything else is null. */
export function toBytes(v: unknown): Uint8Array | null {
  // By tag, not instanceof: what IPC hands over may come from another realm.
  if (Object.prototype.toString.call(v) === '[object ArrayBuffer]') {
    const b = v as ArrayBuffer
    return b.byteLength <= MAX_CHUNK ? new Uint8Array(b) : null
  }
  if (ArrayBuffer.isView(v)) return v.byteLength <= MAX_CHUNK ? new Uint8Array(v.buffer, v.byteOffset, v.byteLength) : null
  return null
}

/** desktopCapturer's sources as the picker lists them: screens (the primary first), then windows. */
export function orderSources(sources: readonly { id: string; name: string; display_id: string }[], primaryDisplayId: string): CaptureSource[] {
  const screens = sources.filter((s) => s.id.startsWith('screen:'))
  const primary = screens.filter((s) => s.display_id === primaryDisplayId)
  const rest = screens.filter((s) => s.display_id !== primaryDisplayId)
  const windows = sources.filter((s) => s.id.startsWith('window:'))
  return [...primary.map((s) => ({ id: s.id, name: s.name, kind: 'screen' as const })), ...rest.map((s) => ({ id: s.id, name: s.name, kind: 'screen' as const })), ...windows.map((s) => ({ id: s.id, name: s.name, kind: 'window' as const }))]
}

/** A grant is used by the next getDisplayMedia; one not used within a minute is dropped. */
export const GRANT_TTL_MS = 60_000
export type Grant = { video: { id: string; name: string }; systemSound: boolean; at: number }
/** What a getDisplayMedia request gets: the granted source for the recorder's own frame, nothing for anyone else. */
export function displayGrant(
  grant: Grant | null,
  fromRecorder: boolean,
  audioRequested: boolean,
  now: number,
): { video: { id: string; name: string }; audio?: 'loopback' } | null {
  if (!grant || !fromRecorder || now - grant.at > GRANT_TTL_MS) return null
  return grant.systemSound && audioRequested ? { video: grant.video, audio: 'loopback' } : { video: grant.video }
}

/** Camera and mic (`media`) only for pages of the core's origin, and for the recorder page (it keeps running at an older
 * core's origin after a core restart); every other permission as before (allowed). */
export function mediaAllowed(permission: string, requestingUrl: string, coreOrigin: string, fromRecorder = false): boolean {
  if (permission !== 'media') return true
  if (fromRecorder) return true
  if (!coreOrigin) return false
  try {
    return new URL(requestingUrl).origin === coreOrigin
  } catch {
    return false
  }
}

/**
 * The system's own word on a camera or a microphone, after ours (`mediaAllowed`). macOS asks the user once for each program and each device (Chromium itself
 * may have made it ask by now); a device opened after a no may give black pictures and silence instead of an error, so the answer is looked at first. `ask`
 * is null where the system does not ask for programs.
 */
export async function systemAllows(permission: string, kinds: readonly ('video' | 'audio')[] | undefined, ask: ((device: 'camera' | 'microphone') => Promise<boolean>) | null): Promise<boolean> {
  if (permission !== 'media' || !ask) return true
  for (const kind of kinds ?? []) if (!(await ask(kind === 'video' ? 'camera' : 'microphone').catch(() => false))) return false
  return true
}

/** What a screen list is worth on a Mac: without the user's yes it is empty, or windows without names or pictures. `status` as Electron reports it. */
export const screenRefused = (platform: NodeJS.Platform, status: string): RecError | null =>
  platform !== 'darwin' || status === 'granted'
    ? null
    : { code: 'NoPermission', device: 'screen', message: 'OVS may not record the screen. Allow it in System Settings › Privacy & Security › Screen & System Audio Recording, then open OVS again.' }

export const recorderUrl = (s: CoreSessionInfo): string => `http://127.0.0.1:${s.port}/?view=recorder&token=${encodeURIComponent(s.token)}`

/** The recorder window's size per mode (DIP); the page draws its bar inside. */
export const RECORDER_SIZES = { bar: { width: 480, height: 72 }, asking: { width: 560, height: 220 } } as const
const TOP_MARGIN = 16
type Rect = { x: number; y: number; width: number; height: number }
/** Where the recorder goes: top centre of the primary display's work area; null when hidden. */
export function recorderBounds(mode: UiMode, workArea: Rect): Rect | null {
  if (mode === 'hidden') return null
  const size = RECORDER_SIZES[mode]
  return { x: workArea.x + Math.round((workArea.width - size.width) / 2), y: workArea.y + TOP_MARGIN, ...size }
}

/** Anything thrown, as {code, message}. */
export function recError(e: unknown): RecError {
  const o = e as { code?: unknown; message?: unknown } | null
  if (o && typeof o === 'object') {
    const message = typeof o.message === 'string' ? o.message : String(e)
    return { code: typeof o.code === 'string' && o.code ? o.code : 'Error', message, ...((o as { device?: unknown }).device === 'screen' ? { device: 'screen' as const } : {}) }
  }
  return { code: 'Error', message: String(e) }
}

/** A handler's answer on the page's side: its value, or its error thrown as {code, message}. */
export function unwrap<T>(r: unknown): T {
  const o = r as { value?: T; error?: unknown } | null
  if (o && typeof o === 'object' && 'error' in o) throw recError(o.error)
  if (o && typeof o === 'object' && 'value' in o) return o.value as T
  throw { code: 'Error', message: 'No answer from the desktop app.' } satisfies RecError
}

/** The recorder's phase as the page reports it, and waiting for it to settle (done, failed, refused or idle). */
export class PhaseWatch {
  private phase: Phase = 'idle'
  private readonly waiters = new Set<() => void>()

  get(): Phase {
    return this.phase
  }

  set(p: Phase): void {
    this.phase = p
    if (isSettled(p)) for (const w of [...this.waiters]) w()
  }

  /** Resolves with the phase once it has settled, or with the phase at the time limit. */
  settled(timeoutMs: number): Promise<Phase> {
    if (isSettled(this.phase)) return Promise.resolve(this.phase)
    return new Promise((resolve) => {
      const done = () => {
        clearTimeout(timer)
        this.waiters.delete(done)
        resolve(this.phase)
      }
      const timer = setTimeout(done, timeoutMs)
      this.waiters.add(done)
    })
  }
}

/** Files are opened only for the recording the core has: the page's id and folder must be the view's. */
/** The absolute project folder the core's view names for the recording (its own project: the files go there whatever
 * is open when the countdown ends), or null (an older core: ask which project is open). Windows (`C:\…`, `\\server\…`)
 * or POSIX absolute only. */
export function projectOfView(view: Record<string, unknown> | null): string | null {
  const p = view?.project
  if (typeof p !== 'string' || p.length > 4096 || p.includes('\0')) return null
  return /^[A-Za-z]:[\\/]/.test(p) || p.startsWith('\\\\') || p.startsWith('/') ? p : null
}

export function openMatchesView(req: Pick<OpenRequest, 'rel' | 'recordingId'>, view: Record<string, unknown> | null): boolean {
  return !!view && typeof view.id === 'string' && typeof view.dir === 'string' && view.id === req.recordingId && view.dir === req.rel
}

/**
 * Whether a navigation event means the recorder page is gone. Only a committed main-frame navigation (`did-navigate`):
 * `did-start-navigation` comes before the guard may block it, and frames or in-page navigations leave the page running.
 */
export function endsRecorderPage(e: { event: string; isMainFrame?: boolean; isSameDocument?: boolean }): boolean {
  return e.event === 'did-navigate'
}

/** What the core is told when it sends a command while no recorder page is loaded to act on it. */
export const RECORDER_NOT_RUNNING: RecError = {
  code: 'RecorderLost',
  message: 'The recording window was not running. What was recorded is kept; OVS offers it when the project opens.',
}

/**
 * The recording a core event is a command for that the recorder page must act on (`ask`, `start`, `pause`, `resume`,
 * `stop`), or null. Main answers such a command it cannot deliver (no page loaded: it is reloading after a crash, or
 * crashed too often to be reloaded) by failing that recording (`RECORDER_NOT_RUNNING`) instead of dropping it, so the
 * core never waits for a page that is not there. A source list is not answered: the core gives up on it after 5 s.
 */
export function undeliverable(ev: Record<string, unknown>): string | null {
  if (ev.type !== 'recorder_command') return null
  const c = ev.command as { do?: unknown; recording?: { id?: unknown } | null } | null | undefined
  if (!c || typeof c !== 'object' || !['ask', 'start', 'pause', 'resume', 'stop'].includes(c.do as string)) return null
  const id = c.recording?.id
  return typeof id === 'string' && id ? id : null
}

/** What the core is told when the recorder page dies or goes away while capturing. */
export const RECORDER_CRASHED: RecError = {
  code: 'RecorderCrashed',
  message: 'The recording window stopped. What was recorded is kept; OVS offers it when the project opens.',
}

/**
 * The recorder page is gone (crashed or replaced). While it was counting down, recording or paused: finish its files
 * if any were opened (the manifest says `stopped`, so recovery offers them; the page still says `countdown` while its
 * devices open after the files were), then report the recording failed to the core with the recorder's key.
 */
export async function settleLostPage(
  phase: Phase,
  files: { finish(endedEarly: Record<string, boolean>): Promise<void> } | null,
  view: Record<string, unknown> | null,
  post: (path: string, body: unknown) => Promise<unknown>,
): Promise<void> {
  if (phase !== 'countdown' && phase !== 'recording' && phase !== 'paused') return
  const id = view?.id
  if (typeof id !== 'string' || !id) return
  if (files) {
    try {
      await files.finish({})
    } catch {
      /* what reached the disk stays; recovery reads the manifest it has */
    }
  }
  await post(`/api/recordings/${encodeURIComponent(id)}/failed`, RECORDER_CRASHED)
}

/** Holds the recorder's link to the core until its page has loaded the first time: the core says Record is available as
 * soon as the recorder registers, and a Record pressed before the page can act on the command would fail. The latest
 * session wins; a waiting reopen (`prepare`, after a core restart) is kept. After the first load sessions pass straight
 * through (a page reloading after a crash keeps the link: commands it cannot take fail, recorder.ts). */
export class LinkGate {
  private loaded = false
  private pending: { s: CoreSessionInfo; prepare?: () => Promise<unknown> } | null = null

  constructor(private readonly connect: (s: CoreSessionInfo, prepare?: () => Promise<unknown>) => void) {}

  session(s: CoreSessionInfo, prepare?: () => Promise<unknown>): void {
    if (this.loaded) return this.connect(s, prepare)
    this.pending = { s, prepare: prepare ?? this.pending?.prepare }
  }

  pageLoaded(): void {
    if (this.loaded) return
    this.loaded = true
    const p = this.pending
    this.pending = null
    if (p) this.connect(p.s, p.prepare)
  }
}
