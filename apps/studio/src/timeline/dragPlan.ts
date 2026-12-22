// What a drag on the timeline would do now: its ops, where each clip would land (the ghosts) and where an edge caught.
// Pure. It is worked out on every pointer move (1-3 ms on 900 items); the ops are applied only at the drop.
import { itemEnd, moveItems, reorderItem, slipItems, snap, trimItems, type Item, type Op, type Plan, type Sequence, type Stop, type Track } from '@ovs/project'
import { acrossPlan } from './edits'
import { canDropOn } from './interactions'
import type { Row } from './rows'

export type DragMode = 'move' | 'trim' | 'slip'
export interface DragOf {
  mode: DragMode
  /** The clip that is held, on its track (an index in `tracks`). */
  item: Item
  track: number
  /** A trim's edge. */
  edge?: 'start' | 'end'
  /** What the edit takes, the held clip among them (edits.ts `editIds`). */
  ids: readonly string[]
  /** The held clip alone, or it and its partners: nothing else is chosen. */
  alone: boolean
}
export interface DragTo {
  /** How far the pointer has gone, in frames (not whole), and the frame under it. */
  frames: number
  pointer: number
  /** The track under the pointer (an index). */
  track: number
  /** Where edges catch, and from how many frames away (0: they do not). */
  points: readonly number[]
  within: number
  /** Trims take what follows along. */
  ripple: boolean
  /** The magnet: a clip among others on its track changes places with them. */
  magnet: boolean
  linking: boolean
  sourceFrames(asset: string): number | undefined
}
/** A clip where it would land. `base`: where its own first frame would be, trimmed or not, so its pictures stay with it.
 *  `track`: the id of its track; `fresh` when that track would be made. */
export type Ghost = { item: Item; track: string; start: number; end: number; base: number; held: boolean; fresh?: Track['kind'] }
export interface DragResult {
  ops: Op[]
  stopped?: Stop
  ghosts: Ghost[]
  /** The frame an edge caught at. */
  caught: number | null
  /** How far the held clip (its edge, or what it shows) really goes, in frames. */
  by: number
  /** Items as they would be with a slip: they stay where they are and show other frames. */
  shown?: ReadonlyMap<string, Item>
}

const speedOf = (item: Item): number => (item.type === 'clip' && typeof item.speed === 'number' ? item.speed : 1)

/** Whether another clip of the track begins or ends where this one does: it is part of a run, not on its own. */
export const joined = (track: Track, item: Item): boolean => track.items.some((i) => i.id !== item.id && (itemEnd(i) === item.start || i.start === itemEnd(item)))

export function planDragTo(seq: Sequence, d: DragOf, to: DragTo): DragResult {
  const { item } = d
  const plan: Snapped = d.mode === 'move' ? movePlan(seq, d, to) : d.mode === 'trim' ? trimPlan(seq, d, to) : slipPlan(seq, d, to)
  const ghosts = d.mode === 'slip' ? [] : ghostsOf(seq, plan.ops, new Set(d.ids))
  const mine = ghosts.find((g) => g.item.id === item.id)
  // The line shows only where something really landed on it (a trim that stopped short did not).
  const caught = plan.at !== undefined && ghosts.some((g) => g.held && (g.start === plan.at || g.end === plan.at || (d.mode === 'trim' && to.ripple))) ? plan.at : null
  const by = d.mode === 'slip' ? slippedBy(plan.ops, item) : d.mode === 'trim' ? trimmedBy(plan.ops, item, d.edge!) : mine ? mine.start - item.start : 0
  return { ops: plan.ops, ...(plan.stopped ? { stopped: plan.stopped } : {}), ghosts, caught, by, ...(d.mode === 'slip' ? { shown: slippedItems(seq, plan.ops) } : {}) }
}

type Snapped = Plan & { at?: number }

/** `delta` with the nearest catch of `edges` (at their places before the drag) added. */
function snapped(to: DragTo, edges: readonly number[], delta: number): { delta: number; at?: number } {
  const hit = to.within > 0 ? snap(to.points, edges.map((e) => e + delta), to.within) : null
  return hit ? { delta: delta + hit.delta, at: hit.at } : { delta }
}

function movePlan(seq: Sequence, d: DragOf, to: DragTo): Snapped {
  const { item } = d
  const from = seq.tracks[d.track]!
  const target = seq.tracks[to.track] ?? from
  const want = new Set(d.ids)
  let [first, last] = [item.start, itemEnd(item)]
  for (const t of seq.tracks) for (const i of t.items) if (want.has(i.id)) [first, last] = [Math.min(first, i.start), Math.max(last, itemEnd(i))]
  if (to.magnet && d.alone && target === from && from.kind === 'video' && joined(from, item)) return reorderItem(seq, item.id, to.pointer, { linked: to.linking })
  const s = snapped(to, [item.start, itemEnd(item), first, last], Math.round(to.frames))
  const at = s.at !== undefined ? { at: s.at } : {}
  if (target.kind !== from.kind) {
    // Only a clip by itself changes its kind of track; more of them stay on theirs.
    if (d.ids.length === 1 && canDropOn(item, target.kind)) return { ...acrossPlan(seq, item, item.start + s.delta, to.track), ...at }
    return { ...moveItems(seq, d.ids, { delta: s.delta, trackDelta: 0 }), ...at }
  }
  const order = seq.tracks.flatMap((t, i) => (t.kind === from.kind ? [i] : []))
  return { ...moveItems(seq, d.ids, { delta: s.delta, trackDelta: order.indexOf(to.track) - order.indexOf(d.track), kind: from.kind }), ...at }
}

function trimPlan(seq: Sequence, d: DragOf, to: DragTo): Snapped {
  const edge = d.edge ?? 'end'
  const s = snapped(to, [edge === 'start' ? d.item.start : itemEnd(d.item)], Math.round(to.frames))
  return { ...trimItems(seq, d.ids, edge, s.delta, { ripple: to.ripple, sourceFrames: to.sourceFrames }), ...(s.at !== undefined ? { at: s.at } : {}) }
}

/** The picture goes with the hand: to the right shows what came earlier. */
function slipPlan(seq: Sequence, d: DragOf, to: DragTo): Plan {
  return slipItems(seq, d.ids, -Math.round(to.frames * speedOf(d.item)), { sourceFrames: to.sourceFrames })
}

/** Where the ops leave each item they move or trim, and the tracks they make. */
export function ghostsOf(seq: Sequence, ops: readonly Op[], held: ReadonlySet<string>): Ghost[] {
  const items = new Map<string, { item: Item; track: string }>()
  for (const t of seq.tracks) for (const item of t.items) items.set(item.id, { item, track: t.id })
  const fresh = new Map<string, Track['kind']>()
  const out = new Map<string, Ghost>()
  const of = (id: string): Ghost | undefined => {
    const have = out.get(id)
    if (have) return have
    const from = items.get(id)
    if (!from) return undefined
    const g: Ghost = { item: from.item, track: from.track, start: from.item.start, end: itemEnd(from.item), base: from.item.start, held: held.has(id) }
    out.set(id, g)
    return g
  }
  for (const op of ops) {
    if (op.op === 'addTrack' && op.id) fresh.set(op.id, op.kind)
    const g = op.op === 'moveItem' || op.op === 'trimItem' ? of(op.item) : undefined
    if (!g) continue
    if (op.op === 'moveItem') {
      const by = op.start - g.start
      g.start += by
      g.end += by
      g.base += by
      if (op.track) g.track = op.track
    } else if (op.op === 'trimItem') g[op.edge] = op.to
  }
  for (const g of out.values()) {
    const kind = fresh.get(g.track)
    if (kind) g.fresh = kind
  }
  return [...out.values()]
}

function trimmedBy(ops: readonly Op[], item: Item, edge: 'start' | 'end'): number {
  // A ripple may move the clip before or after it is trimmed: the trim is what its length lost or gained.
  let [start, end] = [item.start, itemEnd(item)]
  for (const op of ops) {
    if ((op.op !== 'moveItem' && op.op !== 'trimItem') || op.item !== item.id) continue
    if (op.op === 'moveItem') [start, end] = [op.start, op.start + end - start]
    else if (op.edge === 'start') start = op.to
    else end = op.to
  }
  const grown = end - start - (itemEnd(item) - item.start)
  return edge === 'end' ? grown : -grown + 0
}

function slippedItems(seq: Sequence, ops: readonly Op[]): Map<string, Item> {
  const patches = new Map(ops.flatMap((op) => (op.op === 'setItem' ? [[op.item, op.patch as Record<string, unknown>] as const] : [])))
  const out = new Map<string, Item>()
  for (const t of seq.tracks)
    for (const item of t.items) {
      const patch = patches.get(item.id)
      if (!patch) continue
      const next = { ...item, ...patch } as Record<string, unknown>
      for (const k of Object.keys(patch)) if (patch[k] === null) delete next[k]
      out.set(item.id, next as unknown as Item)
    }
  return out
}

function slippedBy(ops: readonly Op[], item: Item): number {
  for (const op of ops) {
    if (op.op !== 'setItem' || op.item !== item.id) continue
    const patch = op.patch as { in?: number; speedFrom?: number }
    if (item.type === 'scene') return (patch.in ?? 0) - (item.in ?? 0)
    if (item.type === 'clip') return patch.speedFrom !== undefined && item.speedFrom !== undefined ? patch.speedFrom - item.speedFrom : (patch.in ?? item.in) - item.in
  }
  return 0
}

/** The track a drag from track `from` is over at `y` (from the rows' top): the one whose row it is on when the item may
 *  live there, else the nearest of the item's own kind of track. A folded group's tracks have no row of their own. */
export function trackUnder(rows: readonly Row[], tracks: readonly Track[], item: Item, from: number, y: number): number {
  const kind = tracks[from]!.kind
  let best = from
  let far = Infinity
  for (const r of rows) {
    if (r.kind !== 'track') continue
    const t = tracks[r.track]!
    const off = y < r.top ? r.top - y : y >= r.top + r.height ? y - r.top - r.height + 1 : 0
    if (off === 0 && canDropOn(item, t.kind)) return r.track
    if (t.kind === kind && off < far) [best, far] = [r.track, off]
  }
  return best
}
