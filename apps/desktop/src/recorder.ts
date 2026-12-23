// The recorder window (recording: Open-VFX-Studio-dev specs/2026-12-09-recording-design.md): a small always-on-top window,
// hidden while idle and left out of screen capture, that loads the core's page in recorder mode. The page captures; this
// side lists the screens and windows, grants the one chosen to its getDisplayMedia, writes its chunks into the project
// (recordingFiles.ts), holds its connection to the core (recorderLink.ts: registration, events, its calls, adopting a
// recording after a core restart), makes the studio's start and answer with the recorder's key, and stops and saves a
// recording on close or quit. The checks are pure in recorderIpc.ts; this file only wires them to Electron.
import path from 'node:path'
import { BrowserWindow, desktopCapturer, ipcMain, screen, session as sessions, systemPreferences, type IpcMainEvent, type IpcMainInvokeEvent, type WebContents } from 'electron'
import type { CoreSession } from './chooseCore.js'
import { RECORDER_LANGUAGE_CHANNEL } from './language.js'
import {
  displayGrant,
  endsRecorderPage,
  grantRequest,
  isLive,
  isSourceKind,
  liveOf,
  mediaAllowed,
  needsStop,
  openMatchesView,
  projectOfView,
  openRequest,
  orderSources,
  phaseOf,
  PhaseWatch,
  recError,
  settleLostPage,
  recorderBounds,
  recorderUrl,
  screenRefused,
  systemAllows,
  REC_CHUNK,
  REC_CORE,
  REC_DISK_ERROR,
  REC_EVENT,
  REC_FINISH,
  REC_GRANT,
  REC_LIVE,
  REC_MIC_REFUSED,
  REC_OPEN,
  REC_PHASE,
  REC_SOURCES,
  REC_STARTED,
  REC_UI,
  LinkGate,
  RECORDER_NOT_RUNNING,
  RECORDER_SIZES,
  STUDIO_REC_ANSWER,
  STUDIO_REC_LIVE,
  STUDIO_REC_SOURCES,
  STUDIO_REC_START,
  toBytes,
  uiModeOf,
  undeliverable,
  type CaptureSource,
  type Grant,
  type IpcResult,
  type Phase,
  type RecError,
  type StudioCaptureSource,
  thumbnailUrl,
} from './recorderIpc.js'
import { RecorderLink, type CoreReply, type LinkSocket } from './recorderLink.js'
import { placementOf, recordingDir, SourceFiles, voiceOf } from './recordingFiles.js'
import { restartAllowed } from './recovery.js'

export type RecorderDeps = {
  /** The core's address and token now (a restarted core has new ones). */
  session: () => CoreSession | null
  /** The core's origin now (http://127.0.0.1:<port>). */
  origin: () => string
  /** The studio window (flashed in the taskbar while the recorder asks). */
  studio: () => BrowserWindow | null
  /** The studio's navigation guard (main.ts). */
  guard: (wc: WebContents) => void
  /** The recorder page died: keep a crash report. */
  onCrash: (reason: string, exitCode: number, url: string) => void
}

export type Recorder = {
  /** The phase the recorder page last reported. */
  phase(): Phase
  /** A new core (restarted): `prepare` (reopening the project) runs first, then the recorder registers on it and adopts
   * the running recording. The page keeps capturing and is not reloaded. */
  setSession(s: CoreSession, prepare?: () => Promise<unknown>): void
  /** Stops a live recording through the core and waits until it is saved (done or failed), at most `timeoutMs`. */
  stopAndWait(timeoutMs?: number): Promise<void>
  /** The app is quitting: the window may close now, and the recorder lets go of the core. */
  allowClose(): void
  /** The page has loaded and the link is registered and connected (the core can send it commands). */
  ready(): boolean
  /** The studio's Record: `POST /api/recordings` with the recorder's key (it counts down at once, no ask). */
  start(body: Record<string, unknown>): Promise<CoreReply>
  /** A core call with the recorder's key, for the recorder smoke (the bar's Resume); nothing else in main uses it. */
  keyed(method: 'GET' | 'POST', path: string, body?: unknown): Promise<CoreReply>
  /** Whether the window is left out of screen capture. */
  contentProtected(): boolean
  /** The studio's language choice changed: the recording bar follows it at once. */
  language(pref: string): void
}

/** Creates the recorder window (hidden), its link to the core and its IPC. Call once, after the studio window. */
export function startRecorder(deps: RecorderDeps): Recorder {
  const watch = new PhaseWatch()
  let files: SourceFiles | null = null
  let diskErrorSent = false
  let grant: Grant | null = null
  let canClose = false
  /** The page has loaded (it can take events). */
  let loaded = false
  /** When the page died (a page that keeps dying is not reloaded forever). */
  const crashes: number[] = []

  const rec = new BrowserWindow({
    ...RECORDER_SIZES.bar,
    show: false,
    frame: false,
    transparent: true,
    backgroundColor: '#00000000',
    hasShadow: false,
    resizable: false,
    minimizable: false,
    maximizable: false,
    fullscreenable: false,
    skipTaskbar: true,
    alwaysOnTop: true,
    title: 'Open VFX Studio',
    webPreferences: {
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      // Hidden or not, its countdown and capture must not be throttled.
      backgroundThrottling: false,
      preload: path.join(__dirname, 'recorderPreload.cjs'),
    },
  })
  rec.setAlwaysOnTop(true, 'screen-saver')
  rec.setContentProtection(true)
  rec.setMenuBarVisibility(false)
  const wc = rec.webContents
  deps.guard(wc)
  // Only the app's quit closes it (Alt+F4 on the bar would end a recording's capture).
  rec.on('close', (e) => {
    if (!canClose) e.preventDefault()
  })
  const alive = () => !rec.isDestroyed()

  // ── The link to the core (the page never talks to the core itself) ──────────────────────────────────────────────
  const link = new RecorderLink({
    fetch: (url, init) => fetch(url, { ...init, signal: AbortSignal.timeout(15_000) }),
    connect: (url) => {
      const WS = (globalThis as { WebSocket?: new (url: string) => LinkSocket }).WebSocket
      if (!WS) throw new Error('no WebSocket in this Node')
      return new WS(url)
    },
    setTimer: (fn, ms) => setTimeout(fn, ms),
    clearTimer: (t) => clearTimeout(t as ReturnType<typeof setTimeout>),
    onEvent: (ev) => {
      // When a voice's timeline began to play goes into its manifest at once.
      const view = ev.type === 'recording' ? (ev.recording as Record<string, unknown> | null) : null
      if (files && view?.id === files.id) files.played(voiceOf(view))
      if (loaded && alive()) return wc.send(REC_EVENT, ev)
      // No page to act on it (reloading after a crash, or not reloaded after repeated crashes): fail the recording
      // rather than drop the command, so the core does not wait for it (recorderIpc.ts `undeliverable`).
      const id = undeliverable(ev)
      if (id) void link.keyed('POST', `/api/recordings/${encodeURIComponent(id)}/failed`, RECORDER_NOT_RUNNING).catch(() => undefined)
    },
  })

  const load = () => {
    const s = deps.session()
    if (!s || !alive()) return
    // The studio's static page reads the token from its URL; the recorder's code does not use it.
    void rec.loadURL(recorderUrl(s)).catch(() => undefined)
  }
  // The link registers only once the page can take commands (a Record pressed earlier would fail).
  const gate = new LinkGate((s, prepare) => link.setSession(s, prepare))
  wc.on('did-finish-load', () => {
    loaded = true
    gate.pageLoaded()
    // A (re)loaded page learns the current recording at once.
    wc.send(REC_EVENT, { type: 'recording', recording: link.lastRecording(), recorder: link.connected() })
  })
  // Only a navigation that happened ends the page (did-start-navigation comes before guard() may block it).
  wc.on('did-navigate', () => {
    if (endsRecorderPage({ event: 'did-navigate' })) forgetPage()
  })
  wc.on('render-process-gone', (_e, d) => {
    forgetPage()
    if (d.reason !== 'clean-exit') deps.onCrash(d.reason, d.exitCode, wc.getURL())
    const now = Date.now()
    if (canClose || !restartAllowed(crashes, now)) return
    crashes.push(now)
    load()
  })
  /** The page went away: what it was doing is over. While counting down or capturing, the files it opened are finished
   * (`stopped`) and the core is told the recording failed (RecorderCrashed); recovery offers what was saved. */
  function forgetPage(): void {
    const phase = watch.get()
    const lostFiles = files
    loaded = false
    files = null
    grant = null
    watch.set('idle')
    void settleLostPage(phase, lostFiles, link.lastRecording(), (p, body) => link.keyed('POST', p, body)).catch(() => undefined)
    if (alive()) rec.hide()
    deps.studio()?.flashFrame(false)
  }

  const fromRecorder = (e: IpcMainEvent | IpcMainInvokeEvent) => alive() && BrowserWindow.fromWebContents(e.sender) === rec
  const fromStudio = (e: IpcMainEvent | IpcMainInvokeEvent) => {
    const w = deps.studio()
    return !!w && BrowserWindow.fromWebContents(e.sender) === w
  }
  const forbidden: RecError = { code: 'Forbidden', message: 'Not from this window.' }
  /** An invoke handler that answers {value} or {error: {code, message}}. */
  const handle = <T>(channel: string, from: (e: IpcMainInvokeEvent) => boolean, fn: (...args: unknown[]) => T | Promise<T>) =>
    ipcMain.handle(channel, async (e, ...args: unknown[]): Promise<IpcResult<T>> => {
      if (!from(e)) return { error: forbidden }
      try {
        return { value: await fn(...args) }
      } catch (err) {
        return { error: recError(err) }
      }
    })

  const start = (body: Record<string, unknown>) => link.keyed('POST', '/api/recordings', body)
  // The page's calls to the core: the current session, the recorder's key, only recording paths.
  handle<CoreReply>(REC_CORE, fromRecorder, (method, p, body) => link.request(String(method), String(p), body))
  // The studio's Record and its answer to an agent's ask, made with the recorder's key.
  handle<CoreReply>(STUDIO_REC_START, fromStudio, async (body) => {
    if (!body || typeof body !== 'object' || Array.isArray(body)) throw { code: 'Invalid', message: 'A recording request is needed.' } satisfies RecError
    return start(body as Record<string, unknown>)
  })
  handle<CoreReply>(STUDIO_REC_ANSWER, fromStudio, async (id, allow) => {
    if (typeof id !== 'string' || !id || typeof allow !== 'boolean') throw { code: 'Invalid', message: 'A recording id and an answer are needed.' } satisfies RecError
    return link.keyed('POST', `/api/recordings/${encodeURIComponent(id)}/answer`, { allow })
  })

  // ── Screens and windows ──────────────────────────────────────────────────────────────────────────────────────────
  const primaryId = () => String(screen.getPrimaryDisplay().id)
  async function listSources(thumbnails: boolean) {
    const list = desktopCapturer.getSources({ types: ['screen', 'window'], thumbnailSize: thumbnails ? { width: 320, height: 180 } : { width: 0, height: 0 }, fetchWindowIcons: false })
    // Asking for the list is what makes macOS ask the user, so its answer is looked at after.
    await list.catch(() => undefined)
    const refused = process.platform === 'darwin' ? screenRefused(process.platform, systemPreferences.getMediaAccessStatus('screen')) : null
    if (refused) throw refused
    const found = await list
    return { found, ordered: orderSources(found, primaryId()) }
  }
  handle<CaptureSource[]>(REC_SOURCES, fromRecorder, async () => (await listSources(false)).ordered)
  handle<StudioCaptureSource[]>(STUDIO_REC_SOURCES, fromStudio, async () => {
    const { found, ordered } = await listSources(true)
    return ordered.map((s) => ({ ...s, thumbnail: thumbnailUrl(found.find((f) => f.id === s.id)?.thumbnail) }))
  })

  // ── The display-media grant and the camera/mic rule ─────────────────────────────────────────────────────────────
  handle<void>(REC_GRANT, fromRecorder, async (v) => {
    const g = grantRequest(v)
    if (!g) throw { code: 'Invalid', message: 'A screen or window id is needed.' } satisfies RecError
    const { found } = await listSources(false)
    const src = found.find((s) => s.id === g.screenId)
    if (!src) throw { code: 'NoSource', message: 'That screen or window is gone.' } satisfies RecError
    grant = { video: { id: src.id, name: src.name }, systemSound: g.systemSound, at: Date.now() }
  })
  const isRecorderFrame = (frame: Electron.WebFrameMain | null | undefined) => {
    const main = alive() ? wc.mainFrame : null
    return !!frame && !!main && frame.processId === main.processId && frame.routingId === main.routingId
  }
  const ses = sessions.defaultSession
  ses.setDisplayMediaRequestHandler((req, callback) => {
    const fromRec = isRecorderFrame(req.frame)
    const streams = displayGrant(grant, fromRec, req.audioRequested, Date.now())
    if (fromRec) grant = null // used (or stale) either way
    callback(streams)
  })
  ses.setPermissionRequestHandler((from, permission, callback, details) => {
    if (!mediaAllowed(permission, details.requestingUrl, deps.origin(), alive() && from === wc && details.isMainFrame)) return callback(false)
    const kinds = (details as Electron.MediaAccessPermissionRequest).mediaTypes
    void systemAllows(permission, kinds, process.platform === 'darwin' ? (device) => systemPreferences.askForMediaAccess(device) : null).then(callback)
  })

  // ── Files ────────────────────────────────────────────────────────────────────────────────────────────────────────
  async function projectDir(): Promise<string> {
    const r = await link.request('GET', '/api/project')
    const body = r.body as { dir?: unknown; error?: unknown; message?: unknown } | null
    if (!r.ok || typeof body?.dir !== 'string') throw { code: typeof body?.error === 'string' ? body.error : 'NoProject', message: typeof body?.message === 'string' ? body.message : 'No project is open.' } satisfies RecError
    return body.dir
  }
  handle<void>(REC_OPEN, fromRecorder, async (v) => {
    const r = openRequest(v)
    if (!r) throw { code: 'Invalid', message: 'Not a recording to open.' } satisfies RecError
    if (files) throw { code: 'RecordingBusy', message: 'A recording is already open.' } satisfies RecError
    if (!openMatchesView(r, link.lastRecording())) throw { code: 'Invalid', message: 'That is not the recording the core has.' } satisfies RecError
    // The recording's own project, as the core names it (another may be open by now); an older core: the open one.
    const dir = recordingDir(projectOfView(link.lastRecording()) ?? (await projectDir()), r.rel)
    if (!dir) throw { code: 'Invalid', message: `Recordings go into media/recordings/<folder> of the project, not ${r.rel}.` } satisfies RecError
    if (files) throw { code: 'RecordingBusy', message: 'A recording is already open.' } satisfies RecError
    const f = new SourceFiles(dir, { id: r.recordingId, startedAt: r.startedAt, utcOffsetMin: r.utcOffsetMin, ...placementOf(link.lastRecording()) })
    f.openAll(r.sources)
    files = f
    diskErrorSent = false
  })
  handle<void>(REC_CHUNK, fromRecorder, async (kind, data) => {
    const bytes = toBytes(data)
    if (!files || !isSourceKind(kind) || !bytes) throw { code: 'Invalid', message: 'No open recording takes that chunk.' } satisfies RecError
    try {
      await files.append(kind, bytes)
    } catch (e) {
      // Disk full or the folder gone: the page stops the recording; what was saved stays.
      const err = recError(e)
      if (!diskErrorSent && alive()) {
        diskErrorSent = true
        wc.send(REC_DISK_ERROR, err)
      }
      throw err
    }
  })
  ipcMain.on(REC_STARTED, (e, kind: unknown, startMs: unknown, capturedAt: unknown) => {
    if (!fromRecorder(e) || !files || !isSourceKind(kind) || typeof startMs !== 'number') return
    files.started(kind, startMs, typeof capturedAt === 'number' ? capturedAt : undefined)
  })
  ipcMain.on(REC_LIVE, (e, v: unknown) => {
    const live = liveOf(v)
    const studio = deps.studio()
    if (live && fromRecorder(e) && studio && !studio.isDestroyed()) studio.webContents.send(STUDIO_REC_LIVE, live)
  })
  // Asked before the device is opened: some drivers report a refused microphone as a busy one.
  handle<boolean>(REC_MIC_REFUSED, fromRecorder, () => (process.platform === 'win32' || process.platform === 'darwin') && ['denied', 'restricted'].includes(systemPreferences.getMediaAccessStatus('microphone')))
  handle<void>(REC_FINISH, fromRecorder, async (v) => {
    const f = files
    if (!f) throw { code: 'Invalid', message: 'No open recording.' } satisfies RecError
    const ended = (v as { endedEarly?: unknown } | null)?.endedEarly
    const endedEarly: Record<string, boolean> = {}
    if (ended && typeof ended === 'object') for (const [k, x] of Object.entries(ended)) endedEarly[k] = x === true
    try {
      await f.finish(endedEarly)
    } finally {
      // Also when it failed (a full disk): the next recording opens its own files.
      if (files === f) files = null
    }
  })

  // ── The bar: shown, hidden, sized; the phase for close and quit ──────────────────────────────────────────────────
  ipcMain.on(REC_UI, (e, v: unknown) => {
    const mode = uiModeOf(v)
    if (!mode || !fromRecorder(e)) return
    const studio = deps.studio()
    const bounds = recorderBounds(mode, screen.getPrimaryDisplay().workArea)
    if (!bounds) {
      rec.hide()
      studio?.flashFrame(false)
      return
    }
    rec.setBounds(bounds)
    // Shown without taking the focus from what is being recorded; still clickable.
    if (!rec.isVisible()) rec.showInactive()
    rec.setAlwaysOnTop(true, 'screen-saver')
    studio?.flashFrame(mode === 'asking')
  })
  ipcMain.on(REC_PHASE, (e, v: unknown) => {
    const p = phaseOf(v)
    if (p && fromRecorder(e)) watch.set(p)
  })

  // ── Stop and save (close, quit) ────────────────────────────────────────────────────────────────────────────────
  async function stopAndWait(timeoutMs = 60_000): Promise<void> {
    if (!needsStop(watch.get())) return
    let limit = timeoutMs
    if (isLive(watch.get())) {
      const cur = await link.request('GET', '/api/recordings/current')
      const id = (cur.body as { recording?: { id?: unknown } | null } | null)?.recording?.id ?? link.lastRecording()?.id
      const stop = typeof id === 'string' ? await link.request('POST', `/api/recordings/${encodeURIComponent(id)}/stop`, {}) : null
      // The core is not answering: the page cannot save through it either; do not hold the quit for long.
      if (!stop?.ok) limit = Math.min(timeoutMs, 5000)
    }
    await watch.settled(limit)
  }

  load()
  const first = deps.session()
  if (first) gate.session(first)
  return {
    phase: () => watch.get(),
    setSession: (s, prepare) => gate.session(s, prepare),
    stopAndWait,
    allowClose() {
      canClose = true
      link.close()
    },
    ready: () => loaded && link.connected(),
    start,
    keyed: (method, p, body) => link.keyed(method, p, body),
    contentProtected: () => alive() && rec.isContentProtected(),
    language(pref) {
      if (alive()) rec.webContents.send(RECORDER_LANGUAGE_CHANNEL, pref)
    },
  }
}
