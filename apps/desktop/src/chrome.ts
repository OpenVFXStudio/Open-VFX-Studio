// The window's own chrome: no system title bar or menu bar. The studio's project bar is the title bar (it is the drag
// area). On Windows and Linux the studio draws the minimize / maximize / close buttons itself, in its glass style (the
// system's own, on a clear overlay, vanish over Acrylic); macOS keeps its traffic lights. Pure (no electron import) so
// it is testable.
import path from 'node:path'

/** Height of the studio's project bar = the title bar, incl. its 1 px bottom border (keep in step with `.project-bar`
 * in the studio CSS). 33 px matches a standard Windows title bar; Windows sizes its buttons to the overlay. */
export const TITLE_BAR_H = 33
/** macOS: the traffic lights' area stops 1 px above the bar's bottom, so the bar's border line runs on under it. */
const OVERLAY_H = TITLE_BAR_H - 1

/** The studio tells the shell its theme (dark | light) on this IPC channel. */
export const THEME_CHANNEL = 'ovs:theme'

export type Theme = 'dark' | 'light'

/** Title bar (= studio --g2), its button symbols (= --ink) and the window background (= --g1), per theme. */
export const THEME_COLORS: Record<Theme, { bar: string; symbol: string; background: string }> = {
  dark: { bar: '#252526', symbol: '#ececea', background: '#1d1d1e' },
  light: { bar: '#fbfbfb', symbol: '#1c1c1d', background: '#f3f3f3' },
}

export type Chrome = {
  titleBarStyle: 'hidden' | 'hiddenInset'
  /** macOS: gives the page the traffic lights' area (CSS env(titlebar-area-*)), so the bar keeps clear of them. */
  titleBarOverlay?: { height: number }
  /** Linux: no system frame at all (the studio draws the buttons). */
  frame?: false
  autoHideMenuBar: boolean
  backgroundColor: string
  /** Windows 11: the desktop shows through the window, blurred (DESIGN.md §1, Liquid Glass). */
  backgroundMaterial?: 'acrylic'
  /** macOS: the same, its own way. */
  vibrancy?: 'under-window'
  visualEffectState?: 'active'
  icon?: string
}

/** What the window is made of, so the page lets it through: Acrylic (Windows), vibrancy (macOS), else nothing. The OS
 * itself falls back to a solid colour when the user turns transparency effects off. */
export type Material = 'acrylic' | 'vibrancy'
export const materialFor = (platform: string): Material | null => (platform === 'win32' ? 'acrylic' : platform === 'darwin' ? 'vibrancy' : null)

const CLEAR = '#00000000'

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
  const c = THEME_COLORS[theme]
  const material = materialFor(platform)
  const base = { autoHideMenuBar: false, backgroundColor: material ? CLEAR : c.background, ...MIN_WINDOW }
  // macOS: the traffic lights stay; the app bundle carries the icon.
  if (platform === 'darwin')
    return { ...base, titleBarStyle: 'hiddenInset', titleBarOverlay: { height: OVERLAY_H }, vibrancy: 'under-window', visualEffectState: 'active' }
  return {
    ...base,
    titleBarStyle: 'hidden',
    ...(platform === 'linux' ? { frame: false as const } : {}),
    ...(material === 'acrylic' ? { backgroundMaterial: 'acrylic' as const } : {}),
    icon: path.join(assetsDir, platform === 'win32' ? 'icon.ico' : 'icon.png'),
  }
}

/** The theme saved in the shell's theme file; dark when missing or unreadable. */
export function parseSavedTheme(text: string | null): Theme {
  try {
    return (JSON.parse(text ?? '') as { theme?: unknown })?.theme === 'light' ? 'light' : 'dark'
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
    const p = (JSON.parse(text ?? '') as { pref?: unknown })?.pref
    return p === 'system' || p === 'dark' || p === 'light' ? p : null
  } catch {
    return null
  }
}
