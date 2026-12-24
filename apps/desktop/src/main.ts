// Electron main process: a thin shell in front of the Rust core. Reuses a running core or starts `ovs core` as a child
// process, then shows the studio the core serves. No business logic lives here: the menus call the core's HTTP API.
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { app, BrowserWindow, dialog, ipcMain, Menu, nativeTheme, session as sessions, shell } from 'electron'
import { appMenuTemplate, pressInPage, type MenuKey } from './appMenu.js'
import { menuWords } from './menuWords.js'
import { chooseCore, ovsHome, pidAlive, sessionFile, videosDir, type CoreSession } from './chooseCore.js'
import { appLaunch, lastProject, restartAllowed, watchProcess, windowCrashReport, writeAppFile, writeCrashReport } from './recovery.js'
import { STAGE_CHANNEL, STAGE_WIDTH, stageRect, toRgba, type StagePicture } from './stagePicture.js'
import { dialogPlan, PICK_CHANNEL, REVEAL_CHANNEL, revealTarget } from './pickers.js'
import { parseSavedPref, parseSavedTheme, THEME_CHANNEL, THEME_COLORS, THEME_PREF_CHANNEL, themeFromPage, themeSourceFor, themeText, WINDOW_CHANNEL, WINDOW_STATE_CHANNEL, windowAction, windowChrome, type Theme } from './chrome.js'
import { prepareCore, startUpdates, type Updates } from './updater.js'
import { setIdentity, startAlerts, who, type Alerts } from './alerts.js'
import { iconFile } from './identity.js'
import { isPackaged } from './packaged.js'
import { startRecorder, type Recorder } from './recorder.js'
import { isLive, needsStop } from './recorderIpc.js'
import { runRecorderSmoke } from './recorderSmoke.js'
import type { CloseWhy } from './closing.js'
import { LANGUAGE_CHANNEL, LANGUAGE_PREF_CHANNEL, langFromPage, parseSavedLanguage, shellLang, shellText, type Lang } from './language.js'
import { blockLocalWeb } from './net.js'
import { resolveResources } from './resources.js'
import { parseUiPrefs, UI_PREF_SET_CHANNEL, UI_PREFS_CHANNEL, withUiPref, type UiPrefs } from './uiPrefs.js'
import { SPLASH_RISE, splashHold, splashMedia, splashOptions, splashPage, splashWait } from './splash.js'
import { devUserDataDir, onSecondInstance, projectArg } from './instance.js'
import { moveIn, passingPlace, readOnlyVolume } from './rightPlace.js'
import { STUDIO_AWAITED, STUDIO_SEEN, STUDIO_STANDS } from './opening/channels.js'
import { startOpening, type Opening } from './opening/opening.js'
import { filmWanted, OPENING_PREF } from './opening/place.js'
import { lessMotion, openFilm, pictureOf, whereToOpen } from './opening/window.js'
import { ChildStartError, coreHealth, startCoreChild, type CoreChild } from './spawnCore.js'
import { staleCore } from './staleCore.js'

// A run from the source tree has the installed app's name, so it would share its settings folder and its
// single-instance lock (and hand its launch to the installed OVS): it gets its own folder before anything reads either.
if (!isPackaged()) {
  const dev = devUserDataDir(process.argv, app.getPath('appData'))
  if (dev) app.setPath('userData', dev)
  // Its core keeps keys and sign-ins in memory, not in the keychain, which the installed app has too
  // (crates/ovs-core/src/secrets.rs). OVS_SECRETS=keychain asks for the keychain.
  process.env.OVS_SECRETS ??= 'memory'
}

setIdentity()
/** A dev run's windows have the marked icon on the taskbar and in Alt+Tab. */
const devIcon = (assets: string) => (who.dev && process.platform === 'win32' ? { icon: path.join(assets, iconFile(process.platform, true)) } : {})

/** The core this shell started (stopped on quit); null when a running core is reused (left running on quit). */
let core: CoreChild | null = null
let session: CoreSession | null = null
let win: BrowserWindow | null = null
/** The loading screen, from start until the studio window is ready. */
let splash: BrowserWindow | null = null
let splashSeenAt: number | null = null
/** The opening (opening/opening.ts), from start until the studio stands there; and where it stands. */
let opening: Opening | null = null
let place: ReturnType<typeof whereToOpen> | null = null
/** This start has the film, which waits for the studio's own picture. */
let awaited = false
/** A project a second start asked for before the core was there. */
let askedFor: string | null = null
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
/** Closing while work runs, and notifications (alerts.ts). */
let alerts: Alerts | null = null
let updates: Updates | null = null

// The smokes are for the source tree only: an installed OVS never runs them, whatever its environment says.
const desktopSmoke = !isPackaged() && process.env.OVS_DESKTOP_SMOKE === '1'
/** The fake-device recording smoke (smoke-recorder.mjs, recorderSmoke.ts). */
const recorderSmoke = !isPackaged() && process.env.OVS_RECORDER_SMOKE === '1'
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
    nativeTheme.themeSource = themeSourceFor(pref, theme)
    win.setBackgroundColor(THEME_COLORS[theme])
    try {
      writeFileSync(themeFile(), themeText(theme, pref))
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
const langNow = () => shellLang(lang ?? savedLanguage().lang, app.getLocale())
const words = () => shellText(langNow())

/** The studio's small UI settings (<userData>/ui-prefs.json): its page origin changes every run, so localStorage does not last. */
const uiPrefsFile = () => path.join(app.getPath('userData'), 'ui-prefs.json')
let uiPrefs: UiPrefs | null = null
function readUiPrefs(): UiPrefs {
  if (uiPrefs) return uiPrefs
  try {
    uiPrefs = parseUiPrefs(readFileSync(uiPrefsFile(), 'utf8'))
  } catch {
    uiPrefs = parseUiPrefs(null)
  }
  return uiPrefs
}
function keepUiPref(key: unknown, value: unknown): void {
  const next = withUiPref(readUiPrefs(), key, value)
  if (!next) return
  uiPrefs = next
  try {
    writeFileSync(uiPrefsFile(), JSON.stringify(next))
  } catch {
    /* not saved: kept for this run */
  }
}
function handleUiPrefs(): void {
  ipcMain.on(UI_PREFS_CHANNEL, (e) => {
    e.returnValue = readUiPrefs()
  })
  ipcMain.on(UI_PREF_SET_CHANNEL, (e, key: unknown, value: unknown) => {
    if (win && BrowserWindow.fromWebContents(e.sender) === win) keepUiPref(key, value)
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
    buildMenu()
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
 * The studio draws its own File / Help menus and handles their shortcuts (Ctrl+N/O/I/E/Z, Ctrl+Shift+R). This menu only
 * keeps the system's own shortcuts; a Mac shows it, in the studio's language (appMenu.ts).
 */
function buildMenu(): void {
  Menu.setApplicationMenu(Menu.buildFromTemplate(appMenuTemplate(process.platform, menuWords(langNow()), (k, byKeyboard) => void pressMenu(k, byKeyboard))))
}

/** A Mac's menu: the studio takes it as its key; what it has no use for (text in a field, a system dialog) is macOS's. */
async function pressMenu(k: MenuKey, byKeyboard: boolean): Promise<void> {
  const page = win?.isFocused() ? win.webContents : null
  // By its key the page has already seen it and let it go.
  const taken = !byKeyboard && page !== null && (await page.executeJavaScript(pressInPage(k), true).catch(() => false))
  if (!taken && k.role) Menu.sendActionToFirstResponder(`${k.role}:`)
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

/** Makes the loading screen; it comes up when the start takes a while (the core can take seconds). */
function openSplash(): void {
  const assets = path.join(__dirname, '..', 'assets')
  try {
    const madeAt = Date.now()
    const made = new BrowserWindow({ ...splashOptions(assets), ...devIcon(assets) })
    splash = made
    splash.setMenuBarVisibility(false)
    splash.on('closed', () => (splash = null))
    splash.once('ready-to-show', () =>
      setTimeout(() => {
        if (splash !== made || made.isDestroyed()) return // the studio was there first
        void made.webContents.insertCSS(SPLASH_RISE).catch(() => undefined)
        made.show()
        splashSeenAt = Date.now()
      }, splashWait(madeAt, Date.now())),
    )
    // A file page (not a data: URL) so it may play the loop from the app's files; removed when the window closes.
    const page = path.join(app.getPath('temp'), `ovs-splash-${process.pid}.html`)
    writeFileSync(page, splashPage(splashMedia(assets, isPackaged())))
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

/** Film winds into the studio's window, or the logo stands there until the studio does (opening/). */
function beginOpening(): void {
  place = whereToOpen()
  let film = filmWanted(readUiPrefs()[OPENING_PREF] ?? null, lessMotion())
  let over: ReturnType<typeof openFilm> | null = null
  if (film) {
    try {
      over = openFilm(place, { lang: langNow(), theme: savedTheme() }, (s) => {
        if (s.kind === 'failed') process.stderr.write(`ovs opening: no film (${s.why})\n`)
        opening?.said(s)
      })
    } catch {
      film = false
    }
  }
  awaited = film
  opening = startOpening(
    {
      back: (p) => over?.back(p),
      through: () => {
        over?.through()
        win?.webContents.send(STUDIO_SEEN)
      },
      raise: () => over?.raise(),
      close: () => over?.close(),
      capture: () => pictureOf(win),
      showStudio: () => {
        over?.deaf()
        win?.show()
      },
      raiseStudio: () => win?.moveTop(),
      logo: openSplash,
      logoHold: () => splashHold(splashSeenAt, Date.now()),
      closeLogo: closeSplash,
      after: (ms, then) => void setTimeout(then, ms),
    },
    film,
    () => {
      win?.webContents.send(STUDIO_SEEN)
      win?.webContents.setBackgroundThrottling(true)
    },
  )
}

/** The studio asks once, while its page loads, whether the film waits for its first picture (`project`: one is open, so the
 *  home screen is not it), and says when that stands. */
function handleOpening(hasProject: () => boolean): void {
  const mine = (e: Electron.IpcMainEvent) => !!win && BrowserWindow.fromWebContents(e.sender) === win
  ipcMain.on(STUDIO_AWAITED, (e) => {
    e.returnValue = mine(e) && awaited && opening && !opening.over ? { project: hasProject() } : null
  })
  ipcMain.on(STUDIO_STANDS, (e) => mine(e) && opening?.ready())
}

/** Whether closing goes ahead without a question (it was asked, or there is nothing to ask with). */
const mayClose = () => quitting || smoke || !alerts || alerts.closing.final()

/** Closing the studio: the recording's question, then the one about other work (closing.ts). */
function onStudioClose(e: Electron.Event): void {
  if (mayClose()) return
  e.preventDefault()
  void alerts?.closing.request('close')
}

/** Closing while recording asks first (Stop and save / Keep recording), then waits until the recorder has stopped
 * through the core and the recording is done or failed (at most 60 s). The window goes at once unless other work will
 * be asked about; the recording bar shows the save meanwhile. */
async function finishRecording(other: () => Promise<boolean>): Promise<boolean> {
  if (!recorder || !needsStop(recorder.phase())) return true
  if (isLive(recorder.phase())) {
    const w = words()
    const ask = { type: 'question' as const, title: 'Open VFX Studio', message: w.recordingRunning, buttons: [w.stopAndSave, w.keepRecording], defaultId: 1, cancelId: 1, noLink: true }
    const r = await (win ? dialog.showMessageBox(win, ask) : dialog.showMessageBox(ask))
    if (r.response !== 0) return false
  }
  if (!(await other())) win?.hide()
  await recorder.stopAndWait().catch(() => undefined)
  return true
}

/** Every question is answered: the update is installed, or the window closes and the app quits with it. */
function closeNow(why: CloseWhy): void {
  savedForQuit = true // the quit that follows does not wait for the recording again
  win?.hide()
  if (why === 'update' && updates)
    updates.install(() => {
      // The installer did not start, so OVS does not quit either: its window comes back, and closing asks as before.
      if (quitting || !win || win.isDestroyed()) return
      savedForQuit = false
      alerts?.closing.notGone()
      win.show()
    })
  else if (win) win.close()
  else app.quit()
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

/** From the studio's first paint until its first whole picture, at most. */
const STANDS_MS = 1500

/** The window is ready to show with its first paint, which may be the bare ground: this waits for the studio itself, at most
 *  0.3 s. */
const studioPainted = (wc: Electron.WebContents): Promise<unknown> =>
  Promise.race([
    wc
      .executeJavaScript("new Promise((r) => new PerformanceObserver((l) => l.getEntriesByName('first-contentful-paint').length && r()).observe({ type: 'paint', buffered: true }))")
      .catch(() => undefined),
    new Promise((r) => setTimeout(r, 300)),
  ])

function openWindow(url: string): void {
  win = new BrowserWindow({
    ...(place?.bounds ?? { width: 1440, height: 900 }),
    // Shown when its first paint is ready, so the loading screen hands over without a blank window.
    show: false,
    // Our own title bar: the studio's project bar (see chrome.ts). dist/ → ../assets.
    ...windowChrome(process.platform, path.join(__dirname, '..', 'assets'), savedTheme()),
    ...devIcon(path.join(__dirname, '..', 'assets')),
    webPreferences: {
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      preload: path.join(__dirname, 'preload.cjs'),
      // It draws its first picture while nobody sees it (put back when the opening is over).
      backgroundThrottling: !awaited,
    },
  })
  // The menu stays for its shortcuts (Ctrl+N/O/I, reload, dev tools) but is never drawn, not even on Alt.
  win.setMenuBarVisibility(false)
  win.setAutoHideMenuBar(false)
  const wc = win.webContents
  guard(wc)
  watchWindow(wc)
  win.once('ready-to-show', () => {
    // With the film the studio says itself when its first picture stands (STUDIO_STANDS); should it not, it is shown all the same.
    void studioPainted(wc).then(() => setTimeout(() => opening?.ready(), awaited ? STANDS_MS : 0))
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
  // Windows shuts down or the user signs out: nothing asks or waits; the core saves and stops on its own.
  win.on('session-end', () => {
    alerts?.closing.force()
    closing = true
    void core?.stop().catch(() => undefined)
  })
  win.on('closed', () => {
    win = null
    opening?.end()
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
  void writeCrashReport(ovsHome(), windowCrashReport({ what: `the ${d.type === 'GPU' ? 'graphics' : d.type} process`, reason: d.reason, exitCode: d.exitCode, version: app.getVersion(), helper: true })).catch(() => undefined)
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
    alerts?.closing.coreLost()
    void restartCore()
  })
}

async function restartCore(): Promise<void> {
  const now = Date.now()
  if (!restartAllowed(restarts, now)) {
    const r = await dialog.showMessageBox({
      type: 'error',
      title: 'Open VFX Studio',
      message: words().crashTitle,
      detail: words().crashDetail,
      buttons: [words().showCrashReports, words().quit],
      defaultId: 0,
    })
    if (r.response === 0) await shell.openPath(path.join(ovsHome(), 'crashes'))
    alerts?.closing.force()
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
    alerts?.setSession(c.session)
    const dir = lastProject(ovsHome())
    const reopen = dir ? api('/api/project/open', { dir }).catch(() => undefined) : Promise.resolve()
    // The recorder keeps capturing: once the project is open again (an adopted recording belongs to the project open
    // then), it registers on the new core and adopts its recording.
    recorder?.setSession(c.session, () => reopen)
    await reopen
    if (win) await win.loadURL(studioUrl(c.session))
  } catch {
    // startChild already told the user why the core would not start.
    alerts?.closing.force()
    app.quit()
  }
}

/**
 * Starts `ovs core` as a child; a core that does not come up is reported with the end of its stderr. `atBoot`: a run from
 * the source does not begin with a core older than the source (one that crashes later comes back as it was).
 */
async function startChild(atBoot = false): Promise<CoreChild> {
  const repoRoot = path.resolve(__dirname, '../../..') // dev: apps/desktop/dist → workspace root
  const res = resolveResources({
    packaged: isPackaged(),
    resourcesPath: process.resourcesPath,
    repoRoot,
    platform: process.platform,
    arch: process.arch,
  })
  try {
    const old = atBoot && !isPackaged() ? staleCore(res.ovsBin, repoRoot) : null
    if (old) throw new Error(old)
    const videos = videosDir(process.env, isPackaged(), () => app.getPath('videos'))
    return await startCoreChild(res, videos ? { env: { ...process.env, OVS_VIDEOS: videos } } : {})
  } catch (e) {
    const detail = e instanceof ChildStartError ? e.message : `${res.ovsBin}: ${e instanceof Error ? e.message : String(e)}`
    if (smoke) process.stdout.write(`${smokeTag} core failed to start ${detail.replace(/\s+/g, ' ')}\n`)
    else {
      opening?.end()
      dialog.showErrorBox(words().coreFailed, detail)
    }
    throw e
  }
}

/** Whether the running core has a project open. */
const projectOpen = (): Promise<boolean> =>
  fetch(`${origin}/api/project`, { headers: { Authorization: `Bearer ${session?.token}` } }).then(
    (r) => r.ok,
    () => false,
  )

async function boot(): Promise<void> {
  if (!smoke) beginOpening()
  // An update that did not finish may have left no ovs.exe: the retired core goes back before anything starts one.
  prepareCore()
  // How an agent opens this window when OVS is closed (it no longer starts a hidden core).
  // Only the installed app, or a dev run with its own OVS_HOME: with the default home it would repoint the installed
  // app's app.json at the source tree.
  if (!smoke && (isPackaged() || process.env.OVS_HOME)) {
    try {
      writeAppFile(ovsHome(), appLaunch({ packaged: isPackaged(), execPath: process.execPath, appPath: app.getAppPath() }))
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
    core = await startChild(true)
    session = core.session
    watchCore(core)
  }
  origin = `http://127.0.0.1:${session.port}`
  const projectDir = askedFor ?? projectArg(process.argv, isPackaged())
  if (projectDir && !smoke) await api('/api/project/open', { dir: path.resolve(projectDir) })
  blockLocalWeb(sessions.defaultSession, () => origin)
  buildMenu()
  handlePickers()
  handleStagePicture()
  handleTheme()
  handleWindowButtons()
  updates = startUpdates(() => win, words, ovsHome, () => void alerts?.closing.request('update'))
  alerts = startAlerts({
    window: () => win,
    lang: langNow,
    pref: (key) => readUiPrefs()[key] ?? null,
    keep: keepUiPref,
    owned: () => core !== null,
    recording: finishRecording,
    go: closeNow,
  })
  alerts.setSession(session)
  handleLanguage()
  handleUiPrefs()
  const open = !!projectDir || (choice.action === 'reuse' && (await projectOpen()))
  handleOpening(() => open)
  openWindow(studioUrl(session))
  openRecorder()
}

/** Quitting asks as closing the window does. One that is not to be held (closing.force) still stops and saves a
 * recording first. */
let savingForQuit = false
let savedForQuit = false
app.on('before-quit', (e) => {
  if (win && !mayClose()) {
    e.preventDefault()
    void alerts?.closing.request('close')
    return
  }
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
  opening?.end()
  updates?.beforeQuit()
  alerts?.stop()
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
  // A dialog without a window holds Electron's own end up: the app stayed, unseen. Nothing of OVS runs here yet.
  if (passing) process.kill(process.pid, 'SIGKILL')
  if (smoke && process.exitCode) app.exit(Number(process.exitCode))
})

/** Opened from the disk image, or where a browser put it (rightPlace.ts): moved to Applications first, or closed. */
const passing = !smoke && passingPlace({ platform: process.platform, packaged: isPackaged(), execPath: process.execPath, readOnly: readOnlyVolume })
async function settle(): Promise<void> {
  const ask = async (message: string, yes: string | null): Promise<boolean> => {
    const buttons = [...(yes ? [yes] : []), words().quit]
    const r = await dialog.showMessageBox({ type: 'info', message, buttons, defaultId: 0, cancelId: buttons.length - 1 })
    return !!yes && r.response === 0
  }
  const moved = await moveIn({
    ask: () => ask(words().moveIn, words().move),
    closeFirst: () => ask(words().closeFirst, words().tryAgain),
    failed: async () => void (await ask(words().moveFailed, null)),
    alone: () => app.requestSingleInstanceLock(),
    move: (conflictHandler) => app.moveToApplicationsFolder({ conflictHandler }),
  })
  // Electron quits this one itself once the moved app is on its way.
  if (!moved) app.quit()
}

// One OVS at a time: a second launch hands its project to this one and quits (smoke checks run beside a real OVS).
const first = smoke || passing || app.requestSingleInstanceLock()
if (!first) app.quit()
// While OVS still opens, the studio comes as soon as it can; it is not shown beneath the film.
app.on('second-instance', (_e, argv) => {
  const opens = opening && !opening.over
  if (opens) opening!.said({ kind: 'skip' })
  onSecondInstance(opens ? null : win, argv, isPackaged(), (dir) => {
    if (origin) void api('/api/project/open', { dir }).catch(() => undefined)
    else askedFor = dir
  })
})

if (first) {
  app
    .whenReady()
    .then(passing ? settle : boot)
    .catch((e) => {
      opening?.end()
      process.stderr.write(`ovs desktop failed to start: ${e instanceof Error ? e.stack : String(e)}\n`)
      process.exitCode = 1
      app.quit()
    })
}
