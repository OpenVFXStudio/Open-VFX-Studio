// What is dragged from the library over the timeline: where it would lie and how long, drawn before it is let go
// (Timeline.tsx). The drop uses the same plan, so it lands where it was shown. While a drag is over a page the browser
// tells only its types, not what it holds, so the one who starts it says so here.
import { itemEnd, snap, type Asset, type Item, type Op, type Sequence, type Track } from '@ovs/project'
import type { addEffectToSelected } from '../effectAdd'
import { dropOps } from '../dropFiles'
import type { Part } from '../media'
import { addTextOps } from '../words/templates'
import type { Ghost } from './dragPlan'

/** dataTransfer type of an effect from the library: its name. */
export const EFFECT_DRAG_TYPE = 'application/x-ovs-effect'

export type Carried = { kind: 'assets'; ids: readonly string[]; /** Only this of the one file. */ part?: Part } | { kind: 'text'; name: string; seconds: number } | { kind: 'effect'; title: string; use: Parameters<typeof addEffectToSelected>[0] }
let held: Carried | null = null
const over = () => {
  held = null
  window.removeEventListener('dragend', over, true)
}
/** Said when a drag begins; it is forgotten when that ends. */
export function carry(what: Carried): void {
  held = what
  window.addEventListener('dragend', over, true)
}
export const carried = (): Carried | null => held

export interface Landing {
  /** Where it starts, an edge of it on the catch when there is one. */
  at: number
  caught: number | null
  ghosts: Ghost[]
}
export type Coming = { assets: Asset[]; part?: Part } | { text: string; frames: number }
export interface Aim {
  at: number
  track?: string
  fps: number
  /** Catches, and from how far (frames) they catch. */
  points: readonly number[]
  within: number
}

/** Where `what` lands when it is let go at `aim`: its start or its end catches as a dragged clip's do, and a track that is
 *  taken there sends it to a free one. Null: nothing of it can be placed. */
export function landing(seq: Sequence, what: Coming, aim: Aim): Landing | null {
  const place = aim.track === undefined ? {} : { track: aim.track }
  const plan = (at: number): Op[] => ('assets' in what ? dropOps(seq, what.assets, aim.fps, { at, ...place, ...(what.part ? { part: what.part } : {}) }) : addTextOps(seq, { src: what.text, props: {}, start: at, duration: what.frames }, '', aim.track).ops)
  const from = Math.max(0, Math.round(aim.at))
  const first = ghostsOfNew(plan(from))
  if (!first.length) return null
  const hit = aim.within > 0 ? snap(aim.points, [from, Math.max(...first.map((g) => g.end))], aim.within) : null
  const at = hit ? Math.max(0, Math.round(from + hit.delta)) : from
  return { at, caught: hit && at === from + hit.delta ? hit.at : null, ghosts: at === from ? first : ghostsOfNew(plan(at)) }
}

/** The clips that ops would add, as a drag draws the ones it moves. */
function ghostsOfNew(ops: readonly Op[]): Ghost[] {
  const fresh = new Map<string, Track['kind']>()
  return ops.flatMap((op, i): Ghost[] => {
    if (op.op === 'addTrack' && op.id) fresh.set(op.id, op.kind)
    if (op.op !== 'addItem') return []
    const item = { ...op.item, id: `new-${i}`, version: 1 } as Item
    const kind = fresh.get(op.track)
    return [{ item, track: op.track, start: item.start, end: itemEnd(item), base: item.start, held: true, ...(kind ? { fresh: kind } : {}) }]
  })
}
