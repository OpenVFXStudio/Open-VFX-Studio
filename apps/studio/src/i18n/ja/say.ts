// What the Japanese texts share: numbers and lists, and the space beside a name put into a sentence.
import { formatsOf } from '../intl'

export const f = formatsOf('ja')

/** A name that begins a sentence: a space after it when it ends in a Latin letter or sign ("Claude Code が", "エージェントが"). */
export const lead = (name: string): string => (/[!-~]$/.test(name) ? `${name} ` : name)
/** A name inside a sentence: the same on both sides. */
export const mid = (name: string): string => (/^[!-~]/.test(name) ? ` ${lead(name)}` : lead(name))
/** At most so many names, then how many more. */
export const some = (names: string[], most: number): string => (names.length > most ? `${f.list(names.slice(0, most))} ほか${names.length - most}件` : f.list(names))
