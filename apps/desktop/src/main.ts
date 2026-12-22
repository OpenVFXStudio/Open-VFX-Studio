// Electron main process: a thin shell in front of the Rust core. Reuses a running core or starts `ovs core` as a child
// process, then shows the studio the core serves. No business logic lives here: the menus call the core's HTTP API.
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { app, BrowserWindow, dialog, ipcMain, Menu, nativeTheme, session as sessions, shell } from 'electron'
import { appMenuTemplate } from './appMenu.js'
import { chooseCore, ovsHome, pidAlive, sessionFile, type CoreSession } from './chooseCore.js'
import { appLaunch, lastProject, restartAllowed, watchProcess, windowCrashReport, writeAppFile, writeCrashReport } from './recovery.js'
import { STAGE_CHANNEL, STAGE_WIDTH, stageRect, toRgba, type StagePicture } from './stagePicture.js'
import { dialogPlan, PICK_CHANNEL, REVEAL_CHANNEL, revealTarget } from './pickers.js'
import { materialFor, parseSavedPref, parseSavedTheme, THEME_CHANNEL, THEME_COLORS, THEME_PREF_CHANNEL, themeFromPage, themeSourceFor, WINDOW_CHANNEL, WINDOW_STATE_CHANNEL, windowAction, windowChrome, type Theme } from './chrome.js'
import { prepareCore, startUpdates } from './updater.js'
import { startRecorder, type Recorder } from './recorder.js'
import { isLive, needsStop } from './recorderIpc.js'
import { runRecorderSmoke } from './recorderSmoke.js'
import { LANGUAGE_CHANNEL, LANGUAGE_PREF_CHANNEL, langFromPage, parseSavedLanguage, shellLang, shellText, type Lang } from './language.js'
import { blockLocalWeb } from './net.js'
import { resolveResources } from './resources.js'
import { parseUiPrefs, UI_PREF_SET_CHANNEL, UI_PREFS_CHANNEL, withUiPref } from './uiPrefs.js'
import { splashHold, splashMedia, splashOptions, splashPage } from './splash.js'
import { devUserDataDir, onSecondInstance, projectArg } from './instance.js'
import { ChildStartError, coreHealth, startCoreChild, type CoreChild } from './spawnCore.js'

// A run from the source tree has the installed app's name, so it would share its settings folder and its
// single-instance lock (and hand its launch to the installed OVS): it gets its own folder before anything reads either.
if (!app.isPackaged) {
  const dev = devUserDataDir(process.argv, app.getPath('appData'))
  if (dev) app.setPath('userData', dev)
}

/** The core this shell started (stopped on quit); null when a running core is reused (left running on quit). */
let core: CoreChild | null = null
let session: CoreSession | null = null
let win: BrowserWindow | null = null
/** The loading screen, from start until the studio window is ready. */
let splash: BrowserWindow | null = null
let splashShownAt: number | null = null
/** The studio's origin (http://127.0.0.1:<port>): a restarted core listens on a new port. */
let origin = ''
/** When this shell restarted a core that died (crash-loop guard, recovery.ts). */
const restarts: number[] = []
/** Smoke only: the scratch project folder, removed once the core has let go of it. */
let smokeDir: string | null = null
/** Quitting: a core or window that goes away now is not a crash. */
let closing = false
/** The recorder window (recorder.ts): it keeps capturing while the studio window reloads. */
let recorder: Recorder | null = null
/** The quit goes ahead now (a recording, if any, was stopped and saved first): windows close without asking. */
let quitting = false

// The smokes are for the source tree only: an installed OVS never runs them, whatever its environment says.
const desktopSmoke = !app.isPackaged && process.env.OVS_DESKTOP_SMOKE === '1'
/** The fake-device recording smoke (smoke-recorder.mjs, recorderSmoke.ts). */
const recorderSmoke = !app.isPackaged && process.env.OVS_RECORDER_SMOKE === '1'
const smoke = desktopSmoke || recorderSmoke
const smokeTag = recorderSmoke ? 'OVS_RECORDER_SMOKE' : 'OVS_DESKTOP_SMOKE'

async function api(p: string, body: unknown): Promise<void> {
  if (!session) return
  const res = await fetch(`http://127.0.0.1:${session.port}${p}`, {
    method: 'POST',
    headers: { Authorization: `Bearer ${session.token}`, 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  })
  if (!res.ok) throw new Error(`${p}: ${res.status} ${await res.text()}`)
}

/** The studio's buttons ask for a system dialog; only from our own window, and only the dialogs in `dialogPlan`. */
/** The last theme the studio reported, so the next start opens in it (<userData>/theme.json). */
const themeFile = () => path.join(app.getPath('userData'), 'theme.json')
function savedTheme(): Theme {
  try {
    return parseSavedTheme(readFileSync(themeFile(), 'utf8'))
  } catch {
    return 'dark'
  }
}

/** The studio's own window buttons (Windows, Linux): minimize, maximize or restore, close. Only the main window, only
 * these three. */
function handleWindowButtons(): void {
  ipcMain.on(WINDOW_CHANNEL, (e, v: unknown) => {
    const action = windowAction(v)
    if (!action || !win || BrowserWindow.fromWebContents(e.sender) !== win) return
    if (action === 'minimize') win.minimize()
    else if (action === 'close') win.close()
    else if (win.isMaximized()) win.unmaximize()
    else win.maximize()
  })
  ipcMain.on(WINDOW_STATE_CHANNEL, (e) => {
    e.returnValue = !!win && BrowserWindow.fromWebContents(e.sender) === win && win.isMaximized()
  })
}

/** Dark / light mode from the studio: the window background and the system dialogs follow. */
function handleTheme(): void {
  // The page asks once while it loads for the kept choice (its origin changes every run, so its own storage forgets).
  ipcMain.on(THEME_PREF_CHANNEL, (e) => {
    let pref = null
    try {
      pref = parseSavedPref(readFileSync(themeFile(), 'utf8'))
    } catch {
      /* none kept yet */
    }
    e.returnValue = pref
  })
  ipcMain.on(THEME_CHANNEL, (e, v: unknown, pref: unknown) => {
    const theme = themeFromPage(v)
    if (!theme || !win || BrowserWindow.fromWebContents(e.sender) !== win) return
    const c = THEME_COLORS[theme]
    nativeTheme.themeSource = themeSourceFor(pref, theme)
    // A see-through window (Acrylic, vibrancy) stays clear; a solid one takes the theme's colour.
    if (!materialFor(process.platform)) win.setBackgroundColor(c.background)
    try {
      const keep = pref === 'system' || pref === 'dark' || pref === 'light' ? pref : undefined
      writeFileSync(themeFile(), JSON.stringify({ theme, pref: keep }))
    } catch {
      /* not saved: the next start opens dark until the studio reports again */
    }
  })
}

/** The studio's language, kept for the shell's own dialogs and the next start (<userData>/language.json). */
const languageFile = () => path.join(app.getPath('userData'), 'language.json')
function savedLanguage(): ReturnType<typeof parseSavedLanguage> {
  try {
    return parseSavedLanguage(readFileSync(languageFile(), 'utf8'))
  } catch {
    return { lang: null, pref: null }
  }
}
let lang: Lang | null = null
/** The words for the shell's own dialogs: the studio's language, else the OS's. */
const words = () => shellText(shellLang(lang ?? savedLanguage().lang, app.getLocale()))

/** The studio's small UI settings (<userData>/ui-prefs.json): its page origin changes every run, so localStorage does not last. */
const uiPrefsFile = () => path.join(app.getPath('userData'), 'ui-prefs.json')
function handleUiPrefs(): void {
  let prefs = (() => {
    try {
      return parseUiPrefs(readFileSync(uiPrefsFile(), 'utf8'))
    } catch {
      return parseUiPrefs(null)
    }
  })()
  ipcMain.on(UI_PREFS_CHANNEL, (e) => {
    e.returnValue = prefs
  })
  ipcMain.on(UI_PREF_SET_CHANNEL, (e, key: unknown, value: unknown) => {
    if (!win || BrowserWindow.fromWebContents(e.sender) !== win) return
    const next = withUiPref(prefs, key, value)
    if (!next) return
    prefs = next
    try {
      writeFileSync(uiPrefsFile(), JSON.stringify(prefs))
    } catch {
      /* not saved: kept for this run */
    }
  })
}

function handleLanguage(): void {
  ipcMain.on(LANGUAGE_PREF_CHANNEL, (e) => {
    e.returnValue = savedLanguage().pref
  })
  ipcMain.on(LANGUAGE_CHANNEL, (e, v: unknown, pref: unknown) => {
    const l = langFromPage(v)
    if (!l || !win || BrowserWindow.fromWebContents(e.sender) !== win) return
    lang = l
    // The recording bar speaks the studio's language, also when it is changed while the bar is up.
    recorder?.language(pref === 'system' || langFromPage(pref) ? String(pref) : l)
    try {
      const keep = pref === 'system' || langFromPage(pref) ? pref : undefined
      writeFileSync(languageFile(), JSON.stringify({ lang: l, pref: keep }))
    } catch {
      /* not saved: the next start uses the OS language until the studio reports again */
    }
  })
}

/** The studio's scopes: the picture its preview shows, small. Only of the studio's own window, only for its page. */
function handleStagePicture(): void {
  ipcMain.handle(STAGE_CHANNEL, async (e, req: unknown): Promise<StagePicture | null> => {
    if (!win || BrowserWindow.fromWebContents(e.sender) !== win) return null
    // The page's own pixels: they differ from the window's while the page is zoomed.
    const zoom = e.sender.getZoomFactor()
    const [W, H] = win.getContentSize() as [number, number]
    const r = req as { x: number; y: number; width: number; height: number } | null
    const rect = stageRect(r && { x: r.x * zoom, y: r.y * zoom, width: r.width * zoom, height: r.height * zoom }, W, H)
    if (!rect) return null
    const shot = await e.sender.capturePage(rect, { stayHidden: true })
    if (shot.isEmpty()) return null
    const small = shot.getSize().width > STAGE_WIDTH ? shot.resize({ width: STAGE_WIDTH, quality: 'good' }) : shot
    return { ...small.getSize(), data: toRgba(small.toBitmap()) }
  })
}

function handlePickers(): void {
  ipcMain.handle(PICK_CHANNEL, async (e, req: unknown): Promise<string[]> => {
    const owner = BrowserWindow.fromWebContents(e.sender)
    const plan = dialogPlan(req)
    if (!owner || owner !== win || !plan) return []
    if (plan.type === 'save') {
      const r = await dialog.showSaveDialog(owner, plan.options)
      return r.canceled || !r.filePath ? [] : [r.filePath]
    }
    const r = await dialog.showOpenDialog(owner, plan.options)
    return r.canceled ? [] : r.filePaths
  })
  // Show a finished render (or the project file, a crash report) in Explorer / Finder; true when something opened.
  ipcMain.handle(REVEAL_CHANNEL, async (e, p: unknown): Promise<boolean> => {
    if (BrowserWindow.fromWebContents(e.sender) !== win) return false
    const target = revealTarget(p, existsSync)
    if (!target) return false
    if (statSync(target).isDirectory()) return (await shell.openPath(target)) === ''
    shell.showItemInFolder(target)
    return true
  })
}

/**
 * The studio draws its own File / Help menus and handles their shortcuts (Ctrl+N/O/I/E/Z, Ctrl+Shift+R). This menu is
 * never shown; it only keeps the system's own shortcuts (appMenu.ts).
 */
function buildMenu(): void {
  Menu.setApplicationMenu(Menu.buildFromTemplate(appMenuTemplate(process.platform)))
}

/** Keeps a window on the core origin: external links go to the system browser; child windows get the same guard. */
function guard(wc: Electron.WebContents): void {
  const external = (target: string) => {
    try {
      if (/^https?:$/.test(new URL(target).protocol)) void shell.openExternal(target)
    } catch {
      /* ignore unparsable urls */
    }
  }
  const onNavigate = (e: { preventDefault(): void }, target: string) => {
    let o = ''
    try {
      o = new URL(target).origin
    } catch {
      /* blocked below */
    }
    if (o !== origin) {
      e.preventDefault()
      external(target)
    }
  }
  wc.on('will-navigate', onNavigate)
  wc.on('will-redirect', onNavigate)
  wc.setWindowOpenHandler(({ url: target }) => {
    try {
      if (new URL(target).origin === origin) return { action: 'allow' }
    } catch {
      return { action: 'deny' }
    }
    external(target)
    return { action: 'deny' }
  })
  wc.on('did-create-window', (child) => guard(child.webContents))
}

/** Shows the loading screen at once (the core can take seconds to start). */
function openSplash(): void {
  const assets = path.join(__dirname, '..', 'assets')
  try {
    splash = new BrowserWindow(splashOptions(assets))
    splash.setMenuBarVisibility(false)
    splashShownAt = Date.now()
    splash.on('closed', () => (splash = null))
    // A file page (not a data: URL) so it may play the loop from the app's files; removed when the window closes.
    const page = path.join(app.getPath('temp'), `ovs-splash-${process.pid}.html`)
    writeFileSync(page, splashPage(splashMedia(assets, app.isPackaged)))
    splash.on('closed', () => rmSync(page, { force: true }))
    void splash.loadFile(page)
  } catch {
    splash = null // no loading screen is better than no app
  }
}

function closeSplash(): void {
  if (splash && !splash.isDestroyed()) splash.close()
  splash = null
}

/** Stop and save was chosen (or the recording was already saving): the studio window closes once it is saved. */
let closeAfterSave = false
let askingToClose = false

/** Closing the studio while recording asks first (Stop and save / Keep recording); while saving it waits for the save. */
function onStudioClose(e: Electron.Event): void {
  if (quitting || closeAfterSave || !recorder) return
  const phase = recorder.phase()
  if (!needsStop(phase)) return
  e.preventDefault()
  if (!isLive(phase)) return saveThenClose()
  if (askingToClose || !win) return
  askingToClose = true
  const w = words()
  void dialog
    .showMessageBox(win, { type: 'question', message: w.recordingRunning, buttons: [w.stopAndSave, w.keepRecording], defaultId: 1, cancelId: 1, noLink: true })
    .then((r) => {
      if (r.response === 0) saveThenClose()
    })
    .finally(() => (askingToClose = false))
}

/** The recorder stops through the core and the window closes once the recording is done or failed (at most 60 s); the
 * recording bar shows the save meanwhile. */
function saveThenClose(): void {
  win?.hide()
  void (recorder?.stopAndWait() ?? Promise.resolve()).finally(() => {
    closeAfterSave = true
    savedForQuit = true // the quit that follows does not wait again
    win?.close()
  })
}

/** The recorder window, after the studio window. */
function openRecorder(): void {
  recorder = startRecorder({
    session: () => session,
    origin: () => origin,
    studio: () => win,
    guard,
    onCrash: (reason, exitCode, url) =>
      void writeCrashReport(ovsHome(), windowCrashReport({ what: 'the recorder window', reason, exitCode, version: app.getVersion(), url })).catch(() => undefined),
  })
}

function openWindow(url: string): void {
  win = new BrowserWindow({
    width: 1440,
    height: 900,
    // Shown when its first paint is ready, so the loading screen hands over without a blank window.
    show: false,
    // Our own title bar: the studio's project bar (see chrome.ts). dist/ → ../assets.
    ...windowChrome(process.platform, path.join(__dirname, '..', 'assets'), savedTheme()),
    webPreferences: {
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      preload: path.join(__dirname, 'preload.cjs'),
    },
  })
  // The menu stays for its shortcuts (Ctrl+N/O/I, reload, dev tools) but is never drawn, not even on Alt.
  win.setMenuBarVisibility(false)
  win.setAutoHideMenuBar(false)
  const wc = win.webContents
  guard(wc)
  watchWindow(wc)
  win.once('ready-to-show', () => {
    setTimeout(() => {
      if (!smoke) win?.show()
      closeSplash()
    }, splashHold(splashShownAt, Date.now()))
  })
  wc.once('did-finish-load', () => {
    if (smoke) {
      process.stdout.write(`${smokeTag} loaded ${wc.getURL().replace(/token=[^&]+/, 'token=***')} title=${JSON.stringify(wc.getTitle())}\n`)
      void (recorderSmoke ? smokeRecord() : smokeRender()).finally(() => app.quit())
    }
  })
  wc.on('did-fail-load', (_e, code, desc) => {
    if (smoke) {
      process.stdout.write(`${smokeTag} load failed ${code} ${desc}\n`)
      process.exitCode = 1
      app.quit()
    }
  })
  // The middle button shows maximize or restore.
  const tell = () => win?.webContents.send(WINDOW_STATE_CHANNEL, win.isMaximized())
  win.on('maximize', tell)
  win.on('unmaximize', tell)
  win.on('close', onStudioClose)
  win.on('closed', () => {
    win = null
    // The hidden recorder window would keep the app running: closing the studio is quitting.
    if (!quitting) app.quit()
  })
  void win.loadURL(url)
}

/** Smoke only: renders a 3-frame .tsx scene through the core (its esbuild bundling + chrome-headless-shell). */
const SMOKE_SCENE = ["import { useFrame } from '@ovs/scene'", 'export default function S() { return <div style={{ color: "white", fontSize: 40 }}>{useFrame()}</div> }', ''].join('\n')

async function smokeRender(): Promise<void> {
  if (!session) return
  const s = session
  const dir = (smokeDir = mkdtempSync(path.join(os.tmpdir(), 'ovs-desktop-smoke-')))
  try {
    await api('/api/project/create', { dir, name: 'smoke', fps: 30, width: 320, height: 180 })
    mkdirSync(path.join(dir, 'scenes'), { recursive: true })
    writeFileSync(path.join(dir, 'scenes/s.tsx'), SMOKE_SCENE)
    const get = async (p: string) => fetch(`http://127.0.0.1:${s.port}${p}`, { headers: { Authorization: `Bearer ${s.token}` } })
    const proj = (await (await get('/api/project')).json()) as { project: { mainSequence: string } }
    const seq = (await (await get(`/api/sequence/${proj.project.mainSequence}`)).json()) as { id: string; tracks: { id: string; kind: string }[] }
    const track = seq.tracks.find((t) => t.kind === 'video')!.id
    const transform = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
    const item = { id: 's1', type: 'scene', start: 0, version: 1, src: 'scenes/s.tsx', duration: 3, props: {}, transform }
    await api('/api/ops', { actor: { kind: 'human', name: 'smoke' }, ops: [{ op: 'addItem', sequence: seq.id, track, item }] })
    const res = await get(`/api/frame?at=1&width=320`)
    const buf = Buffer.from(await res.arrayBuffer())
    process.stdout.write(
      res.ok && buf.length > 0 ? `OVS_DESKTOP_SMOKE scene render ok (${buf.length} bytes)\n` : `OVS_DESKTOP_SMOKE scene render FAILED ${res.status} ${buf.toString().slice(0, 300)}\n`,
    )
    if (!res.ok) process.exitCode = 1
  } catch (e) {
    process.stdout.write(`OVS_DESKTOP_SMOKE scene render FAILED ${e instanceof Error ? e.message : String(e)}\n`)
    process.exitCode = 1
  }
}

/** Recorder smoke only: a project in a scratch folder (a Korean name with spaces), then the whole recording
 * (recorderSmoke.ts). A failed run keeps the folder to look at. */
async function smokeRecord(): Promise<void> {
  const log = (line: string) => process.stdout.write(`${line}\n`)
  const s = session
  const rec = recorder
  if (!s || !rec) {
    log('OVS_RECORDER_SMOKE FAILED no core session or recorder')
    process.exitCode = 1
    return
  }
  const root = (smokeDir = mkdtempSync(path.join(os.tmpdir(), 'ovs-recorder-smoke-')))
  const dir = path.join(root, '녹화 smoke 프로젝트')
  let ok = false
  try {
    await api('/api/project/create', { dir, name: '녹화 smoke 프로젝트', fps: 30, width: 1280, height: 720 })
    log(`OVS_RECORDER_SMOKE project ${dir} userData=${app.getPath('userData')}`)
    const call = async (method: 'GET' | 'POST', p: string, body?: unknown) => {
      const res = await fetch(`http://127.0.0.1:${s.port}${p}`, {
        method,
        headers: { Authorization: `Bearer ${s.token}`, ...(body === undefined ? {} : { 'Content-Type': 'application/json' }) },
        ...(body === undefined ? {} : { body: JSON.stringify(body) }),
      })
      const text = await res.text()
      if (!res.ok) throw new Error(`${method} ${p}: ${res.status} ${text}`)
      return JSON.parse(text) as unknown
    }
    const deps = {
      get: (p: string) => call('GET', p),
      post: (p: string, body: unknown) => call('POST', p, body),
      recorder: {
        ready: () => rec.ready(),
        start: (body: unknown) => rec.start(body as Record<string, unknown>),
        keyed: (p: string, body: unknown) => rec.keyed('POST', p, body),
        contentProtected: () => rec.contentProtected(),
      },
      sleep: (ms: number) => new Promise<void>((r) => setTimeout(r, ms)),
      log,
    }
    // OVS_RECORDER_SMOKE_REAL=1: the pass without fake devices (the real screen and computer sound).
    ok = await runRecorderSmoke(deps, { real: process.env.OVS_RECORDER_SMOKE_REAL === '1' })
  } catch (e) {
    log(`OVS_RECORDER_SMOKE FAILED ${e instanceof Error ? e.message : String(e)}`)
  }
  if (!ok) process.exitCode = 1
  // OVS_RECORDER_SMOKE_KEEP=1 keeps a passed run's project too (to look at the files).
  if (!ok || process.env.OVS_RECORDER_SMOKE_KEEP === '1') {
    smokeDir = null
    log(`OVS_RECORDER_SMOKE kept the project at ${dir}`)
  }
}

/** The studio page or the GPU process died: keep a report (recovery.ts) and bring the page back. */
function watchWindow(wc: Electron.WebContents): void {
  wc.on('render-process-gone', (_e, d) => {
    if (d.reason === 'clean-exit') return
    void writeCrashReport(ovsHome(), windowCrashReport({ what: 'the studio window', reason: d.reason, exitCode: d.exitCode, version: app.getVersion(), url: wc.getURL() })).catch(() => undefined)
    if (!closing && session) void win?.loadURL(studioUrl(session))
  })
}
app.on('child-process-gone', (_e, d) => {
  if (d.reason === 'clean-exit' || d.reason === 'killed' || closing) return
  void writeCrashReport(ovsHome(), windowCrashReport({ what: `the ${d.type === 'GPU' ? 'graphics' : d.type} process`, reason: d.reason, exitCode: d.exitCode, version: app.getVersion() })).catch(() => undefined)
})

const studioUrl = (s: CoreSession) => `http://127.0.0.1:${s.port}/?token=${s.token}`

/**
 * The core this shell started died (not on quit): start a new one, reopen the last project and reload the studio,
 * which then shows what the crash left (the new core reports it: crash.rs). A core that keeps dying is not restarted
 * forever: after MAX_RESTARTS within a minute the user is told and pointed to the crash reports.
 */
function watchCore(c: CoreChild): void {
  c.child.once('exit', () => {
    if (closing || core !== c) return
    core = null
    void restartCore()
  })
}

async function restartCore(): Promise<void> {
  const now = Date.now()
  if (!restartAllowed(restarts, now)) {
    const r = await dialog.showMessageBox({
      type: 'error',
      message: words().crashTitle,
      detail: words().crashDetail,
      buttons: [words().showCrashReports, words().quit],
      defaultId: 0,
    })
    if (r.response === 0) await shell.openPath(path.join(ovsHome(), 'crashes'))
    app.quit()
    return
  }
  restarts.push(now)
  try {
    const c = await startChild()
    core = c
    session = c.session
    origin = `http://127.0.0.1:${c.session.port}`
    watchCore(c)
    const dir = lastProject(ovsHome())
    const reopen = dir ? api('/api/project/open', { dir }).catch(() => undefined) : Promise.resolve()
    // The recorder keeps capturing: once the project is open again (an adopted recording belongs to the project open
    // then), it registers on the new core and adopts its recording.
    recorder?.setSession(c.session, () => reopen)
    await reopen
    if (win) await win.loadURL(studioUrl(c.session))
  } catch {
    // startChild already told the user why the core would not start.
    app.quit()
  }
}

/** Starts `ovs core` as a child; a core that does not come up is reported with the end of its stderr. */
async function startChild(): Promise<CoreChild> {
  const res = resolveResources({
    packaged: app.isPackaged,
    resourcesPath: process.resourcesPath,
    repoRoot: path.resolve(__dirname, '../../..'), // dev: apps/desktop/dist → workspace root
    platform: process.platform,
    arch: process.arch,
  })
  try {
    return await startCoreChild(res)
  } catch (e) {
    const detail = e instanceof ChildStartError ? e.message : `${res.ovsBin}: ${e instanceof Error ? e.message : String(e)}`
    if (smoke) process.stdout.write(`${smokeTag} core failed to start ${detail.replace(/\s+/g, ' ')}\n`)
    else {
      closeSplash()
      dialog.showErrorBox(words().coreFailed, detail)
    }
    throw e
  }
}

async function boot(): Promise<void> {
  if (!smoke) openSplash()
  // An update that did not finish may have left no ovs.exe: the retired core goes back before anything starts one.
  prepareCore()
  // How an agent opens this window when OVS is closed (it no longer starts a hidden core).
  // Only the installed app, or a dev run with its own OVS_HOME: with the default home it would repoint the installed
  // app's app.json at the source tree.
  if (!smoke && (app.isPackaged || process.env.OVS_HOME)) {
    try {
      writeAppFile(ovsHome(), appLaunch({ packaged: app.isPackaged, execPath: process.execPath, appPath: app.getAppPath() }))
    } catch {
      /* agents then start a headless core, as before */
    }
  }
  // Shell and core ship together: a running core is reused only when it reports this shell's version.
  const choice = await chooseCore(sessionFile(), (s) => coreHealth(s), app.getVersion())
  if (choice.action === 'reuse') {
    session = choice.session
    // A reused core that goes away (Restart core, a crash, or the agent that started it quit) is replaced by our own.
    watchProcess(choice.session.pid, pidAlive, () => {
      if (!closing && !core) void restartCore()
    })
  } else {
    core = await startChild()
    session = core.session
    watchCore(core)
  }
  origin = `http://127.0.0.1:${session.port}`
  const projectDir = projectArg(process.argv, app.isPackaged)
  if (projectDir && !smoke) await api('/api/project/open', { dir: path.resolve(projectDir) })
  blockLocalWeb(sessions.defaultSession, () => origin)
  buildMenu()
  handlePickers()
  handleStagePicture()
  handleTheme()
  handleWindowButtons()
  startUpdates(() => win, words, ovsHome)
  handleLanguage()
  handleUiPrefs()
  openWindow(studioUrl(session))
  openRecorder()
}

/** Quitting while recording stops and saves it first (without asking), then quits. */
let savingForQuit = false
let savedForQuit = false
app.on('before-quit', (e) => {
  if (recorder && !savedForQuit && needsStop(recorder.phase())) {
    e.preventDefault()
    if (savingForQuit) return
    savingForQuit = true
    win?.hide()
    void recorder.stopAndWait().finally(() => {
      savedForQuit = true
      app.quit()
    })
    return
  }
  quitting = true
  recorder?.allowClose()
  if (closing || (!core && !smokeDir)) return
  e.preventDefault()
  closing = true
  const started = core
  core = null
  void (started?.stop() ?? Promise.resolve()) // graceful: the core flushes pending saves before it exits
    .catch(() => undefined)
    .finally(() => {
      try {
        if (smokeDir) rmSync(smokeDir, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
      } catch {
        /* a reused core may still hold the scratch folder */
      }
      app.quit()
    })
})
app.on('window-all-closed', () => app.quit())
// Electron's quit exits 0 whatever process.exitCode says: a failed smoke exits with its code (the core has stopped).
app.on('will-quit', () => {
  if (smoke && process.exitCode) app.exit(Number(process.exitCode))
})

// One OVS at a time: a second launch hands its project to this one and quits (smoke checks run beside a real OVS).
const first = smoke || app.requestSingleInstanceLock()
if (!first) app.quit()
app.on('second-instance', (_e, argv) =>
  onSecondInstance(win, argv, app.isPackaged, (dir) => {
    if (origin) void api('/api/project/open', { dir }).catch(() => undefined)
  }),
)

if (first) {
  app
    .whenReady()
    .then(boot)
    .catch((e) => {
      closeSplash()
      process.stderr.write(`ovs desktop failed to start: ${e instanceof Error ? e.stack : String(e)}\n`)
      process.exitCode = 1
      app.quit()
    })
}
