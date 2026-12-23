// The recorder page's bridge to the desktop shell (`ovsRecorder`, apps/desktop/src/recorderPreload.ts: that file's
// documented type is the contract, mirrored here). The page never talks to the core itself: the shell holds the
// recorder's registration and event connection, forwards the core's events, and makes the page's calls with the
// recorder's key. Failing bridge calls reject with {code, message}.
import type { Actor } from '@ovs/project'

export type SourceKind = 'screen' | 'systemSound' | 'webcam' | 'mic'
export type Phase = 'idle' | 'asking' | 'countdown' | 'recording' | 'paused' | 'saving' | 'done' | 'failed' | 'refused'
export type RecError = { code: string; message: string }
/** status 0: the core could not be reached. */
export type CoreReply = { ok: boolean; status: number; body: unknown }
export type CaptureSource = { id: string; name: string; kind: 'screen' | 'window' }
export type OpenSource = { kind: SourceKind; file: string; mime: string }

export type OvsRecorder = {
  /** The studio's kept language choice (read by i18n/prefs.ts as the store starts), or null. */
  languagePref?: unknown
  /** The studio's language choice each time it changes (i18n/index.ts startLanguage follows it). */
  onLanguage?(cb: (pref: unknown) => void): () => void
  /** GET/POST under /api/recorder and /api/recordings, GET /api/project (not register); the shell adds the key. */
  request(method: 'GET' | 'POST', path: string, body?: unknown): Promise<CoreReply>
  /** The core's `recording` and `recorder_command` events, and the shell's `core_restarted`. */
  onEvent(cb: (ev: { type: string; [k: string]: unknown }) => void): () => void
  /** Screens (the primary first) and windows, no thumbnails. */
  sources(): Promise<CaptureSource[]>
  /** The next getDisplayMedia gets exactly this screen or window; with the computer's sound only when systemSound. */
  grant(g: { screenId: string; systemSound: boolean }): Promise<void>
  open(o: { rel: string; recordingId: string; startedAt: number; utcOffsetMin: number; sources: OpenSource[] }): Promise<void>
  /** Rejects on a write error (onDiskError fires too). */
  chunk(kind: SourceKind, data: ArrayBuffer): Promise<void>
  /** `capturedAt`: the epoch ms at which its first sound was made (a voice). */
  started(kind: SourceKind, startMs: number, capturedAt?: number): void
  /** A voice being recorded: the countdown's number (0: it records) and the mic's level, for the studio. */
  live?(v: VoiceLive): void
  /** The system refuses the microphone to every app like OVS. */
  micRefused?(): Promise<boolean>
  finish(f: { endedEarly: Partial<Record<SourceKind, boolean>> }): Promise<void>
  ui(mode: 'hidden' | 'asking' | 'bar'): void
  phase(phase: Phase): void
  onDiskError(cb: (e: RecError) => void): () => void
}

export type VoiceLive = { count: number; level: number }

/** The bridge, in the recorder window only. */
export const recorderBridge = (): OvsRecorder | null => (globalThis as { ovsRecorder?: OvsRecorder }).ovsRecorder ?? null

/** A source as the core names it in a recording (crates/ovs-core/src/recording/state.rs `Sources`). */
export type RecSource = { id: string; name: string }
export type RecSources = { screen: RecSource | null; systemSound: boolean; webcam: RecSource | null; mic: RecSource | null }

/** The core's view of a recording (`Recording::view`). */
export type RecordingView = {
  id: string
  phase: Exclude<Phase, 'idle'>
  by: Actor
  note: string | null
  sources: RecSources
  timeline: boolean
  sequence: string
  /** Project-relative: `media/recordings/<folder>`. */
  dir: string
  askedAt: number
  startedAt: number | null
  /** Refused only: `denied`, `noAnswer` or `cancelled`. */
  reason: string | null
  error: RecError | null
  utcOffsetMin: number
  /** A voice recorded while the timeline plays: the frame it plays from, and when (epoch ms) it began to. */
  voice?: { at: number; playedAt?: number } | null
  result: unknown
  /** Recorded time (pauses excluded) as of `at` (epoch ms). */
  elapsedMs: number
  at: number
}

const PHASES: readonly string[] = ['asking', 'countdown', 'recording', 'paused', 'saving', 'done', 'failed', 'refused']

/** A view as the core sent it, or null when it is not one. */
export function viewOf(v: unknown): RecordingView | null {
  const o = v as Partial<RecordingView> | null
  if (!o || typeof o !== 'object' || typeof o.id !== 'string' || !PHASES.includes(o.phase as string)) return null
  if (!o.sources || typeof o.sources !== 'object' || !o.by || typeof o.by !== 'object') return null
  return o as RecordingView
}

/** Anything thrown, as {code, message} (keeping any other fields, such as a refused device). */
export function recError(e: unknown): RecError {
  const o = e as { code?: unknown; name?: unknown; message?: unknown } | null
  if (o && typeof o === 'object') {
    const code = typeof o.code === 'string' && o.code ? o.code : typeof o.name === 'string' && o.name ? o.name : 'Error'
    return { ...(o as object), code, message: typeof o.message === 'string' ? o.message : String(e) }
  }
  return { code: 'Error', message: String(e) }
}
