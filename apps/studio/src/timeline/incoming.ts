// What is dragged from the library over the timeline: where it would lie and how long, drawn before it is let go
// (Timeline.tsx). The drop uses the same plan, so it lands where it was shown. While a drag is over a page the browser
// tells only its types, not what it holds, so the one who starts it says so here.
import { itemEnd, snap, type Asset, type Item, type Marks, type Op, type Sequence, type Track } from '@ovs/project'
import type { addEffectToSelected } from '../effectAdd'
import { dropOps, hasFiles } from '../dropFiles'
import { IMAGE_SECONDS } from '../media'
import { addTextOps } from '../words/templates'
import type { Ghost } from './dragPlan'

/** dataTransfer type of an effect from the library: its name. */
export const EFFECT_DRAG_TYPE = 'application/x-ovs-effect'

export type Carried = { kind: 'assets'; ids: readonly string[]; /** Only this of the one file. */ part?: Marks } | { kind: 'text'; name: string; seconds: number } | { kind: 'effect'; title: string; use: Parameters<typeof addEffectToSelected>[0] }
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
/** `open`: how long the last one is, is not known. */
export type Coming = { assets: Asset[]; part?: Marks; open?: true } | { text: string; frames: number }
export interface Aim {
  at: number
  track?: string
  fps: number
  /** Catches, and from how far (frames) they catch. */
  points: readonly number[]
  within: number
}

/** Files over the timeline from the system's file manager. Of those the browser tells only the types: a still lies as long
 *  as any, how long a video or a sound is comes out when it is imported. So what follows one is not shown. Null: the
 *  first is nothing that is known to go on a timeline. */
export function filesComing(dt: DataTransfer): Coming | null {
  if (!hasFiles(dt)) return null
  const assets: Asset[] = []
  for (const { type } of Array.from(dt.items ?? []).filter((i) => i.kind === 'file')) {
    const kind = /^(video|audio|image)\//.exec(type)?.[1] as Asset['kind'] | undefined
    if (!kind) return assets.length ? { assets } : null
    const still = kind === 'image' && type !== 'image/gif'
    assets.push({ id: '', path: '', kind, durationFrames: still ? 0 : 1, srcFps: null, width: null, height: null, hasAudio: false, vfr: false, proxy: null, meta: {} } as unknown as Asset)
    if (!still) return { assets, open: true }
  }
  return assets.length ? { assets } : null
}

/** Where `what` lands when it is let go at `aim`: its start or its end catches as a dragged clip's do, and a track that is
 *  taken there sends it to a free one. Null: nothing of it can be placed. */
export function landing(seq: Sequence, what: Coming, aim: Aim): Landing | null {
  const place = aim.track === undefined ? {} : { track: aim.track }
  const plan = (at: number): Op[] => ('assets' in what ? dropOps(seq, what.assets, aim.fps, { at, ...place, ...(what.part ? { part: what.part } : {}) }) : addTextOps(seq, { src: what.text, props: {}, start: at, duration: what.frames }, '', aim.track).ops)
  const from = Math.max(0, Math.round(aim.at))
  const first = ghostsOfNew(plan(from))
  if (!first.length) return null
  const open = 'assets' in what && what.open
  const hit = aim.within > 0 ? snap(aim.points, open ? [from] : [from, Math.max(...first.map((g) => g.end))], aim.within) : null
  const at = hit ? Math.max(0, Math.round(from + hit.delta)) : from
  const ghosts = at === from ? first : ghostsOfNew(plan(at))
  if (open) ghosts.push(opened(seq, ghosts.pop()!, Math.round(IMAGE_SECONDS * aim.fps)))
  return { at, caught: hit && at === from + hit.delta ? hit.at : null, ghosts }
}

/** One of unknown length, as long as any or up to the next clip. */
function opened(seq: Sequence, g: Ghost, frames: number): Ghost {
  const next = seq.tracks.find((t) => t.id === g.track)?.items.filter((i) => i.start > g.start).map((i) => i.start) ?? []
  return { ...g, end: Math.min(g.start + frames, ...next), open: true }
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
