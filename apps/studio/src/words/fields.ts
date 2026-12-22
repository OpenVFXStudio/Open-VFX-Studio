// A scene that says which of its props a person changes: `fields` in the `ovs-example` line it starts with. The text
// templates (playbooks/scenes/text-*.html) are such scenes; so is any scene an agent gives fields.
export type Field = { name: string; label: string; ko?: string } & (
  | { kind: 'text'; /** Rows shown; more than one takes line breaks. */ lines?: number }
  | { kind: 'number'; min: number; max: number; step?: number; unit?: string }
  | { kind: 'choice'; options: { value: string; label: string; ko?: string }[] }
  | { kind: 'color' | 'toggle' | 'font' | 'place' }
)

export interface SceneCard {
  title: string
  about?: string
  durationSec?: number
  library?: string
  props: Record<string, unknown>
  fields?: Field[]
  ko?: { title?: string; props?: Record<string, unknown> }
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
  const { ko } = v
  return {
    ...v,
    title: v.title,
    props: isObj(v.props) ? v.props : {},
    ...(Array.isArray(v.fields) ? { fields: v.fields.filter(isField) } : { fields: undefined }),
    ko: isObj(ko) ? { ...(typeof ko.title === 'string' ? { title: ko.title } : {}), ...(isObj(ko.props) ? { props: ko.props } : {}) } : undefined,
  } as SceneCard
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

export const named = (f: { label: string; ko?: string }, lang: string): string => (lang === 'ko' && f.ko) || f.label
