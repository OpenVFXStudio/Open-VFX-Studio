// The window's own chrome: no system title bar or menu bar. The studio's project bar is the title bar (it is the drag
// area). On Windows and Linux the studio draws the minimize / maximize / close buttons itself, in its own style;
// macOS keeps its traffic lights. Pure (no electron import) so it is testable.
import path from 'node:path'

/** Height of the studio's project bar = the title bar, incl. its 1 px bottom border (keep in step with `.project-bar`
 * in the studio CSS). Windows sizes its buttons to the overlay. */
export const TITLE_BAR_H = 38
/** macOS: the traffic lights' area stops 1 px above the bar's bottom, so the bar's border line runs on under it. */
const OVERLAY_H = TITLE_BAR_H - 1

/** The studio tells the shell its theme (dark | light) on this IPC channel. */
export const THEME_CHANNEL = 'ovs:theme'

export type Theme = 'dark' | 'light'

/** The window's background until the page has painted: the studio's own (--ground in styles.css), per theme. */
export const THEME_COLORS: Record<Theme, string> = { dark: '#0b0c0d', light: '#d3d8da' }

export type Chrome = {
  titleBarStyle: 'hidden' | 'hiddenInset'
  /** macOS: gives the page the traffic lights' area (CSS env(titlebar-area-*)), so the bar keeps clear of them. */
  titleBarOverlay?: { height: number }
  /** Linux: no system frame at all (the studio draws the buttons). */
  frame?: false
  autoHideMenuBar: boolean
  backgroundColor: string
  icon?: string
}

/** Whether the studio draws the window buttons (everywhere but macOS, which keeps its traffic lights). */
export const drawsOwnButtons = (platform: string): boolean => platform !== 'darwin'

/** The page asks the window to minimize, maximize or restore, or close on this IPC channel. */
export const WINDOW_CHANNEL = 'ovs:window'
/** The shell tells the page whether the window is maximized (the middle button's icon) on this channel. */
export const WINDOW_STATE_CHANNEL = 'ovs:window-state'

export type WindowAction = 'minimize' | 'toggleMaximize' | 'close'
/** What the page asked for, if it is one of the three; anything else is ignored. */
export const windowAction = (v: unknown): WindowAction | null => (v === 'minimize' || v === 'toggleMaximize' || v === 'close' ? v : null)

/** The smallest window the studio lays out well (preview, side panel, timeline and the agent window all fit). */
export const MIN_WINDOW = { minWidth: 1024, minHeight: 640 }

/** The window options, in `theme` (the last one the studio reported, so the window does not flash the other one). */
export function windowChrome(platform: string, assetsDir: string, theme: Theme = 'dark'): Chrome {
  const base = { autoHideMenuBar: false, backgroundColor: THEME_COLORS[theme], ...MIN_WINDOW }
  // macOS: the traffic lights stay; the app bundle carries the icon.
  if (platform === 'darwin') return { ...base, titleBarStyle: 'hiddenInset', titleBarOverlay: { height: OVERLAY_H } }
  return {
    ...base,
    titleBarStyle: 'hidden',
    ...(platform === 'linux' ? { frame: false as const } : {}),
    icon: path.join(assetsDir, platform === 'win32' ? 'icon.ico' : 'icon.png'),
  }
}

/** What the shell's theme file holds. `v`: until 0.2.0 it said System although nobody had chosen that. */
export const themeText = (theme: Theme, pref: unknown): string =>
  JSON.stringify({ theme, pref: pref === 'system' || pref === 'dark' || pref === 'light' ? pref : undefined, v: 2 })
const unchosen = (s: { pref?: unknown; v?: unknown } | null): boolean => s?.pref === 'system' && s.v !== 2

/** The theme saved in the shell's theme file; dark when missing, unreadable, or never chosen. */
export function parseSavedTheme(text: string | null): Theme {
  try {
    const s = JSON.parse(text ?? '') as { theme?: unknown; pref?: unknown; v?: unknown } | null
    return s?.theme === 'light' && !unchosen(s) ? 'light' : 'dark'
  } catch {
    return 'dark'
  }
}

/** What the page sent, if it is a theme; anything else is ignored. */
export const themeFromPage = (v: unknown): Theme | null => (v === 'dark' || v === 'light' ? v : null)

/** Electron's nativeTheme.themeSource for the studio's choice: on System the OS decides (setting it to the resolved
 * theme would hide later OS changes from the page); otherwise the theme itself. */
export const themeSourceFor = (pref: unknown, theme: Theme): 'system' | Theme => (pref === 'system' ? 'system' : theme)

/** The studio asks for the kept choice once, synchronously, while its page loads. */
export const THEME_PREF_CHANNEL = 'ovs:theme-pref'

export type ThemePref = 'system' | Theme

/** The choice (System / Dark / Light) saved in the shell's theme file; null when none was saved. */
export function parseSavedPref(text: string | null): ThemePref | null {
  try {
    const s = JSON.parse(text ?? '') as { pref?: unknown; v?: unknown } | null
    const p = unchosen(s) ? null : s?.pref
    return p === 'system' || p === 'dark' || p === 'light' ? p : null
  } catch {
    return null
  }
}
