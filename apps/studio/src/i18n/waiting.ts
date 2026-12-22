// For the time a new text is there in English and Korean only: the other languages may leave it out, and show it in
// English. Which ones wait is listed in made-from/waiting.json (test/made-from.test.ts holds the list to what is true).
// When all of them are translated, this file and its list go again: every language is a whole `Messages` then.
import { en, type Messages as All } from './en'

export type { WhyParams } from './en'

/** `T` with any of its texts left out. */
export type Partly<T> = T extends string ? T : T extends (...a: never[]) => unknown ? T : { [K in keyof T]?: Partly<T[K]> }
export type Messages = Partly<All>

/** `words` with the English of what it leaves out. */
export function filled(words: Messages): All {
  const fill = (from: unknown, has: unknown): unknown => {
    if (has === undefined) return from
    if (typeof from !== 'object' || from === null) return has
    const out: Record<string, unknown> = { ...(has as object) }
    for (const [k, v] of Object.entries(from)) out[k] = fill(v, (has as Record<string, unknown>)[k])
    return out
  }
  return fill(en, words) as All
}
