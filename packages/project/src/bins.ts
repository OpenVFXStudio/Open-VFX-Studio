// Folders of the media library, inside the project and not on disk (pro editor stage 6; the Rust twin: bins.rs). They
// are kept beside the assets (`project.bins`), not on them, so a project without folders is written as before.
import { z } from 'zod'
import { BinSchema, IdSchema, type Bin } from './schema.js'

/** One change of the folders, applied in this order: `removed` go (their files are in no folder then), `bins` are made
 *  or renamed, `put` moves files to a folder or, with null, to none. */
export type BinEdit = { removed?: string[]; bins?: { id: string; name: string }[]; put?: { asset: string; bin: string | null }[] }

export const BinEditSchema = z.object({
  removed: z.array(IdSchema).optional(),
  bins: z.array(BinSchema.pick({ id: true, name: true })).optional(),
  put: z.array(z.object({ asset: IdSchema, bin: IdSchema.nullable() })).optional(),
})

/** The folder a file is in, or null. */
export const binOf = (bins: readonly Bin[] | undefined, asset: string): string | null => bins?.find((b) => b.assets.includes(asset))?.id ?? null

/** `bins` after `edit`, folders and their files in the order of their ids so that undo restores them exactly, and the
 *  edit that takes it back (empty when nothing changed). A folder in `put` that is not there is returned as `missing`. */
export function editBins(bins: readonly Bin[], edit: BinEdit): { bins: Bin[]; back: BinEdit } | { missing: string } {
  const names = new Map(bins.map((b) => [b.id, b.name]))
  const at = new Map(bins.flatMap((b) => b.assets.map((a) => [a, b.id] as const)))
  const was = { names: new Map(names), at: new Map(at) }
  for (const id of edit.removed ?? []) {
    names.delete(id)
    for (const [a, b] of at) if (b === id) at.delete(a)
  }
  for (const b of edit.bins ?? []) names.set(b.id, b.name)
  for (const p of edit.put ?? []) {
    if (p.bin === null) at.delete(p.asset)
    else if (!names.has(p.bin)) return { missing: p.bin }
    else at.set(p.asset, p.bin)
  }
  const sorted = (ids: Iterable<string>) => [...ids].sort()
  const next = sorted(names.keys()).map((id) => ({ id, name: names.get(id)!, assets: sorted([...at].filter(([, b]) => b === id).map(([a]) => a)) }))
  const removed = sorted(names.keys()).filter((id) => !was.names.has(id))
  const back = sorted(was.names.keys()).filter((id) => names.get(id) !== was.names.get(id)).map((id) => ({ id, name: was.names.get(id)! }))
  const put = sorted(new Set([...was.at.keys(), ...at.keys()]))
    .filter((a) => was.at.get(a) !== at.get(a))
    .map((asset) => ({ asset, bin: was.at.get(asset) ?? null }))
  return { bins: next, back: { ...(removed.length ? { removed } : {}), ...(back.length ? { bins: back } : {}), ...(put.length ? { put } : {}) } }
}
