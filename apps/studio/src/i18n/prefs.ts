// The language choice (System, English, 한국어…): kept per user like the theme (theme.ts). System follows the OS
// languages and falls back to English. No store import here, so the store can read the saved choice.
import { en, type Messages } from './en'
import { ko } from './ko'

export type Lang = 'en' | 'ko'
export type LangPref = 'system' | Lang

/** Every language OVS has, by its own name. A new language: one dictionary file plus one line here. */
export const LANGUAGES: readonly { id: Lang; name: string }[] = [
  { id: 'en', name: 'English' },
  { id: 'ko', name: '한국어' },
]

export const MESSAGES: Record<Lang, Messages> = { en, ko }

const KEY = 'ovs.language'
export const isPref = (v: unknown): v is LangPref => v === 'system' || LANGUAGES.some((l) => l.id === v)

/** The language for a choice; on System the first OS language OVS has ("ko-KR" → ko), else English. */
export function resolveLang(pref: LangPref, systemLangs: readonly string[]): Lang {
  if (pref !== 'system') return pref
  for (const tag of systemLangs) {
    const base = tag.toLowerCase().split(/[-_]/)[0]
    const hit = LANGUAGES.find((l) => l.id === base)
    if (hit) return hit.id
  }
  return 'en'
}

const defaultStorage = (): Storage | undefined => {
  try {
    return globalThis.localStorage
  } catch {
    return undefined
  }
}

/** In the desktop app the choice its shell kept (the page origin changes every run; the recorder window's page gets it
 * from its own preload); else localStorage; else System. */
export function loadLangPref(storage: Storage | undefined = defaultStorage()): LangPref {
  type Kept = { languagePref?: unknown }
  const g = globalThis as { ovsDesktop?: Kept; ovsRecorder?: Kept }
  const kept = g.ovsDesktop?.languagePref ?? g.ovsRecorder?.languagePref
  if (isPref(kept)) return kept
  try {
    const v = storage?.getItem(KEY)
    return isPref(v) ? v : 'system'
  } catch {
    return 'system'
  }
}

export function saveLangPref(pref: LangPref, storage: Storage | undefined = defaultStorage()): void {
  try {
    storage?.setItem(KEY, pref)
  } catch {
    /* storage blocked: the choice lasts this session */
  }
}

/** The OS languages the page sees, most preferred first. */
export const systemLanguages = (): readonly string[] => {
  const n = globalThis.navigator
  return n?.languages?.length ? n.languages : n?.language ? [n.language] : []
}
