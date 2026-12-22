// The shell's words by language. English and Korean stand beside the code that says them (`EN`, `KO` in language.ts,
// closeWords.ts, notify.ts, installerWords.ts); every further language is one file here with all the parts, and one line in
// MORE. The files here import types only: those four read this one while they load.
import type { CloseWords } from '../closeWords.js'
import type { InstallerWords } from '../installerWords.js'
import type { ShellText } from '../language.js'
import type { NoteWords } from '../notify.js'

export type ShellWords = { dialogs: ShellText; closing: CloseWords; notes: NoteWords; installer: InstallerWords }

/** The same languages as the studio's (apps/studio/src/i18n/prefs.ts); a test compares them. */
const MORE = {} satisfies Record<string, ShellWords>

export type Lang = 'en' | 'ko' | keyof typeof MORE
export const LANGS: readonly Lang[] = ['en', 'ko', ...(Object.keys(MORE) as (keyof typeof MORE)[])]
export const isLang = (v: unknown): v is Lang => LANGS.includes(v as Lang)

/** One part in every language; English for a language the shell does not have. */
export function wordsBy<K extends keyof ShellWords>(part: K, en: ShellWords[K], ko: ShellWords[K]): (lang: unknown) => ShellWords[K] {
  const more = Object.entries<ShellWords>(MORE).map(([id, w]) => [id, w[part]] as const)
  const all = new Map<unknown, ShellWords[K]>([['en', en], ['ko', ko], ...more])
  return (lang) => all.get(lang) ?? en
}
