// In-app updates, wired to Electron and electron-updater (the pure logic is in updates.ts). Installed app only (in dev there
// is nothing to update); on a Mac it only looks and tells (`installsItself`). OVS_UPDATE_FEED points the
// updater at a generic feed (a folder served over HTTP) to check the flow without a GitHub release.
import { app, BrowserWindow, dialog, ipcMain, shell } from 'electron'
import electronUpdater from 'electron-updater'
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import path from 'node:path'
import type { ShellText } from './language.js'
import { isPackaged } from './packaged.js'
import { setAppFileAside } from './recovery.js'
import {
  cleanupOldCore,
  downloadPage,
  installsItself,
  nextState,
  notesText,
  parseUpdatesFile,
  restoreCore,
  retireRunningCore,
  retireStamp,
  UPDATE_CHECK_CHANNEL,
  UPDATE_GET_CHANNEL,
  UPDATE_INSTALL_CHANNEL,
  UPDATE_PAGE_CHANNEL,
  UPDATE_PREFS_CHANNEL,
  UPDATE_SEEN_CHANNEL,
  UPDATE_STATE_CHANNEL,
  whatsNew,
  type CoreFs,
  type UpdateInfo,
  type UpdatesFile,
  type UpdateState,
  type UpdaterEvent,
} from './updates.js'

const { autoUpdater } = electronUpdater
const CHECK_EVERY_MS = 6 * 60 * 60 * 1000
const FIRST_CHECK_AFTER_MS = 10_000
/** Restart to update has begun to quit OVS by then. */
const QUIT_WITHIN_MS = 10_000

const realFs: CoreFs = {
  exists: (p) => existsSync(p),
  rename: (a, b) => renameSync(a, b),
  remove: (p) => rmSync(p, { force: true }),
  copy: (a, b) => copyFileSync(a, b),
  mkdir: (p) => mkdirSync(p, { recursive: true }),
  list: (p) => (existsSync(p) ? readdirSync(p) : []),
}

/** Where a running core goes before an update: out of the install folder, on the user's drive (updates.ts). */
const retiredDir = () => path.join(app.getPath('userData'), 'retired-core')
/** Set by prepareCore: the last update gave up and the retired core was put back. */
let coreRestored = false

/**
 * On start, before the core starts (installed app only): an update that did not finish may have left no ovs.exe; the
 * retired one goes back (the user is told in startUpdates). Then retired cores nothing uses any more are removed.
 */
export function prepareCore(): void {
  if (!isPackaged()) return
  coreRestored = restoreCore(process.resourcesPath, retiredDir(), realFs)
  cleanupOldCore(process.resourcesPath, retiredDir(), realFs)
}

const file = () => path.join(app.getPath('userData'), 'updates.json')
function load(): UpdatesFile {
  try {
    return parseUpdatesFile(readFileSync(file(), 'utf8'))
  } catch {
    return parseUpdatesFile(null)
  }
}
function save(f: UpdatesFile): void {
  try {
    writeFileSync(file(), JSON.stringify(f))
  } catch {
    /* not kept: the defaults next time */
  }
}

/** `install`: Restart to update, once closing goes ahead (`stayed`: OVS did not quit for it); `beforeQuit`: a quit that
 *  goes ahead (one that only asks, closing.ts, must not make room for the new core yet). */
export type Updates = { install: (stayed: () => void) => void; beforeQuit: () => void }

/** Starts the updater and answers the studio. `window()` is the studio window (or null while there is none);
 *  `askClose` closes for the update, asking first while work runs. */
export function startUpdates(window: () => BrowserWindow | null, words: () => ShellText, home: () => string, askClose: () => void): Updates {
  const feed = process.env.OVS_UPDATE_FEED
  const installs = installsItself(process.platform)
  const enabled = (isPackaged() && ['win32', 'darwin'].includes(process.platform)) || !!feed
  const resources = process.resourcesPath

  let kept = load()
  // What's new: shown once on the first start of the version whose notes were saved before the update. Notes of a newer
  // version (or a core put back by prepareCore): that update did not finish; the user is told and can try again.
  const news = whatsNew(app.getVersion(), kept.notes)
  const unfinished = news.failed !== null || coreRestored
  const reopen = news.show || unfinished ? kept.reopen : null
  kept = { ...kept, notes: null, reopen: null }
  save(kept)
  let pending = news.show
  let reopenOnce = reopen

  let state: UpdateState = enabled ? { kind: 'idle' } : { kind: 'off' }
  let downloaded: { version: string; notes: string } | null = null
  const tell = () => window()?.webContents.send(UPDATE_STATE_CHANNEL, state)
  const on = (e: UpdaterEvent) => {
    state = nextState(state, e, installs)
    tell()
  }

  const check = () => {
    if (!enabled) return
    autoUpdater.checkForUpdates().catch((e: unknown) => on({ type: 'error', message: e instanceof Error ? e.message : String(e) }))
  }

  if (enabled) {
    autoUpdater.autoDownload = installs
    autoUpdater.autoInstallOnAppQuit = installs
    autoUpdater.allowPrerelease = kept.beta
    autoUpdater.allowDowngrade = false
    autoUpdater.logger = null
    // Install into the folder this app runs from (not only where the registry says OVS was last installed).
    if (isPackaged()) (autoUpdater as unknown as { installDirectory?: string }).installDirectory = path.dirname(process.execPath)
    if (feed) {
      autoUpdater.forceDevUpdateConfig = true
      autoUpdater.setFeedURL({ provider: 'generic', url: feed })
    }
    autoUpdater.on('checking-for-update', () => on({ type: 'checking-for-update' }))
    autoUpdater.on('update-available', (i) => on({ type: 'update-available', version: i.version }))
    autoUpdater.on('download-progress', (p) => on({ type: 'download-progress', percent: p.percent }))
    autoUpdater.on('update-not-available', () => on({ type: 'update-not-available' }))
    autoUpdater.on('error', (e) => on({ type: 'error', message: e?.message ?? String(e) }))
    autoUpdater.on('update-downloaded', (i) => {
      downloaded = { version: i.version, notes: notesText(i.releaseNotes) }
      on({ type: 'update-downloaded', version: i.version })
    })
    if (kept.auto) setTimeout(check, FIRST_CHECK_AFTER_MS)
    setInterval(() => {
      if (load().auto) check()
    }, CHECK_EVERY_MS).unref?.()
  }

  /** Before the installer runs (on Restart to update, or on quit): keep the notes, make room for the new core. */
  // Once per update: Restart to update runs it, then the quit would again (and on another drive than userData the
  // core renamed in place would be taken for an earlier update's leftover).
  let installing = false
  const beforeInstall = (reopenDir: string | null) => {
    if (!downloaded || installing) return
    installing = true
    save({ ...load(), notes: downloaded, reopen: reopenDir })
    if (isPackaged()) {
      retireRunningCore(resources, retiredDir(), realFs, retireStamp(new Date()))
      setAppFileAside(home())
    }
  }
  /** The project to open again after Restart to update. */
  let reopenAfter: string | null = null

  ipcMain.on(UPDATE_GET_CHANNEL, (e) => {
    const info: UpdateInfo = { state, prefs: { auto: kept.auto, beta: kept.beta }, version: app.getVersion(), whatsNew: pending, reopen: reopenOnce, installs }
    reopenOnce = null
    e.returnValue = info
  })
  /** Only the studio's own window may change something here. */
  const mine = (e: Electron.IpcMainEvent) => !!window() && BrowserWindow.fromWebContents(e.sender) === window()
  ipcMain.on(UPDATE_CHECK_CHANNEL, (e) => mine(e) && check())
  ipcMain.on(UPDATE_PAGE_CHANNEL, (e) => {
    const page = mine(e) ? downloadPage(state) : null
    if (page) void shell.openExternal(page)
  })
  ipcMain.on(UPDATE_INSTALL_CHANNEL, (e, reopenDir: unknown) => {
    if (!mine(e) || state.kind !== 'ready') return
    reopenAfter = typeof reopenDir === 'string' ? reopenDir : null
    askClose()
  })
  ipcMain.on(UPDATE_PREFS_CHANNEL, (e, v: unknown) => {
    if (!mine(e)) return
    const p = v as { auto?: unknown; beta?: unknown }
    kept = { ...load(), auto: typeof p?.auto === 'boolean' ? p.auto : kept.auto, beta: typeof p?.beta === 'boolean' ? p.beta : kept.beta }
    save(kept)
    if (enabled) autoUpdater.allowPrerelease = kept.beta
  })
  ipcMain.on(UPDATE_SEEN_CHANNEL, (e) => {
    if (mine(e)) pending = null
  })

  if (unfinished) {
    // Once the window is up: say so plainly; Try again checks now, and the ready strip offers Restart to update.
    setTimeout(() => {
      const w = words()
      const win = window()
      const opts = {
        type: 'warning' as const,
        title: 'Open VFX Studio',
        message: w.updateUnfinished,
        detail: w.updateUnfinishedDetail.replace('{version}', app.getVersion()),
        buttons: [w.tryAgain, w.later],
        defaultId: 0,
        cancelId: 1,
      }
      void (win ? dialog.showMessageBox(win, opts) : dialog.showMessageBox(opts)).then((r) => {
        if (r.response === 0) check()
      })
    }, 1500)
  }

  return {
    install: (stayed) => {
      beforeInstall(reopenAfter)
      // An installer that does not start leaves OVS running, without a window: say so, once.
      let told = false
      const notGone = () => {
        if (!told) stayed()
        told = true
      }
      autoUpdater.once('error', notGone)
      setTimeout(notGone, QUIT_WITHIN_MS)
      // Silent install, then OVS opens again.
      setImmediate(() => autoUpdater.quitAndInstall(true, true))
    },
    beforeQuit: () => {
      if (state.kind === 'ready') beforeInstall(load().reopen)
    },
  }
}
