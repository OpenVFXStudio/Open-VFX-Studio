// The language choice (System, English, 한국어…): kept per user like the theme (theme.ts). System follows the OS
// languages and falls back to English. No store import here, so the store can read the saved choice.
import { de } from './de'
import { en, type Messages } from './en'
import { es } from './es'
import { fr } from './fr'
import { ja } from './ja'
import { ko } from './ko'
import { ptBR } from './pt-BR'
import { firstOf, KNOWN, type KnownLang } from './tags'
import { filled } from './waiting'
import { zhHans } from './zh-Hans'
import { zhHant } from './zh-Hant'

/** A new language: one dictionary file plus one line here (its name and system tags are in tags.ts). */
const DICTIONARIES = {
  en,
  ko,
  ja: filled(ja),
  'zh-Hans': filled(zhHans),
  'zh-Hant': filled(zhHant),
  es: filled(es),
  'pt-BR': filled(ptBR),
  fr: filled(fr),
  de: filled(de),
} satisfies Partial<Record<KnownLang, Messages>>

export type Lang = keyof typeof DICTIONARIES
export type LangPref = 'system' | Lang

export const MESSAGES: Record<Lang, Messages> = DICTIONARIES

/** Every language OVS has, by its own name: those with a dictionary, so a half finished one cannot be picked. */
export const LANGUAGES: readonly { id: Lang; name: string }[] = KNOWN.flatMap((l) => (l.id in DICTIONARIES ? [{ id: l.id as Lang, name: l.name }] : []))

const KEY = 'ovs.language'
export const isPref = (v: unknown): v is LangPref => v === 'system' || LANGUAGES.some((l) => l.id === v)

/** The language for a choice; on System the first OS language OVS has ("ko-KR" → ko), else English. */
export const resolveLang = (pref: LangPref, systemLangs: readonly string[]): Lang => (pref !== 'system' ? pref : firstOf(systemLangs, LANGUAGES.map((l) => l.id)))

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
