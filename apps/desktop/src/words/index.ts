// The shell's words by language. English and Korean stand beside the code that says them (`EN`, `KO` in language.ts,
// closeWords.ts, notify.ts, installerWords.ts); every further language is one file here with all the parts, and one line in
// MORE. The files here import types only: those four read this one while they load.
import type { CloseWords } from '../closeWords.js'
import type { InstallerWords } from '../installerWords.js'
import type { ShellText } from '../language.js'
import type { NoteWords } from '../notify.js'
import { de } from './de.js'
import { es } from './es.js'
import { fr } from './fr.js'
import { ja } from './ja.js'
import { ptBR } from './pt-BR.js'
import { zhHans } from './zh-Hans.js'
import { zhHant } from './zh-Hant.js'

export type AllWords = { dialogs: ShellText; closing: CloseWords; notes: NoteWords; installer: InstallerWords }
/** For the time a new text is there in English and Korean only: a language may leave it out, and shows it in English (as
 *  the studio's do, apps/studio/src/i18n/waiting.ts; both go again together). */
export type ShellWords = { [K in keyof AllWords]: Partial<AllWords[K]> }

/** The same languages as the studio's (apps/studio/src/i18n/prefs.ts); a test compares them. */
const MORE = { ja, 'zh-Hans': zhHans, 'zh-Hant': zhHant, es, 'pt-BR': ptBR, fr, de } satisfies Record<string, ShellWords>

export type Lang = 'en' | 'ko' | keyof typeof MORE
export const LANGS: readonly Lang[] = ['en', 'ko', ...(Object.keys(MORE) as (keyof typeof MORE)[])]
export const isLang = (v: unknown): v is Lang => LANGS.includes(v as Lang)

/** One part in every language; English for a language the shell does not have. */
export function wordsBy<K extends keyof AllWords>(part: K, en: AllWords[K], ko: AllWords[K]): (lang: unknown) => AllWords[K] {
  const more = Object.entries<ShellWords>(MORE).map(([id, w]) => [id, { ...en, ...w[part] }] as const)
  const all = new Map<unknown, AllWords[K]>([['en', en], ['ko', ko], ...more])
  return (lang) => all.get(lang) ?? en
}
