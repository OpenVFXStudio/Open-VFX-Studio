// Translated UI strings. Components call `useT()` (re-renders on a language change); code outside React calls `t()`
// at the moment it needs a string (never at module load, or it would keep the first language).
import type { StoreApi, UseBoundStore } from 'zustand'
import { useStudio, type StudioState } from '../store'
import type { Messages } from './en'
import { isPref, MESSAGES, resolveLang, systemLanguages, type Lang, type LangPref } from './prefs'

export type { Messages } from './en'
export { LANGUAGES, type Lang, type LangPref } from './prefs'

/** The dictionary for the current language. */
export const t = (): Messages => MESSAGES[useStudio.getState().lang]

/** The dictionary for the current language, as a hook. */
export const useT = (): Messages => MESSAGES[useStudio((s) => s.lang)]

const tellShell = (lang: Lang, pref: LangPref) => (globalThis as { ovsDesktop?: { setLanguage?: (l: Lang, p: LangPref) => void } }).ovsDesktop?.setLanguage?.(lang, pref)

type ShellLanguage = { onLanguage?: (cb: (pref: unknown) => void) => () => void }

/** Applies the language now and whenever the choice changes: the store, <html lang>, and the desktop shell (its own
 * dialogs). In the recorder window the choice also comes from the shell each time the studio changes it, so the
 * recording bar follows at once. Returns a stop function. */
export function startLanguage(store: UseBoundStore<StoreApi<StudioState>>, systemLangs: readonly string[] = systemLanguages()): () => void {
  let told = ''
  const apply = () => {
    const pref = store.getState().language
    const lang = resolveLang(pref, systemLangs)
    // The page first: who draws again for the store's change reads the page's font for this language (the timeline).
    if (typeof document !== 'undefined' && document.documentElement.lang !== lang) document.documentElement.lang = lang
    if (store.getState().lang !== lang) store.setState({ lang })
    if (told === `${lang}|${pref}`) return
    told = `${lang}|${pref}`
    tellShell(lang, pref)
  }
  apply()
  const unsubscribe = store.subscribe((s, prev) => {
    if (s.language !== prev.language) apply()
  })
  const fromShell = (globalThis as { ovsRecorder?: ShellLanguage }).ovsRecorder?.onLanguage?.((pref) => {
    if (isPref(pref) && store.getState().language !== pref) store.setState({ language: pref })
  })
  return () => {
    unsubscribe()
    fromShell?.()
  }
}
