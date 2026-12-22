// How Spanish counts, and how it says the names it is given.
import { formatsOf } from '../intl'

export const f = formatsOf('es')

/** "1 pista", "3 pistas"; from a million on Spanish says "1.000.000 de pistas". */
export const q = (n: number, one: string, other: string): string => `${f.num(n, 0)} ${f.count(n, { one, many: `de ${other}`, other })}`

/** What an agent with no name of its own is called (`chat.theAgentLower`): a capital at the start of a sentence, "a" + "el" is "al". */
export const AGENT = 'el agente'
export const El = (who: string): string => (who === AGENT ? 'El agente' : who)
export const al = (who: string): string => (who === AGENT ? 'al agente' : `a ${who}`)

/** A joint of the pose with its article: "la nariz", "el hombro derecho". */
export const joint = (name: string): string => `${/^(nariz|muñeca|cadera|rodilla|oreja)/i.test(name) ? 'la' : 'el'} ${name.toLowerCase()}`

/** The size of a file; nothing when it is not known. */
export const bytes = (n: number): string => (n >= 1e9 ? f.gb(n / 1e9) : n >= 1e6 ? f.mb(Math.round(n / 1e6)) : n > 0 ? '< 1 MB' : '')
