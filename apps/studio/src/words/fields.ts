// A scene that says which of its props a person changes: `fields` in the `ovs-example` line it starts with. The text
// templates (playbooks/scenes/text-*.html) are such scenes; so is any scene an agent gives fields.
import type { Said, SaidBy } from '../cardWords'

export type Field = { name: string; label: string } & (
  | { kind: 'text'; /** Rows shown; more than one takes line breaks. */ lines?: number }
  | { kind: 'number'; min: number; max: number; step?: number; unit?: string }
  | { kind: 'choice'; options: { value: string; label: string }[] }
  | { kind: 'color' | 'toggle' | 'font' | 'place' }
)

export interface SceneCard extends SaidBy {
  title: string
  about?: string
  durationSec?: number
  library?: string
  props: Record<string, unknown>
  fields?: Field[]
}

/** The nine places of a `place` field, as they lie on the picture. */
export const PLACES = ['top-left', 'top-center', 'top-right', 'middle-left', 'middle-center', 'middle-right', 'bottom-left', 'bottom-center', 'bottom-right'] as const
export type Place = (typeof PLACES)[number]

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v)
const num = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v)

/** A field this version knows how to show. */
function isField(f: unknown): f is Field {
  if (!isObj(f) || typeof f.name !== 'string' || !f.name || typeof f.label !== 'string') return false
  if (f.kind === 'number') return num(f.min) && num(f.max) && f.min < f.max && (f.step === undefined || (num(f.step) && f.step > 0))
  if (f.kind === 'choice') return Array.isArray(f.options) && f.options.length > 0 && f.options.every((o) => isObj(o) && typeof o.value === 'string' && typeof o.label === 'string')
  return ['text', 'color', 'toggle', 'font', 'place'].includes(f.kind as string)
}

/** A card with only the fields that can be shown, or null when it is none. */
export function cardOf(v: unknown): SceneCard | null {
  if (!isObj(v) || typeof v.title !== 'string') return null
  const { ko: _, ...rest } = v
  return {
    ...rest,
    title: v.title,
    props: isObj(v.props) ? v.props : {},
    ...(Array.isArray(v.fields) ? { fields: v.fields.filter(isField) } : { fields: undefined }),
    i18n: saidBy(v),
  } as SceneCard
}

const texts = (v: unknown): Record<string, string> => Object.fromEntries(Object.entries(isObj(v) ? v : {}).filter((e): e is [string, string] => typeof e[1] === 'string'))

/** The card's words by language. Korean may also stand in the older places: `ko` of the card, of a field and of a choice. */
function saidBy(v: Record<string, unknown>): Record<string, Said> {
  const out: Record<string, Said> = {}
  const put = (tag: string, w: unknown) => {
    if (!isObj(w)) return
    const options = Object.fromEntries(Object.entries(isObj(w.options) ? w.options : {}).map(([k, o]) => [k, texts(o)]))
    out[tag] = { ...(typeof w.title === 'string' ? { title: w.title } : {}), labels: texts(w.labels), options, ...(isObj(w.props) ? { props: w.props } : {}) }
  }
  const fields = (Array.isArray(v.fields) ? v.fields : []).filter(isObj)
  const older = fields.flatMap((f) => (typeof f.name === 'string' && typeof f.ko === 'string' ? [[f.name, f.ko]] : []))
  const choices = fields.flatMap((f) => (typeof f.name === 'string' && Array.isArray(f.options) ? [[f.name, Object.fromEntries(f.options.filter(isObj).map((o) => [o.value, o.ko]))]] : []))
  put('ko', { ...(isObj(v.ko) ? v.ko : {}), labels: Object.fromEntries(older), options: Object.fromEntries(choices) })
  for (const [tag, w] of Object.entries(isObj(v.i18n) ? v.i18n : {})) put(tag, w)
  return out
}

/** What the first line of a scene file says of it. */
export function headerOf(source: string): SceneCard | null {
  const line = source.slice(0, source.indexOf('\n') < 0 ? undefined : source.indexOf('\n'))
  const at = line.indexOf('ovs-example:')
  if (at < 0) return null
  try {
    return cardOf(JSON.parse(line.slice(at + 12).trim().replace(/-->$/, '')))
  } catch {
    return null
  }
}
