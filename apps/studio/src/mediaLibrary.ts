// The media library's list (pro editor stage 6): what it shows and in which order, what is chosen, and what can be done
// with it: folders, taking files out of the project, and finding files that moved. The list itself: panels/MediaList.tsx.
import { create } from 'zustand'
import { newId, type Asset, type Bin, type Op } from '@ovs/project'
import { api } from './api'
import { hasPickers, pick } from './desktop'
import { plainError } from './errors'
import { t } from './i18n'
import { formats } from './i18n/format'
import { readKept, writeKept } from './kept'
import { assetName, displayName } from './media'
import { HUMAN, useStudio } from './store'
import { showAllMedia } from './workspace/find'
import { openLibrary } from './workspace/state'

export const SORTS = ['added', 'name', 'kind', 'length'] as const
export type Sort = (typeof SORTS)[number]
export const SHOWS = ['all', 'unused', 'missing'] as const
export type Show = (typeof SHOWS)[number]
export type Look = 'tiles' | 'list'
/** What the core said of the files: how often each is used, and which are not on the disk. */
export type Checked = { used: Record<string, number>; missing: string[] }
export type Difference = { code: 'length'; was: number; now: number } | { code: 'short'; clips: number } | { code: 'size'; was: [number, number]; now: [number, number] } | { code: 'sound'; was: boolean; now: boolean }
export type Found = { asset: string; name: string; path: string; differs: Difference[] }
/** Finding a file: `ask`: its place is to be typed (no system dialog here); `found`: what the core made of the place. */
export type Relink = { asset: string; name: string; missing: boolean } & ({ ask: true } | { path: string; found: Found; others: Found[] })

type Library = {
  sort: Sort
  desc: boolean
  show: Show
  /** Tiles, or lines for a long project. */
  look: Look
  /** The folder the tiles show, by its id. */
  inside: string | null
  /** Folders that are closed in the list, by their id. */
  shut: string[]
  chosen: string[]
  /** The row the keys act on, and where a Shift choice starts: an asset's or a folder's id. */
  cursor: string | null
  anchor: string | null
  /** The folder whose name is being typed. */
  naming: string | null
  checked: Checked | null
  relink: Relink | null
}

const KEPT = 'ovs.media.list'
function kept(): Pick<Library, 'sort' | 'desc' | 'look'> {
  const [sort, desc, look] = (readKept(KEPT) ?? '').split(' ')
  return { sort: SORTS.find((s) => s === sort) ?? 'added', desc: desc === 'desc', look: look === 'list' ? 'list' : 'tiles' }
}
const EMPTY = { show: 'all' as Show, inside: null, shut: [] as string[], chosen: [] as string[], cursor: null, anchor: null, naming: null, checked: null, relink: null }

export const useLibrary = create<Library>(() => ({ ...EMPTY, ...kept() }))

/** Another project: nothing of the last one's stays but the order and the look. */
useStudio.subscribe((s, was) => {
  if (s.dir === was.dir) return
  useLibrary.setState(EMPTY)
  showAllMedia()
})

function keep(next: Partial<Pick<Library, 'sort' | 'desc' | 'look'>>): void {
  useLibrary.setState(next)
  const { sort, desc, look } = useLibrary.getState()
  writeKept(KEPT, `${sort} ${desc ? 'desc' : 'asc'} ${look}`)
}
export const lookAs = (look: Look): void => keep({ look })

/** Opens a folder in the tiles, or (null) goes back up, to the folder that was open. */
export function goInto(id: string | null): void {
  useLibrary.setState({ inside: id, chosen: [], anchor: null, cursor: id === null ? useLibrary.getState().inside : null })
}

/** Sorts by `sort`, or turns the order round when it is the one in use. */
export function sortBy(sort: Sort): void {
  const st = useLibrary.getState()
  keep({ sort, desc: st.sort === sort ? !st.desc : false })
}

/** One line of the list. `inside`: a file shown in its open folder. */
export type Row = { id: string; h: number } & ({ bin: Bin; open: boolean } | { asset: Asset; inside: boolean })
export const ROW_H = 48
export const BIN_H = 32

const KIND_ORDER = { video: 0, image: 1, audio: 2 } as Record<string, number>
const byName = (a: string, b: string): number => formats().compare(a, b)
export const binsByName = (bins: readonly Bin[]): Bin[] => [...bins].sort((a, b) => byName(a.name, b.name))

export function sorted(assets: readonly Asset[], sort: Sort, desc: boolean): Asset[] {
  const list = [...assets]
  if (sort !== 'added') {
    const names = new Map(list.map((a) => [a.id, displayName(a)]))
    const name = (a: Asset, b: Asset) => byName(names.get(a.id)!, names.get(b.id)!)
    const length = (a: Asset) => (a.kind === 'image' ? 0 : a.durationFrames)
    const kind = (a: Asset) => KIND_ORDER[a.kind] ?? 3
    list.sort((a, b) => (sort === 'kind' ? kind(a) - kind(b) : sort === 'length' ? length(a) - length(b) : 0) || name(a, b))
  }
  return desc ? list.reverse() : list
}

/** Whether `show` keeps the file. Until the core has answered, nothing counts as unused. */
export function shows(a: Asset, show: Show, checked: Checked | null): boolean {
  if (show === 'missing') return a.missing === true
  return show === 'all' || (checked !== null && !checked.used[a.id])
}

/** The lines: folders (by name) with the files of the open ones, then the files in none. `flat` (a search, or only
 *  the unused or missing ones): just the files, whatever folder they are in. */
export function rowsOf(assets: readonly Asset[], bins: readonly Bin[], view: Pick<Library, 'sort' | 'desc' | 'shut'>, flat: boolean): Row[] {
  const list = sorted(assets, view.sort, view.desc)
  const line = (asset: Asset, inside: boolean): Row => ({ id: asset.id, h: ROW_H, asset, inside })
  if (flat) return list.map((a) => line(a, false))
  const at = new Map(bins.flatMap((b) => b.assets.map((a) => [a, b.id] as const)))
  const out: Row[] = []
  for (const bin of binsByName(bins)) {
    const open = !view.shut.includes(bin.id)
    out.push({ id: bin.id, h: BIN_H, bin, open })
    if (open) out.push(...list.filter((a) => at.get(a.id) === bin.id).map((a) => line(a, true)))
  }
  return [...out, ...list.filter((a) => !at.has(a.id)).map((a) => line(a, false))]
}

/** The tiles: the folders (by name) and the files in none, or the files of the folder that is open. `flat` as above. */
export function tilesOf(assets: readonly Asset[], bins: readonly Bin[], view: Pick<Library, 'sort' | 'desc' | 'inside'>, flat: boolean): Row[] {
  const open = flat ? undefined : bins.find((b) => b.id === view.inside)
  if (open) return rowsOf(assets.filter((a) => open.assets.includes(a.id)), [], { ...view, shut: [] }, true)
  return rowsOf(assets, bins, { ...view, shut: bins.map((b) => b.id) }, flat)
}

export type Box = { top: number; left: number; width: number; height: number }
const TILE_MIN = 120
const TILE_GAP = 8
const TILE_BELOW = 10
/** The name under the picture, with the gap above it. */
const TILE_NAME = 22

/** Where each line or tile stands in a list `width` wide. */
export function placed(rows: readonly Row[], look: Look, width: number): { boxes: Box[]; cols: number; total: number } {
  if (look === 'list') {
    let top = 0
    const boxes = rows.map((r) => ({ top: (top += r.h) - r.h, left: 0, width, height: r.h }))
    return { boxes, cols: 1, total: top }
  }
  const cols = Math.max(1, Math.floor((width + TILE_GAP) / (TILE_MIN + TILE_GAP)))
  const w = (width - TILE_GAP * (cols - 1)) / cols
  const height = Math.round((w * 9) / 16) + TILE_NAME
  const boxes = rows.map((_, i) => ({ top: Math.floor(i / cols) * (height + TILE_BELOW), left: (i % cols) * (w + TILE_GAP), width: w, height }))
  const end = boxes.at(-1)
  return { boxes, cols, total: end ? end.top + end.height : 0 }
}

/** Which of them are in sight (`top` to `top + height`, and `more` px each way). */
export function inSight(boxes: readonly Box[], top: number, height: number, more = 288): { first: number; last: number } {
  let first = boxes.length
  let last = -1
  boxes.forEach((b, i) => {
    if (b.top + b.height <= top - more || b.top >= top + height + more) return
    first = Math.min(first, i)
    last = i
  })
  return { first, last }
}

/** What is chosen after a click (or a key) on `id` among `ids` (the files shown, in order). */
export function choose(ids: readonly string[], id: string, how: { toggle?: boolean; range?: boolean }): void {
  const st = useLibrary.getState()
  const from = st.anchor === null ? -1 : ids.indexOf(st.anchor)
  if (how.range && from >= 0) {
    const to = ids.indexOf(id)
    const span = ids.slice(Math.min(from, to), Math.max(from, to) + 1)
    return useLibrary.setState({ chosen: how.toggle ? [...new Set([...st.chosen, ...span])] : span, cursor: id })
  }
  const chosen = !how.toggle ? [id] : st.chosen.includes(id) ? st.chosen.filter((x) => x !== id) : [...st.chosen, id]
  useLibrary.setState({ chosen, cursor: id, anchor: id })
}

export const inBin = (bins: readonly Bin[] | undefined, id: string): string | null => bins?.find((b) => b.assets.includes(id))?.id ?? null

/** The ops behind the folder commands (test/public-ops.test.ts applies each). */
export const folderOps = {
  put: (assets: readonly string[], bin: string | null): Op[] => [{ op: 'editBins', put: assets.map((asset) => ({ asset, bin })) }],
  make: (id: string, name: string, assets: readonly string[]): Op[] => [{ op: 'editBins', bins: [{ id, name }], ...(assets.length ? { put: assets.map((asset) => ({ asset, bin: id })) } : {}) }],
  rename: (id: string, name: string): Op[] => [{ op: 'editBins', bins: [{ id, name }] }],
  remove: (id: string): Op[] => [{ op: 'editBins', removed: [id] }],
}
/** Shows files in Media, chosen, in the folder they are in: a search, or what is open there, gives way. */
export function showInMedia(assets: readonly string[]): void {
  const first = assets[0]
  if (!first) return
  const bin = inBin(useStudio.getState().project?.bins, first)
  showAllMedia()
  useStudio.setState({ recipeView: null })
  useLibrary.setState((s) => ({ show: 'all', inside: bin, shut: s.shut.filter((x) => x !== bin), chosen: [...assets], cursor: first, anchor: first }))
  openLibrary('media')
}
const edit = (ops: Op[]): void => void useStudio.getState().applyLocal(ops)

/** Puts files into a folder, or (null) out of the ones they are in. */
export function putIn(assets: readonly string[], bin: string | null): void {
  const bins = useStudio.getState().project?.bins
  const moved = assets.filter((a) => inBin(bins, a) !== bin)
  if (moved.length) edit(folderOps.put(moved, bin))
}

/** A new folder with `assets` in it, its name ready to be typed over. */
export function newFolder(assets: readonly string[]): void {
  const taken = new Set(useStudio.getState().project?.bins?.map((b) => b.name))
  const base = t().media.newFolderName
  let name = base
  for (let n = 2; taken.has(name); n++) name = `${base} ${n}`
  const id = newId('b')
  edit(folderOps.make(id, name, assets))
  useLibrary.setState({ naming: id, show: 'all', inside: null, cursor: id })
}

export function renameFolder(bin: Bin, name: string): void {
  const next = name.trim().slice(0, 60)
  if (next && next !== bin.name) edit(folderOps.rename(bin.id, next))
}
export const removeFolder = (id: string): void => edit(folderOps.remove(id))

const say = (err: unknown) => useStudio.getState().showToast(plainError(err, t()))

/** Looks at the disk and the timeline again (which files are missing, which are used). Quiet when it fails. */
export async function checkMedia(): Promise<void> {
  const dir = useStudio.getState().dir
  try {
    const r = await api.post<Checked>('/api/media/check', {})
    if (r && Array.isArray(r.missing) && r.used && useStudio.getState().dir === dir) useLibrary.setState({ checked: r })
  } catch {
    /* an older core, or no project any more: the filters show what is known */
  }
}

/** Takes files out of the project (undo puts them back); the files on the disk stay. `rows`: the lines as they stand,
 *  of which the one after them is the next the keys act on. */
export async function removeMedia(assets: readonly string[], rows: readonly Row[] = []): Promise<void> {
  if (!assets.length) return
  const gone = (r: Row) => assets.includes(r.id)
  const last = rows.length - 1 - [...rows].reverse().findIndex(gone)
  const next = rows.slice(last + 1).find((r) => !gone(r)) ?? rows.slice(0, last).reverse().find((r) => !gone(r))
  try {
    const r = await api.post<{ removed: string[] }>('/api/media/remove', { assets, actor: HUMAN })
    useLibrary.setState({ chosen: [], cursor: next?.id ?? null, anchor: null })
    useStudio.getState().showToast(t().media.removed(r.removed.length))
  } catch (err) {
    say(err)
  }
}

/** Asks where the file is now, and shows what the core makes of that place. */
export async function startRelink(asset: Asset): Promise<void> {
  const it = { asset: asset.id, name: assetName(asset), missing: asset.missing === true }
  if (!hasPickers()) return useLibrary.setState({ relink: { ...it, ask: true } })
  const [path] = await pick({ kind: 'findMedia', name: it.name, lang: useStudio.getState().lang })
  if (path) await lookAt(it, path)
}

/** Nothing to say (the same length and size, no others found with it): it is put in place at once. */
export async function lookAt(it: { asset: string; name: string; missing: boolean }, path: string): Promise<void> {
  try {
    const r = await api.post<{ found: Found; others: Found[] }>('/api/media/relink', { asset: it.asset, path, actor: HUMAN })
    if (!r.found.differs.length && !r.others.length) return await applyRelink(it.asset, path, false)
    useLibrary.setState({ relink: { asset: it.asset, name: it.name, missing: it.missing, path, found: r.found, others: r.others } })
  } catch (err) {
    say(err)
  }
}

export async function applyRelink(asset: string, path: string, others: boolean): Promise<void> {
  try {
    const r = await api.post<{ found: Found; others: Found[] }>('/api/media/relink', { asset, path, apply: true, others, actor: HUMAN })
    useLibrary.setState({ relink: null })
    useStudio.getState().showToast(t().media.found(1 + r.others.length))
  } catch (err) {
    say(err)
  }
}
