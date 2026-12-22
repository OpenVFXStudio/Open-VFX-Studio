// What the German texts are built with: numbers, plurals, and the agent in its four cases.
import { formatsOf } from '../intl'

export const f = formatsOf('de')

/** "1 Clip", "2 Clips", "1.200 Clips". */
export const n = (count: number, one: string, many: string): string => `${f.num(count)} ${f.count(count, { one, other: many })}`

/** What stands for an agent that did not say its name (`chat.agent`, `chat.theAgentLower`); a name is never declined. */
const NAMELESS = ['Agent', 'der Agent']
const agent = (nameless: string) => (who: string): string => (NAMELESS.includes(who) ? nameless : who)
/** At the start of a sentence: "Claude Code", "Der Agent". */
export const Der = agent('Der Agent')
export const der = agent('der Agent')
export const dem = agent('dem Agenten')
export const den = agent('den Agenten')
/** "von Claude Code", "vom Agenten". */
export const von = (who: string): string => (NAMELESS.includes(who) ? 'vom Agenten' : `von ${who}`)
/** "bei Claude Code", "beim Agenten". */
export const Bei = (who: string): string => (NAMELESS.includes(who) ? 'Beim Agenten' : `Bei ${who}`)
