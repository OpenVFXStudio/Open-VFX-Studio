// Dark / light mode. Dark until another is chosen. The choice (System, Dark, Light) is kept per user in localStorage; System follows the OS.
// The resolved theme goes on <html data-theme>, where styles.css switches every token, and to the desktop shell
// (its title bar buttons and window background).
import type { StoreApi, UseBoundStore } from 'zustand'
import type { StudioState } from './store'

export type ThemePref = 'system' | 'dark' | 'light'
export type Theme = 'dark' | 'light'

const KEY = 'ovs.theme'
const PREFS: readonly ThemePref[] = ['system', 'dark', 'light']

export const resolveTheme = (pref: ThemePref, systemDark: boolean): Theme => (pref === 'system' ? (systemDark ? 'dark' : 'light') : pref)

const defaultStorage = (): Storage | undefined => {
  try {
    return globalThis.localStorage
  } catch {
    return undefined
  }
}

/** The choice: in the desktop app the one its shell kept (the page origin changes every run, so localStorage forgets);
 * else localStorage; else Dark. */
export function loadThemePref(storage: Storage | undefined = defaultStorage()): ThemePref {
  const kept = (globalThis as { ovsDesktop?: { themePref?: unknown } }).ovsDesktop?.themePref
  if (PREFS.includes(kept as ThemePref)) return kept as ThemePref
  try {
    const v = storage?.getItem(KEY)
    return PREFS.includes(v as ThemePref) ? (v as ThemePref) : 'dark'
  } catch {
    return 'dark'
  }
}

export function saveThemePref(pref: ThemePref, storage: Storage | undefined = defaultStorage()): void {
  try {
    storage?.setItem(KEY, pref)
  } catch {
    /* storage blocked: the choice lasts this session */
  }
}

type MediaQuery = { matches: boolean; addEventListener(t: 'change', l: (e: { matches: boolean }) => void): void; removeEventListener(t: 'change', l: (e: { matches: boolean }) => void): void }
type MatchMedia = (q: string) => MediaQuery

/** The desktop shell gets the theme (title bar, window background) and the choice: on System it leaves the OS setting
 * alone (Electron's themeSource), or the page would stop seeing the OS change. */
const tellShell = (t: Theme, pref: ThemePref) => (globalThis as { ovsDesktop?: { setTheme?: (t: Theme, pref: ThemePref) => void } }).ovsDesktop?.setTheme?.(t, pref)

/** Applies the theme now and whenever the choice or (on System) the OS changes. Returns a stop function. */
export function startTheme(store: UseBoundStore<StoreApi<StudioState>>, matchMedia: MatchMedia | undefined = globalThis.matchMedia?.bind(globalThis)): () => void {
  const mql = matchMedia?.('(prefers-color-scheme: dark)')
  let told = ''
  const apply = () => {
    const pref = store.getState().theme
    const t = resolveTheme(pref, mql ? mql.matches : true)
    if (document.documentElement.dataset.theme !== t) document.documentElement.dataset.theme = t
    if (store.getState().resolvedTheme !== t) store.setState({ resolvedTheme: t })
    if (told === `${t}|${pref}`) return
    told = `${t}|${pref}`
    tellShell(t, pref)
  }
  apply()
  const onOs = () => apply()
  mql?.addEventListener('change', onOs)
  const unsub = store.subscribe((s, prev) => {
    if (s.theme !== prev.theme) apply()
  })
  return () => {
    mql?.removeEventListener('change', onOs)
    unsub()
  }
}
