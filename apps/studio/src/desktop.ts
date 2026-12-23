// The desktop app's system file pickers (apps/desktop preload). In a plain browser there are none: callers then ask
// for a typed path instead.
export type PickRequest = ({ kind: 'newProject' } | { kind: 'openProject' } | { kind: 'importMedia' } | { kind: 'findMedia'; name?: string } | { kind: 'subtitleFile' } | { kind: 'subtitlesTo'; defaultPath?: string } | { kind: 'addonFile' } | { kind: 'lutFile' } | { kind: 'modelsFolder' } | { kind: 'renderTo'; defaultPath?: string; format?: string } | { kind: 'styleFile' } | { kind: 'styleTo'; defaultPath?: string }) & { lang?: string }

/** `platform` as Node names it (`win32`), `version` as the system does (`10.0.26100`). */
export type System = { platform: string; version: string }

type Bridge = {
  shell: string
  pick?: (req: PickRequest) => Promise<string[]>
  reveal?: (path: string) => Promise<boolean | void>
  /** The system OVS runs on. */
  system?: () => System
  /** In-app updates (the shell's updater); absent outside the desktop app. */
  updates?: UpdatesBridge
  /** The window's buttons, where the studio draws them (Windows, Linux); null on macOS (traffic lights). */
  windowButtons?: WindowButtons | null
  /** Recording (the shell's recorder window captures); absent outside the desktop app. */
  recorder?: RecorderBridge
  /** Closing while work runs, and notifications (the shell does both); absent outside the desktop app. */
  closing?: ClosingBridge
  notify?: NotifyBridge
}

/** apps/desktop/src/closing.ts: what closing does to a piece of work, and what to show. */
export type CloseFate = 'goesOn' | 'lost' | 'filesKept' | 'startsOver' | 'agentStops' | 'agentOutside' | 'restNotMade'
export type ClosePiece = { id: string; kind: string; name: string | null; label: string; waiting: boolean; progress: number; etaSec: number | null; fate: CloseFate }
export type CloseView =
  | { kind: 'idle' }
  | { kind: 'asking'; why: 'close' | 'update'; pieces: ClosePiece[]; waiting: boolean }
  | { kind: 'waiting'; why: 'close' | 'update' }
  | { kind: 'stayed'; why: 'close' | 'update'; failed: { id: string; kind: string; name: string | null; label: string }[] }
export type CloseAnswer = 'seen' | 'keep' | 'whenDone' | 'now' | 'open'
export type ClosingBridge = { get(): CloseView; onState(cb: (v: CloseView) => void): () => void; answer(a: CloseAnswer): void }

/** apps/desktop/src/notify.ts: the settings as the shell keeps them. */
export type NotifySettings = { on: boolean; sound: boolean; renders: boolean; made: boolean; installs: boolean; agent: boolean; mute: { from: number; until: number | null } | null }
export type NotifyState = { settings: NotifySettings; muted: boolean; windows: 'on' | 'off' | 'dev' }
export type MuteFor = 'hour' | 'morning' | 'always' | 'off'
export type NoteOpen = { to: 'jobs' | 'media' | 'library' | 'agent'; name?: string }
export type NotifyBridge = {
  get(): NotifyState
  onState(cb: (s: NotifyState) => void): () => void
  set(change: Partial<NotifySettings>): void
  mute(how: MuteFor): void
  test(): void
  openWindowsSettings(): void
  onOpen(cb: (to: NoteOpen) => void): () => void
}

/** A screen or window the Record dialog offers, with a 320 px thumbnail (a data URL). */
export type CaptureSource = { id: string; name: string; kind: 'screen' | 'window'; thumbnail: string }
/** The core's answer to a call the shell made for the studio; status 0: the core could not be reached. */
export type CoreReply = { ok: boolean; status: number; body: unknown }
/** apps/desktop/src/preload.ts `recorder`: the shell makes start and answer with the recorder's key (so the user's own
 * Record does not ask, and only the user answers an agent's ask). A call the shell refuses rejects with {code, message}. */
export type RecorderBridge = {
  sources(): Promise<CaptureSource[]>
  /** POST /api/recordings with this body. */
  start(body: unknown): Promise<CoreReply>
  /** A voice being recorded: the countdown's number (0: it records) and the mic's level, ten times a second. */
  onLive?(cb: (v: { count: number; level: number }) => void): () => void
  /** POST /api/recordings/{id}/answer {allow}. */
  answer(id: string, allow: boolean): Promise<CoreReply>
}

export type WindowButtons = {
  minimize: () => void
  toggleMaximize: () => void
  close: () => void
  isMaximized: () => boolean
  onMaximized: (cb: (maximized: boolean) => void) => () => void
}

const bridge = (): Bridge | undefined => (globalThis as { ovsDesktop?: Bridge }).ovsDesktop

/** The desktop window's buttons when the studio is to draw them; null elsewhere. */
export const windowButtons = (): WindowButtons | null => bridge()?.windowButtons ?? null

/** The shell's recorder bridge, or null outside the desktop app. */
export const studioRecorder = (): RecorderBridge | null => bridge()?.recorder ?? null

export const closingBridge = (): ClosingBridge | null => bridge()?.closing ?? null
export const notifyBridge = (): NotifyBridge | null => bridge()?.notify ?? null

/** What the shell's updater is doing (apps/desktop/src/updates.ts). `off`: no updater (dev, a browser).
 *  `available`: a newer version is out, to be downloaded by hand (a Mac). */
export type UpdateState =
  | { kind: 'off' }
  | { kind: 'idle' }
  | { kind: 'checking' }
  | { kind: 'upToDate' }
  | { kind: 'downloading'; version: string; percent: number }
  | { kind: 'ready'; version: string }
  | { kind: 'available'; version: string }
  | { kind: 'error'; message: string }
export type UpdatePrefs = { auto: boolean; beta: boolean }
export type ReleaseNotes = { version: string; notes: string }
export type UpdateInfo = { state: UpdateState; prefs: UpdatePrefs; version: string; whatsNew: ReleaseNotes | null; reopen: string | null; /** Whether OVS installs a new version by itself. */ installs: boolean }
export type UpdatesBridge = {
  get(): UpdateInfo | null
  onState(cb: (s: UpdateState) => void): () => void
  check(): void
  install(reopenDir: string | null): void
  /** The page of the version that is out, in the system's browser. */
  openPage(): void
  setPrefs(p: Partial<UpdatePrefs>): void
  seenWhatsNew(): void
}

/** The shell's updater, or null outside the desktop app. */
export const updatesBridge = (): UpdatesBridge | null => bridge()?.updates ?? null

/** The system OVS runs on, or null outside the desktop app. */
export const systemOf = (): System | null => bridge()?.system?.() ?? null

export const hasPickers = (): boolean => typeof bridge()?.pick === 'function'

/** Running in the desktop app (its window gets keys a browser keeps for itself, e.g. Ctrl+W). */
export const inDesktopApp = (): boolean => bridge() !== undefined

/** The chosen paths; empty when cancelled. Only call when `hasPickers()`. */
export async function pick(req: PickRequest): Promise<string[]> {
  return (await bridge()?.pick?.(req)) ?? []
}

export const baseName = (p: string): string => p.split(/[\\/]/).filter(Boolean).at(-1) ?? p

/** Whether the desktop app can show a file in its folder (Explorer / Finder). */
export const canReveal = (): boolean => typeof bridge()?.reveal === 'function'

/** Shows the file in its folder; false when the shell could not (no such place, or the call failed). */
export async function reveal(path: string): Promise<boolean> {
  try {
    return (await bridge()?.reveal?.(path)) !== false
  } catch {
    return false
  }
}
