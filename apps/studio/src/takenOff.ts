import type { Messages } from './i18n'

/** What a test of a model that worked says as it ends. */
export const testWorked = (j: { kind: string; subject?: string }, m: Messages): string | null => (j.kind === 'try-model' ? m.collection.works(j.subject ?? '') : null)

/** What a new file (Remove object, Upscale) could not keep of its clip, in one line; else `null`. */
export function takenOff(result: unknown, m: Messages): string | null {
  const gone = (result as { takenOff?: unknown } | null)?.takenOff
  const names: Record<string, string> = { noise: m.pasted.exchange.taken.noise, smooth: m.properties.smooth.title }
  const said = Array.isArray(gone) ? gone.flatMap((k) => names[String(k)] ?? []) : []
  return said.length ? m.pasted.exchange.takenOff(said) : null
}
