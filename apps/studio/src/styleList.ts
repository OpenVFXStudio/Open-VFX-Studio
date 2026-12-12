// The styles as `GET /api/styles` lists them, read field by field, and what an agent's `styles` event says (the toast
// names the style the event names). Pure, with no store, so the store and styles.ts both use it.

/** A style's newest version as listed: `look` the file of its first look picture. */
export type StyleEntry = { id: string; name: string; version: number; description?: string; look?: string; change?: string; at?: string }
/** This project's style (`deleted`: the user deleted it since; `name` is then its last name). */
export type StylePin = { id: string; name: string; version: number; updateAvailable: boolean; deleted: boolean }
export type StyleList = { styles: StyleEntry[]; pin: StylePin | null }

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)
const text = (v: unknown): string | undefined => (typeof v === 'string' && v ? v : undefined)

function readEntry(v: unknown): StyleEntry[] {
  if (!isObj(v) || typeof v.id !== 'string' || typeof v.name !== 'string' || typeof v.version !== 'number') return []
  const [description, look, change, at] = [text(v.description), text(v.look), text(v.change), text(v.at)]
  return [
    {
      id: v.id,
      name: v.name,
      version: v.version,
      ...(description ? { description } : {}),
      ...(look ? { look } : {}),
      ...(change ? { change } : {}),
      ...(at ? { at } : {}),
    },
  ]
}

/** The list, every field checked: a malformed style is left out, never breaks the view. */
export function readStyleList(v: unknown): StyleList {
  const o = isObj(v) ? v : {}
  const p = o.pin
  const pin =
    isObj(p) && typeof p.id === 'string' && typeof p.version === 'number'
      ? { id: p.id, name: typeof p.name === 'string' ? p.name : p.id, version: p.version, updateAvailable: p.updateAvailable === true, deleted: p.deleted === true }
      : null
  return { styles: (Array.isArray(o.styles) ? o.styles : []).flatMap(readEntry), pin }
}

/** How a `styles` event's style changed (the core's `what`). */
export type StyleWhat = 'created' | 'edited' | 'copied' | 'renamed' | 'removed' | 'imported'

/** What an agent's `styles` event says, for its toast: the style comes from the event's id (never from comparing two
 *  lists, which mixes up changes that land close together), its name, version and change from the list read after it.
 *  No id (an older core) or a style not in that list: `some`, the general line. */
export type StyleNews =
  | { kind: 'edited'; id: string; name: string; version: number; change?: string }
  | { kind: 'made' | 'imported' | 'renamed' | 'changed'; id: string; name: string }
  | { kind: 'removed' }
  | { kind: 'some' }

export function styleNews(style: string | undefined, what: StyleWhat | undefined, list: StyleList | null): StyleNews {
  if (what === 'removed') return { kind: 'removed' }
  const s = style ? list?.styles.find((x) => x.id === style) : undefined
  if (!s) return { kind: 'some' }
  const named = { id: s.id, name: s.name }
  switch (what) {
    case 'edited':
      return { kind: 'edited', ...named, version: s.version, ...(s.change ? { change: s.change } : {}) }
    case 'created':
    case 'copied':
      return { kind: 'made', ...named }
    case 'imported':
      return { kind: 'imported', ...named }
    case 'renamed':
      return { kind: 'renamed', ...named }
    default:
      return { kind: 'changed', ...named }
  }
}
