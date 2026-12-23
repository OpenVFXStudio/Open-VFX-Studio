// The opening's clear window over the display the pointer is on (its course: opening.ts, its page: page.ts). Everything on the
// desktop stays usable beneath it: it never takes the focus, has no button on the taskbar, and lets every click through but one
// on the place where the studio is about to stand.
import os from 'node:os'
import path from 'node:path'
import { BrowserWindow, ipcMain, screen, systemPreferences } from 'electron'
import { OPENING_BACK, OPENING_ON_PLACE, OPENING_SAID, OPENING_THROUGH } from './channels.js'
import type { Picture, Said } from './opening.js'
import { cornerOf, studioPlace } from './place.js'

export const lessMotion = (): boolean => systemPreferences.getAnimationSettings().prefersReducedMotion

/** The display OVS was started on, and where the studio's window stands on it. */
export function whereToOpen() {
  const display = screen.getDisplayNearestPoint(screen.getCursorScreenPoint())
  return { display, ...studioPlace(display) }
}

export function openFilm(at: ReturnType<typeof whereToOpen>, look: { lang: string; theme: string }, said: (s: Said) => void) {
  const { bounds, scaleFactor } = at.display
  const over = new BrowserWindow({
    ...bounds,
    show: false,
    transparent: true,
    backgroundColor: '#00000000',
    frame: false,
    thickFrame: false,
    hasShadow: false,
    resizable: false,
    movable: false,
    minimizable: false,
    maximizable: false,
    fullscreenable: false,
    focusable: false,
    skipTaskbar: true,
    alwaysOnTop: true,
    enableLargerThanScreen: true,
    webPreferences: { sandbox: true, contextIsolation: true, nodeIntegration: false, backgroundThrottling: false, preload: path.join(__dirname, 'openingPreload.cjs') },
  })
  over.setAlwaysOnTop(true, 'screen-saver')
  // (It hears the pointer move, no more.)
  over.setIgnoreMouseEvents(true, { forward: true })
  over.setBounds(bounds)
  over.showInactive()
  const mine = (e: Electron.IpcMainEvent) => !over.isDestroyed() && e.sender === over.webContents
  let deaf = false
  const onSaid = (e: Electron.IpcMainEvent, s: Said) => mine(e) && said(s)
  const onPlace = (e: Electron.IpcMainEvent, on: unknown) => mine(e) && !deaf && over.setIgnoreMouseEvents(on !== true, { forward: true })
  ipcMain.on(OPENING_SAID, onSaid)
  ipcMain.on(OPENING_ON_PLACE, onPlace)
  over.on('closed', () => {
    ipcMain.off(OPENING_SAID, onSaid)
    ipcMain.off(OPENING_ON_PLACE, onPlace)
  })
  over.webContents.on('render-process-gone', () => said({ kind: 'failed', why: 'gone' }))
  over.webContents.on('will-navigate', (e) => e.preventDefault())
  over.webContents.setWindowOpenHandler(() => ({ action: 'deny' }))
  const px = (v: number) => Math.round(v * scaleFactor)
  void over
    .loadFile(path.join(__dirname, 'opening.html'), {
      query: { ...look, place: JSON.stringify(at.pixels), size: JSON.stringify([px(bounds.width), px(bounds.height)]), radius: String(cornerOf(process.platform, os.release(), scaleFactor)) },
    })
    .catch(() => said({ kind: 'failed', why: 'page' }))
  const send = (channel: string, v?: unknown) => void (over.isDestroyed() || over.webContents.send(channel, v))
  return {
    back: (p: Picture | null) => send(OPENING_BACK, p),
    through: () => send(OPENING_THROUGH),
    raise: () => void (over.isDestroyed() || over.moveTop()),
    /** The studio stands beneath: every click is its own from now on. */
    deaf() {
      deaf = true
      if (!over.isDestroyed()) over.setIgnoreMouseEvents(true)
    },
    close: () => void (over.isDestroyed() || over.destroy()),
  }
}

/** A window nobody sees yet, as it is drawn. */
export async function pictureOf(win: BrowserWindow | null): Promise<Picture | null> {
  if (!win || win.isDestroyed()) return null
  const shot = await win.webContents.capturePage(undefined, { stayHidden: true })
  return shot.isEmpty() ? null : { ...shot.getSize(1), bgra: shot.toBitmap() }
}
