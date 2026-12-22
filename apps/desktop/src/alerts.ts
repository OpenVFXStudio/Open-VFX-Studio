// Closing while work runs and notifications, wired to Electron (the rules are in closing.ts, notifier.ts and
// notify.ts). The shell does both itself: the studio's page may hang, reload or be out of sight.
import { execFile, execFileSync } from 'node:child_process'
import { existsSync, rmSync } from 'node:fs'
import path from 'node:path'
import { app, BrowserWindow, dialog, ipcMain, Notification, shell } from 'electron'
import { CLOSE_ANSWER_CHANNEL, CLOSE_GET_CHANNEL, CLOSE_STATE_CHANNEL, closeAnswer, Closing, type CloseWhy, type Work } from './closing.js'
import { closeQuestion } from './closeWords.js'
import { CoreFeed } from './coreFeed.js'
import { identityOf, leftBehind } from './identity.js'
import type { Lang } from './language.js'
import { Notifier } from './notifier.js'
import {
  muted,
  muteOf,
  NOTIFY_GET_CHANNEL,
  NOTIFY_KEY,
  NOTIFY_MUTE_CHANNEL,
  NOTIFY_OPEN_CHANNEL,
  NOTIFY_SET_CHANNEL,
  NOTIFY_STATE_CHANNEL,
  NOTIFY_TEST_CHANNEL,
  NOTIFY_WINDOWS_CHANNEL,
  noteText,
  openOf,
  parseNotify,
  showInFolder,
  taskbar,
  windowsOff,
  withNotify,
  type Job,
  type MuteFor,
  type Note,
  type NotifySettings,
  type NotifyState,
} from './notify.js'
import { isPackaged } from './packaged.js'
import type { LinkSession, LinkSocket } from './recorderLink.js'

/** Who this copy of OVS is to Windows (identity.ts). */
export const who = identityOf({ packaged: isPackaged(), exe: process.execPath, exists: existsSync, asked: process.env.OVS_DEV_NOTIFICATIONS === '1' })
const canNotify = (): boolean => process.platform !== 'win32' || who.notifies

/** Before anything shows a window or a notification. */
export function setIdentity(): void {
  if (process.platform !== 'win32') return
  app.setAppUserModelId(who.id)
  if (canNotify()) app.setToastActivatorCLSID(who.activator)
}

/** A dev run takes back what its notifications left in Windows. */
function cleanUp(): void {
  if (process.platform !== 'win32' || !who.dev || !who.notifies) return
  const left = leftBehind(app.getPath('appData'))
  rmSync(left.shortcut, { force: true })
  for (const key of left.keys)
    try {
      execFileSync(REG, ['delete', key, '/f'], { windowsHide: true, timeout: 5000, stdio: 'ignore' })
    } catch {
      /* it was not there */
    }
}

const ASK_MS = 1000
/** A mute that ends, and Windows' own switch, are looked at this often. */
const LOOK_MS = 30_000
/** Notifications whose click still works (Electron forgets one that nothing holds). */
const HELD = 30

export type AlertsDeps = {
  window: () => BrowserWindow | null
  lang: () => Lang
  pref: (key: string) => string | null
  keep: (key: string, value: string) => void
  /** Whether this shell started the core (closing stops it). */
  owned: () => boolean
  /** Asks about and saves a recording that runs; false: keep recording. `other`: whether other work runs too. */
  recording: (other: () => Promise<boolean>) => Promise<boolean>
  go: (why: CloseWhy) => void
}
export type Alerts = { closing: Closing; setSession: (s: LinkSession) => void; stop: () => void }

export function startAlerts(d: AlertsDeps): Alerts {
  const send = (channel: string, v: unknown) => {
    const w = d.window()
    if (w && !w.isDestroyed()) w.webContents.send(channel, v)
  }
  const mine = (e: Electron.IpcMainEvent) => !!d.window() && BrowserWindow.fromWebContents(e.sender) === d.window()
  const inFront = () => {
    const w = d.window()
    return !!w && !w.isDestroyed() && w.isVisible() && !w.isMinimized() && w.isFocused()
  }
  const show = () => {
    const w = d.window()
    if (!w || w.isDestroyed()) return
    if (w.isMinimized()) w.restore()
    w.show()
    w.focus()
  }

  // The settings, kept beside the studio's small ones.
  let settings: NotifySettings = parseNotify(d.pref(NOTIFY_KEY))
  let windows: NotifyState['windows'] = canNotify() ? 'on' : 'dev'
  const state = (): NotifyState => ({ settings, muted: muted(settings.mute, Date.now()), windows })
  let told = JSON.stringify(state())
  const tell = () => {
    const s = state()
    const now = JSON.stringify(s)
    if (now === told) return
    told = now
    send(NOTIFY_STATE_CHANNEL, s)
  }
  const change = (s: NotifySettings) => {
    settings = s
    d.keep(NOTIFY_KEY, JSON.stringify(s))
    tell()
  }
  const look = () => {
    // A mute whose time is over goes, so a clock set back later does not bring it back.
    if (settings.mute && !muted(settings.mute, Date.now())) change({ ...settings, mute: null })
    if (process.platform !== 'win32' || !canNotify()) return
    void Promise.all([
      reg('HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\PushNotifications', 'ToastEnabled'),
      reg(`HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings\\${who.id}`, 'Enabled'),
    ]).then(([all, one]) => {
      windows = windowsOff(all, one) ? 'off' : 'on'
      tell()
    })
  }

  const held: Notification[] = []
  const put = (n: Note) => {
    if (!canNotify() || !Notification.isSupported()) return
    const lang = d.lang()
    const file = n.what === 'renderDone' && n.file && existsSync(n.file) ? n.file : null
    const x = new Notification({ ...noteText(n, lang), silent: !settings.sound, ...(file ? { actions: [{ type: 'button' as const, text: showInFolder(lang) }] } : {}) })
    x.on('click', () => {
      show()
      const to = openOf(n)
      if (to) send(NOTIFY_OPEN_CHANNEL, to)
    })
    if (file) x.on('action', () => shell.showItemInFolder(file))
    x.on('failed', () => look())
    held.push(x)
    if (held.length > HELD) held.shift()
    x.show()
  }

  // The taskbar: progress of the work, red after a failure until the user looks.
  const jobs = new Map<string, Job>()
  let failed = false
  let bar = ''
  const drawBar = () => {
    const w = d.window()
    if (!w || w.isDestroyed()) return
    const b = taskbar([...jobs.values()], failed)
    const now = `${b.mode} ${b.value.toFixed(2)}`
    if (now === bar) return
    bar = now
    w.setProgressBar(b.value, { mode: b.mode })
  }
  const seeJob = (j: Job) => {
    if (j.state === 'failed' && jobs.get(j.id) && jobs.get(j.id)!.state !== 'failed' && !inFront()) failed = true
    jobs.set(j.id, j)
  }

  const timer = { setTimer: (fn: () => void, ms: number) => setTimeout(fn, ms), clearTimer: (t: unknown) => clearTimeout(t as NodeJS.Timeout) }
  const notifier = new Notifier({ now: Date.now, inFront, settings: () => settings, show: put, ...timer })
  let core: string | null = null
  const feed = new CoreFeed({
    fetch: (url, init) => fetch(url, { ...init, signal: AbortSignal.timeout(ASK_MS) }),
    connect: (url) => new WebSocket(url) as unknown as LinkSocket,
    ...timer,
    onJobs: (list, from) => {
      if (from !== core) {
        core = from
        jobs.clear()
        failed = false
      }
      list.forEach(seeJob)
      notifier.jobs(list, from)
      drawBar()
    },
    onJob: (j) => {
      seeJob(j)
      notifier.job(j)
      drawBar()
    },
    onWork: (w: Work) => {
      notifier.work(w)
      closing.workChanged(w)
    },
  })

  const closing = new Closing({
    owned: d.owned,
    work: () => feed.work(),
    recording: () => d.recording(async () => d.owned() && !!(await feed.work())?.pieces.length),
    tell: (v) => send(CLOSE_STATE_CHANNEL, v),
    show,
    systemAsk: async (why, pieces, signal) => {
      const q = closeQuestion(why, pieces, d.lang())
      const opts = { type: 'question' as const, title: 'Open VFX Studio', message: q.message, detail: q.detail, buttons: q.buttons, defaultId: 0, cancelId: 0, noLink: true, signal }
      const w = d.window()
      const r = await (w && !w.isDestroyed() ? dialog.showMessageBox(w, opts) : dialog.showMessageBox(opts))
      return r.response === 2 ? 'now' : r.response === 1 ? 'whenDone' : 'keep'
    },
    go: d.go,
    ...timer,
  })

  ipcMain.on(CLOSE_GET_CHANNEL, (e) => {
    e.returnValue = closing.view()
  })
  ipcMain.on(CLOSE_ANSWER_CHANNEL, (e, v: unknown) => {
    const a = closeAnswer(v)
    if (a && mine(e)) closing.answer(a)
  })
  ipcMain.on(NOTIFY_GET_CHANNEL, (e) => {
    e.returnValue = state()
    look()
  })
  ipcMain.on(NOTIFY_SET_CHANNEL, (e, v: unknown) => {
    if (mine(e)) change(withNotify(settings, v))
  })
  ipcMain.on(NOTIFY_MUTE_CHANNEL, (e, v: unknown) => {
    if (mine(e) && (v === 'hour' || v === 'morning' || v === 'always' || v === 'off')) change({ ...settings, mute: muteOf(v satisfies MuteFor, new Date()) })
  })
  // Send a test: the user is looking at OVS and asked for it, so nothing but Windows holds it back.
  ipcMain.on(NOTIFY_TEST_CHANNEL, (e) => {
    if (mine(e)) put({ what: 'test' })
  })
  ipcMain.on(NOTIFY_WINDOWS_CHANNEL, (e) => {
    if (mine(e) && process.platform === 'win32') void shell.openExternal('ms-settings:notifications')
  })
  app.on('browser-window-focus', (_e, w) => {
    if (w !== d.window()) return
    failed = false
    drawBar()
  })
  const looking = setInterval(look, LOOK_MS)

  return {
    closing,
    setSession: (s) => feed.setSession(s),
    stop: () => {
      clearInterval(looking)
      feed.close()
      cleanUp()
    },
  }
}

const REG = path.join(process.env.SystemRoot ?? 'C:\\Windows', 'System32', 'reg.exe')
/** `reg query` of one value; empty when it is not there. */
const reg = (key: string, value: string): Promise<string> =>
  new Promise((resolve) => execFile(REG, ['query', key, '/v', value], { windowsHide: true, timeout: 5000 }, (e, out) => resolve(e ? '' : out)))
