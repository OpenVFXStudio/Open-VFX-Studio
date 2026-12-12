// In-app updates, wired to Electron and electron-updater (the pure logic is in updates.ts). Windows, installed app only
// (macOS needs a signed, notarized app to update itself; in dev there is nothing to update). OVS_UPDATE_FEED points the
// updater at a generic feed (a folder served over HTTP) to check the flow without a GitHub release.
import { app, BrowserWindow, ipcMain } from 'electron'
import electronUpdater from 'electron-updater'
import { existsSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import path from 'node:path'
import {
  cleanupOldCore,
  nextState,
  notesText,
  parseUpdatesFile,
  retireRunningCore,
  UPDATE_CHECK_CHANNEL,
  UPDATE_GET_CHANNEL,
  UPDATE_INSTALL_CHANNEL,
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

const realFs: CoreFs = {
  exists: (p) => existsSync(p),
  rename: (a, b) => renameSync(a, b),
  remove: (p) => rmSync(p, { force: true }),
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

/** Starts the updater and answers the studio. `window()` is the studio window (or null while there is none). */
export function startUpdates(window: () => BrowserWindow | null): void {
  const feed = process.env.OVS_UPDATE_FEED
  const enabled = (app.isPackaged && process.platform === 'win32') || !!feed
  const resources = process.resourcesPath
  if (app.isPackaged) cleanupOldCore(resources, realFs)

  let kept = load()
  // What's new: shown once on the first start of the version whose notes were saved before the update.
  const news = whatsNew(app.getVersion(), kept.notes)
  const reopen = news.show ? kept.reopen : null
  kept = { ...kept, notes: news.keep, reopen: news.keep ? kept.reopen : null }
  save(kept)
  let pending = news.show
  let reopenOnce = reopen

  let state: UpdateState = enabled ? { kind: 'idle' } : { kind: 'off' }
  let downloaded: { version: string; notes: string } | null = null
  const tell = () => window()?.webContents.send(UPDATE_STATE_CHANNEL, state)
  const on = (e: UpdaterEvent) => {
    state = nextState(state, e)
    tell()
  }

  const check = () => {
    if (!enabled) return
    autoUpdater.checkForUpdates().catch((e: unknown) => on({ type: 'error', message: e instanceof Error ? e.message : String(e) }))
  }

  if (enabled) {
    autoUpdater.autoDownload = true
    autoUpdater.autoInstallOnAppQuit = true
    autoUpdater.allowPrerelease = kept.beta
    autoUpdater.allowDowngrade = false
    autoUpdater.logger = null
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
  const beforeInstall = (reopenDir: string | null) => {
    if (!downloaded) return
    save({ ...load(), notes: downloaded, reopen: reopenDir })
    if (app.isPackaged) retireRunningCore(resources, realFs)
  }
  app.on('before-quit', () => {
    if (state.kind === 'ready') beforeInstall(load().reopen)
  })

  ipcMain.on(UPDATE_GET_CHANNEL, (e) => {
    const info: UpdateInfo = { state, prefs: { auto: kept.auto, beta: kept.beta }, version: app.getVersion(), whatsNew: pending, reopen: reopenOnce }
    reopenOnce = null
    e.returnValue = info
  })
  ipcMain.on(UPDATE_CHECK_CHANNEL, () => check())
  ipcMain.on(UPDATE_INSTALL_CHANNEL, (_e, reopenDir: unknown) => {
    if (state.kind !== 'ready') return
    beforeInstall(typeof reopenDir === 'string' ? reopenDir : null)
    // Silent install, then OVS opens again.
    setImmediate(() => autoUpdater.quitAndInstall(true, true))
  })
  ipcMain.on(UPDATE_PREFS_CHANNEL, (_e, v: unknown) => {
    const p = v as { auto?: unknown; beta?: unknown }
    kept = { ...load(), auto: typeof p?.auto === 'boolean' ? p.auto : kept.auto, beta: typeof p?.beta === 'boolean' ? p.beta : kept.beta }
    save(kept)
    if (enabled) autoUpdater.allowPrerelease = kept.beta
  })
  ipcMain.on(UPDATE_SEEN_CHANNEL, () => {
    pending = null
  })
}
