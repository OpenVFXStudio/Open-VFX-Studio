// Sandboxed preload of the recorder window only: the recorder page (the studio's `?view=recorder`) gets `ovsRecorder`.
// It captures with Chromium and streams its chunks here; the main process writes them into the project (recorder.ts,
// recordingFiles.ts). The page never talks to the core itself: the shell holds the recorder's registration and event
// connection (recorderLink.ts), forwards its events, and makes its calls with the current core and the recorder's key,
// so a core restart does not touch the page (it keeps capturing; the shell adopts the recording on the new core). The
// token in the page's URL is only for the studio's static page; the recorder's code must not use it. Failing bridge
// calls reject with {code, message}.
//
// The bridge as the page sees it (apps/studio mirrors this type):
//
//   type SourceKind = 'screen' | 'systemSound' | 'webcam' | 'mic'
//   type Phase = 'idle' | 'asking' | 'countdown' | 'recording' | 'paused' | 'saving' | 'done' | 'failed' | 'refused'
//   type RecError = { code: string; message: string }
//   type CoreReply = { ok: boolean; status: number; body: unknown }   // status 0: the core could not be reached
//   type OvsRecorder = {
//     /** The language the studio picked (its kept choice: 'system', 'en', 'ko', …), or null: the bar speaks it. */
//     languagePref: unknown
//     /** The studio's language choice each time the user changes it (the bar follows at once). */
//     onLanguage(cb: (pref: unknown) => void): () => void
//     /** A call to the core (GET/POST under /api/recorder and /api/recordings, GET /api/project; not register).
//      * The shell adds the token and the recorder's key. Anything else rejects with code Forbidden. */
//     request(method: 'GET' | 'POST', path: string, body?: unknown): Promise<CoreReply>
//     /** The core's `recording` events ({type: 'recording', recording: view | null, recorder}) and `recorder_command`
//      * events ({type: 'recorder_command', command: {do, recording?, requestId?}}), as the core sent them. Right after the
//      * page loads it gets one `recording` event with the current view. After a core restart the shell sends
//      * {type: 'core_restarted', recording: <the old view>, outcome}:
//      *   'adopted'  (was recording/paused) + {ok, status, body} of the new core's adopt: keep capturing. Until it
//      *              comes, the new core's `recording` events are held back (`recorder_command` events are not); right
//      *              after it, the latest of them follows. So the order is: core_restarted, then the new core's view;
//      *   'cancel'   (was counting down): stop the countdown, start no capture (no files);
//      *   'recovery' (was saving) + error {code: 'CoreRestarted', message}: show the failed state with that message
//      *              (the files say `stopped`; the new core offers them in recovery). */
//     onEvent(cb: (ev: { type: string; [k: string]: unknown }) => void): () => void
//     /** Screens (the primary first) and windows, no thumbnails. */
//     sources(): Promise<{ id: string; name: string; kind: 'screen' | 'window' }[]>
//     /** The next getDisplayMedia gets exactly this screen or window; with the computer's sound only when systemSound. */
//     grant(g: { screenId: string; systemSound: boolean }): Promise<void>
//     /** Opens the recording's files: `rel` is the view's `media/recordings/<folder>`; files `<kind>.rec.<mkv|webm>`
//      * (`systemSound` → `sound`). Writes recording.json (state `recording`). */
//     open(o: { rel: string; recordingId: string; startedAt: number; utcOffsetMin: number; sources: { kind: SourceKind; file: string; mime: string }[] }): Promise<void>
//     /** Appends one chunk to its source's file (in order per source); rejects on a write error (onDiskError fires too). */
//     chunk(kind: SourceKind, data: ArrayBuffer): Promise<void>
//     /** The source's MediaRecorder started at this time (performance.now() ms); `capturedAt`: the epoch ms at which its
//      * first sound was made (a voice). */
//     started(kind: SourceKind, startMs: number, capturedAt?: number): void
//     /** A voice being recorded: the countdown's number (0: recording) and the mic's level, for the studio. */
//     live(v: { count: number; level: number }): void
//     /** The system refuses the microphone to every app like OVS. */
//     micRefused(): Promise<boolean>
//     /** After the last chunk: the manifest says `stopped` (then POST /api/recordings/{id}/saved). */
//     finish(f: { endedEarly: Partial<Record<SourceKind, boolean>> }): Promise<void>
//     /** The window: hidden, asking (560×220, flashes the studio in the taskbar) or bar (480×72), top centre. */
//     ui(mode: 'hidden' | 'asking' | 'bar'): void
//     /** The recording's phase as the page knows it, for the shell's close and quit rules. */
//     phase(phase: Phase): void
//     /** A chunk could not be written (disk full): stop and keep what was saved. */
//     onDiskError(cb: (e: RecError) => void): () => void
//   }
import { contextBridge, ipcRenderer } from 'electron'
import { REC_CHUNK, REC_CORE, REC_DISK_ERROR, REC_EVENT, REC_FINISH, REC_GRANT, REC_LIVE, REC_MIC_REFUSED, REC_OPEN, REC_PHASE, REC_SOURCES, REC_STARTED, REC_UI, unwrap } from './recorderIpc.js' // bundled in by build.mjs
import { LANGUAGE_PREF_CHANNEL, RECORDER_LANGUAGE_CHANNEL } from './language.js'

/** The language choice the shell kept for the studio, read once before the page paints (as preload.ts does). */
let languagePref: unknown = null
try {
  languagePref = ipcRenderer.sendSync(LANGUAGE_PREF_CHANNEL)
} catch {
  /* the page falls back to its own storage */
}

const call = async <T>(channel: string, ...args: unknown[]): Promise<T> => unwrap<T>(await ipcRenderer.invoke(channel, ...args))
const listen = <T>(channel: string, cb: (v: T) => void): (() => void) => {
  const on = (_e: unknown, v: T) => cb(v)
  ipcRenderer.on(channel, on)
  return () => ipcRenderer.removeListener(channel, on)
}

contextBridge.exposeInMainWorld('ovsRecorder', {
  languagePref,
  onLanguage: (cb: (pref: unknown) => void) => listen(RECORDER_LANGUAGE_CHANNEL, cb),
  request: (method: string, path: string, body?: unknown) => call(REC_CORE, method, path, body),
  onEvent: (cb: (ev: unknown) => void) => listen(REC_EVENT, cb),
  sources: () => call(REC_SOURCES),
  grant: (g: unknown) => call<void>(REC_GRANT, g),
  open: (o: unknown) => call<void>(REC_OPEN, o),
  chunk: (kind: string, data: ArrayBuffer) => call<void>(REC_CHUNK, kind, data),
  started: (kind: string, startMs: number, capturedAt?: number): void => ipcRenderer.send(REC_STARTED, kind, startMs, capturedAt),
  live: (v: unknown): void => ipcRenderer.send(REC_LIVE, v),
  micRefused: () => call<boolean>(REC_MIC_REFUSED),
  finish: (f: unknown) => call<void>(REC_FINISH, f),
  ui: (mode: string): void => ipcRenderer.send(REC_UI, mode),
  phase: (phase: string): void => ipcRenderer.send(REC_PHASE, phase),
  onDiskError: (cb: (e: unknown) => void) => listen(REC_DISK_ERROR, cb),
})
