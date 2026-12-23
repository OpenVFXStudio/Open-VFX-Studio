// Sandboxed preload: the page gets a marker and the system file pickers (the studio talks to the core over HTTP/WS).
// `pick` only shows a dialog and returns the chosen paths; `reveal` shows an existing file in its folder; `setTheme`
// tells the window dark or light; `setLanguage` tells the shell which language its own dialogs use; `windowButtons` (Windows,
// Linux) minimizes, maximizes or closes the window for the studio's own title bar buttons. None of them reads or writes
// the user's files.
import { contextBridge, ipcRenderer, webUtils } from 'electron'
import { PICK_CHANNEL, REVEAL_CHANNEL } from './pickers.js' // bundled in by build.mjs
import { drawsOwnButtons, THEME_CHANNEL, THEME_PREF_CHANNEL, WINDOW_CHANNEL, WINDOW_STATE_CHANNEL } from './chrome.js'
import { LANGUAGE_CHANNEL, LANGUAGE_PREF_CHANNEL } from './language.js'
import { CLOSE_ANSWER_CHANNEL, CLOSE_GET_CHANNEL, CLOSE_STATE_CHANNEL, type CloseAnswer, type CloseView } from './closing.js'
import {
  NOTIFY_GET_CHANNEL,
  NOTIFY_MUTE_CHANNEL,
  NOTIFY_OPEN_CHANNEL,
  NOTIFY_SET_CHANNEL,
  NOTIFY_STATE_CHANNEL,
  NOTIFY_TEST_CHANNEL,
  NOTIFY_WINDOWS_CHANNEL,
  type MuteFor,
  type NoteOpen,
  type NotifySettings,
  type NotifyState,
} from './notify.js'
import { STAGE_CHANNEL, type StagePicture, type StageRect } from './stagePicture.js'
import { STUDIO_AWAITED, STUDIO_SEEN, STUDIO_STANDS } from './opening/channels.js'
import { UI_PREF_SET_CHANNEL, UI_PREFS_CHANNEL } from './uiPrefs.js'
import { STUDIO_REC_ANSWER, STUDIO_REC_LIVE, STUDIO_REC_SOURCES, STUDIO_REC_START, unwrap, type StudioCaptureSource, type VoiceLive } from './recorderIpc.js'
import type { CoreReply } from './recorderLink.js'
import {
  UPDATE_CHECK_CHANNEL,
  UPDATE_GET_CHANNEL,
  UPDATE_INSTALL_CHANNEL,
  UPDATE_PAGE_CHANNEL,
  UPDATE_PREFS_CHANNEL,
  UPDATE_SEEN_CHANNEL,
  UPDATE_STATE_CHANNEL,
  type UpdateInfo,
  type UpdatePrefs,
  type UpdateState,
} from './updates.js'

/** The theme choice the shell kept (System / Dark / Light, or null), read once before the page paints. */
let themePref: unknown = null
try {
  themePref = ipcRenderer.sendSync(THEME_PREF_CHANNEL)
} catch {
  /* the studio falls back to its own storage */
}

/** The language choice the shell kept (System / English / 한국어…, or null), read once before the page paints. */
let languagePref: unknown = null
try {
  languagePref = ipcRenderer.sendSync(LANGUAGE_PREF_CHANNEL)
} catch {
  /* the studio falls back to its own storage */
}

/** The studio's small UI settings the shell kept (volume, folded tools, the agent window's place), read once. */
let uiPrefs: unknown = {}
try {
  uiPrefs = ipcRenderer.sendSync(UI_PREFS_CHANNEL)
} catch {
  /* the studio falls back to its own storage */
}

/** The film at the start of OVS waits for this page's first picture (null: there is none, or it is over). */
type OpeningAwaits = { project: boolean }
let awaits: OpeningAwaits | null = null
try {
  awaits = ipcRenderer.sendSync(STUDIO_AWAITED) as OpeningAwaits | null
} catch {
  /* the page opens by itself */
}

/** Calls `cb` with what main sends on `channel`; returns a function that stops. */
function listen<T>(channel: string, cb: (v: T) => void): () => void {
  const on = (_e: unknown, v: T) => cb(v)
  ipcRenderer.on(channel, on)
  return () => void ipcRenderer.removeListener(channel, on)
}

contextBridge.exposeInMainWorld('ovsDesktop', {
  shell: 'electron',
  themePref,
  languagePref,
  uiPrefs,
  setUiPref: (key: string, value: string): void => ipcRenderer.send(UI_PREF_SET_CHANNEL, key, value),
  pick: (req: unknown): Promise<string[]> => ipcRenderer.invoke(PICK_CHANNEL, req),
  /** A file dropped from Explorer or Finder: its path on disk, for importing (empty for one that is not a file). */
  pathOf: (file: File): string => webUtils.getPathForFile(file),
  reveal: (path: string): Promise<void> => ipcRenderer.invoke(REVEAL_CHANNEL, path),
  /** A rectangle of this window as it is drawn, small (the scopes): red, green, blue, alpha. */
  stagePicture: (rect: StageRect): Promise<StagePicture | null> => ipcRenderer.invoke(STAGE_CHANNEL, rect),
  setTheme: (theme: 'dark' | 'light', pref: 'system' | 'dark' | 'light'): void => ipcRenderer.send(THEME_CHANNEL, theme, pref),
  setLanguage: (lang: string, pref: string): void => ipcRenderer.send(LANGUAGE_CHANNEL, lang, pref),
  /** The system's kind and version, for a problem report (Help). */
  system: (): { platform: string; version: string } => ({ platform: process.platform, version: process.getSystemVersion() }),
  /** In-app updates: what the shell's updater is doing, and asking it to check, install or change its prefs. */
  updates: {
    get: (): UpdateInfo | null => {
      try {
        return ipcRenderer.sendSync(UPDATE_GET_CHANNEL) as UpdateInfo
      } catch {
        return null
      }
    },
    onState: (cb: (s: UpdateState) => void): (() => void) => {
      const on = (_e: unknown, s: UpdateState) => cb(s)
      ipcRenderer.on(UPDATE_STATE_CHANNEL, on)
      return () => ipcRenderer.removeListener(UPDATE_STATE_CHANNEL, on)
    },
    check: (): void => ipcRenderer.send(UPDATE_CHECK_CHANNEL),
    install: (reopenDir: string | null): void => ipcRenderer.send(UPDATE_INSTALL_CHANNEL, reopenDir),
    openPage: (): void => ipcRenderer.send(UPDATE_PAGE_CHANNEL),
    setPrefs: (p: Partial<UpdatePrefs>): void => ipcRenderer.send(UPDATE_PREFS_CHANNEL, p),
    seenWhatsNew: (): void => ipcRenderer.send(UPDATE_SEEN_CHANNEL),
  },
  /** Closing while work runs (closing.ts): what to ask or say, and the user's answer. */
  closing: {
    get: (): CloseView => ipcRenderer.sendSync(CLOSE_GET_CHANNEL) as CloseView,
    onState: (cb: (v: CloseView) => void): (() => void) => listen(CLOSE_STATE_CHANNEL, cb),
    answer: (a: CloseAnswer): void => ipcRenderer.send(CLOSE_ANSWER_CHANNEL, a),
  },
  /** Notifications (notify.ts): their settings, the mute, a test, and where a clicked one leads. */
  notify: {
    get: (): NotifyState => ipcRenderer.sendSync(NOTIFY_GET_CHANNEL) as NotifyState,
    onState: (cb: (s: NotifyState) => void): (() => void) => listen(NOTIFY_STATE_CHANNEL, cb),
    set: (change: Partial<NotifySettings>): void => ipcRenderer.send(NOTIFY_SET_CHANNEL, change),
    mute: (how: MuteFor): void => ipcRenderer.send(NOTIFY_MUTE_CHANNEL, how),
    test: (): void => ipcRenderer.send(NOTIFY_TEST_CHANNEL),
    openWindowsSettings: (): void => ipcRenderer.send(NOTIFY_WINDOWS_CHANNEL),
    onOpen: (cb: (to: NoteOpen) => void): (() => void) => listen(NOTIFY_OPEN_CHANNEL, cb),
  },
  /** Recording (the recorder window does the capture): the screens and windows to pick from (320 px thumbnails as data
   * URLs), and the studio's Record (POST /api/recordings) and its answer to an agent's ask (POST
   * /api/recordings/{id}/answer), both made by the shell with the recorder's key: the core's answer as {ok, status,
   * body}. A call the shell refuses rejects with {code, message}. */
  recorder: {
    sources: async (): Promise<StudioCaptureSource[]> => unwrap<StudioCaptureSource[]>(await ipcRenderer.invoke(STUDIO_REC_SOURCES)),
    start: async (body: unknown): Promise<CoreReply> => unwrap<CoreReply>(await ipcRenderer.invoke(STUDIO_REC_START, body)),
    answer: async (id: string, allow: boolean): Promise<CoreReply> => unwrap<CoreReply>(await ipcRenderer.invoke(STUDIO_REC_ANSWER, id, allow)),
    /** A voice being recorded: the countdown's number (0: it records) and the mic's level, ten times a second. */
    onLive: (cb: (v: VoiceLive) => void): (() => void) => listen(STUDIO_REC_LIVE, cb),
  },
  /** The opening: the page says that its first picture stands, and hears when it is seen. */
  opening: awaits && {
    project: awaits.project,
    stands: (): void => ipcRenderer.send(STUDIO_STANDS),
    onSeen: (then: () => void): void => void ipcRenderer.once(STUDIO_SEEN, () => then()),
  },
  windowButtons: drawsOwnButtons(process.platform)
    ? {
        minimize: (): void => ipcRenderer.send(WINDOW_CHANNEL, 'minimize'),
        toggleMaximize: (): void => ipcRenderer.send(WINDOW_CHANNEL, 'toggleMaximize'),
        close: (): void => ipcRenderer.send(WINDOW_CHANNEL, 'close'),
        isMaximized: (): boolean => ipcRenderer.sendSync(WINDOW_STATE_CHANNEL) === true,
        /** Calls back with the new state whenever the window is maximized or restored; returns a function that stops. */
        onMaximized: (cb: (maximized: boolean) => void): (() => void) => {
          const on = (_e: unknown, v: unknown) => cb(v === true)
          ipcRenderer.on(WINDOW_STATE_CHANNEL, on)
          return () => ipcRenderer.removeListener(WINDOW_STATE_CHANNEL, on)
        },
      }
    : null,
})
