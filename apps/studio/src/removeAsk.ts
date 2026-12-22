// The question before an installed model or add-on is removed, for Settings › Models › Storage and the library: what it
// takes to have it again, which for some is nothing (their code is nowhere else, or OVS took them back).
import type { Messages } from './i18n'

/** What no download brings back: `from` of a row in the storage (crates/ovs-core/src/models/storage.rs, `Origin`). */
export type Origin = 'agent' | 'takenBack' | 'file'

/** The same of a card in the library. */
export const originOf = (card: { source: string; collection?: { withdrawn?: unknown } | null }): Origin | undefined =>
  card.source === 'agent' ? 'agent' : card.collection?.withdrawn ? 'takenBack' : undefined

/** `size`: what it frees, where that is known. */
export function removeAsk({ modelStore, storage }: Messages, name: string, from: Origin | undefined, size?: string): string {
  if (size === undefined) return from === 'takenBack' ? modelStore.removeTakenBackAsk(name) : modelStore.removeAsk(name, from === 'agent')
  const ask = from === 'agent' ? storage.removeAgentAsk : from === 'takenBack' ? storage.removeTakenBackAsk : from === 'file' ? storage.removeFileAsk : storage.removeAsk
  return ask(name, size)
}
