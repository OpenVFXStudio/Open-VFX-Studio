// The key diamonds on a chosen clip in the timeline, taken by the pointer: all keys at one frame go together, as one
// edit. (usePointer.ts asks here what is under the pointer and what the drag would leave; draw.ts draws it.)
import { itemEnd, type Item } from '@ovs/project'
import { keyMarks } from '../timeline/draw'
import { frameAt, type View } from '../timeline/hitTest'
import { keysOf, moveKeys, type Picked, type Planned } from './plan'
import { linesNow, type Found } from './state'
import type { Line } from './values'

/** How near the pointer takes a diamond, and how near a dragged one catches something. */
const REACH_PX = 5
const SNAP_PX = 8

export interface KeysInHand {
  item: string
  /** The frame they were taken at. */
  t: number
}
/** The diamond of `item` at a place; `bottom`: the lower edge of its row. */
export function keyUnder(view: View, item: Item, bottom: number, x: number, y: number): KeysInHand | null {
  let best: { t: number; d: number } | null = null
  for (const m of keyMarks(view, item, bottom)) {
    const d = Math.abs(m.x - x)
    if (d <= REACH_PX && Math.abs(m.y - y) <= REACH_PX && (!best || d < best.d)) best = { t: m.t, d }
  }
  return best && { item: item.id, t: best.t }
}

/** Every key the item has at timeline frame `t`. */
export function keysAt(lines: readonly Line[], t: number): Picked {
  const out: Record<string, readonly number[]> = {}
  for (const l of lines) {
    const fs = keysOf(l).flatMap((k) => (l.at(k.f) === t ? [k.f] : []))
    if (fs.length) out[l.id] = fs
  }
  return out
}

/** What a drag of those keys from `x0` to `x` would leave, and the diamonds as they would be. */
export function dragKeys(found: Found, hand: KeysInHand, view: View, x0: number, x: number, catches: number | null): { plan: Planned; times: number[]; by: number } {
  const lines = linesNow(found)
  const { item } = found
  let to = hand.t + frameAt(view, x) - frameAt(view, x0)
  if (catches !== null) {
    const beside = [catches, item.start, itemEnd(item) - 1].filter((t) => Math.abs(t - to) <= SNAP_PX * view.framesPerPx)
    if (beside.length) to = beside.reduce((a, b) => (Math.abs(b - to) < Math.abs(a - to) ? b : a))
  }
  // They stay on the clip: a key past its end would show nowhere.
  const delta = Math.min(itemEnd(item) - 1, Math.max(item.start, Math.round(to))) - hand.t
  const plan = moveKeys(lines, keysAt(lines, hand.t), delta)
  const times = new Set<number>()
  let by = 0
  for (const l of lines) {
    const next = plan.changes.get(l.id)
    for (const k of keysOf(next === undefined ? l : { keyed: next })) {
      const t = l.at(k.f)
      if (t !== null && t >= item.start && t < itemEnd(item)) times.add(t)
      if (t !== null && next !== undefined && plan.picked[l.id]?.includes(k.f)) by = t - hand.t
    }
  }
  return { plan, times: [...times].sort((a, b) => a - b), by }
}
