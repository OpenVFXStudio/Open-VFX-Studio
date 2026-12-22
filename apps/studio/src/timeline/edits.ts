// What the timeline's own commands plan, beside the package's plans (@ovs/project plan.ts): which items an edit takes,
// splits with their stops, cuts to jump to, clips that drifted from their partners, and a clip taken from a picture track
// to a sound track. Pure: no state, no DOM.
import { drift, itemEnd, newId, withCopies, withLinked, type Clipboard, type ClipItem, type Item, type Op, type Plan, type Sequence, type Stop, type Track } from '@ovs/project'
import { canDropOn, splitOps } from './interactions'
import { newTrackName, newTrackOps } from './trackEdits'

export const itemsOf = (seq: Sequence): Item[] => seq.tracks.flatMap((t) => t.items)

/** The selection's items with their tracks, in the sequence's order. */
export function placed(seq: Sequence, ids: readonly string[]): { item: Item; track: Track; index: number }[] {
  const want = new Set(ids)
  return seq.tracks.flatMap((track, index) => track.items.flatMap((item) => (want.has(item.id) ? [{ item, track, index }] : [])))
}

/** What an edit of `ids` takes: the clips linked to them while linking is on, and Subject-on-top copies always. */
export const editIds = (seq: Sequence, ids: readonly string[], linking: boolean): string[] => (linking ? withLinked(seq, ids) : withCopies(seq, ids))

/** What selecting `ids` selects: themselves first (Properties shows the first), then the clips linked to them while
 *  linking is on. Copies come along by themselves and are not shown as chosen. */
export function selectIds(seq: Sequence, ids: readonly string[], linking: boolean): string[] {
  if (!linking) return [...ids]
  const own = new Set(ids)
  const items = itemsOf(seq)
  const links = new Set(items.flatMap((i) => (i.type === 'clip' && i.link !== undefined && own.has(i.id) ? [i.link] : [])))
  if (!links.size) return [...ids]
  return [...ids, ...items.filter((i) => !own.has(i.id) && i.type === 'clip' && i.link !== undefined && links.has(i.link)).map((i) => i.id)]
}

/** Splits at `at` what of `ids` it falls inside (null: everything). What is on a locked track, or has a copy on one that
 *  would be cut with it, stays whole and stops the plan. */
export function splitPlan(seq: Sequence, ids: readonly string[] | null, at: number): Plan {
  const inside = (i: Item) => at > i.start && at < itemEnd(i)
  const want = ids && new Set(ids)
  const take: string[] = []
  let stopped: Stop | undefined
  const lockedCopy = (id: string) => seq.tracks.find((t) => t.locked && t.items.some((i) => i.type === 'clip' && i.linkedTo === id && i.id !== id && itemEnd(i) > at))
  for (const t of seq.tracks)
    for (const i of t.items) {
      if (!inside(i) || (want && !want.has(i.id))) continue
      const held = t.locked ? t : lockedCopy(i.id)
      // With nothing chosen the locked tracks are simply not meant.
      if (!held) take.push(i.id)
      else if (want) stopped ??= { why: 'locked', track: held.id }
    }
  return { ops: splitOps(seq.id, seq.tracks, take, at), ...(stopped ? { stopped } : {}) }
}

/** Deletes `ids` with their copies and leaves the gaps. */
export function deletePlan(seq: Sequence, ids: readonly string[]): Plan {
  const found = placed(seq, withCopies(seq, ids))
  const held = found.find((p) => p.track.locked)
  return {
    ops: found.filter((p) => !p.track.locked).map(({ item }): Op => ({ op: 'deleteItem', sequence: seq.id, item: item.id, expect: item.version })),
    ...(held ? { stopped: { why: 'locked' as const, track: held.track.id } } : {}),
  }
}

/** Every item that is not on a locked track. */
export const allIds = (seq: Sequence): string[] => seq.tracks.flatMap((t) => (t.locked ? [] : t.items.map((i) => i.id)))

/** The cut before (-1) or after (1) `at`: where a picture or a sound begins or ends. Captions count only where there is
 *  nothing else; frame 0 is always one. null: none that way. */
export function nextCut(seq: Sequence, at: number, dir: -1 | 1): number | null {
  const cuts = seq.tracks.filter((t) => t.kind !== 'caption' && t.items.length)
  let best: number | null = null
  const see = (f: number) => {
    if (dir > 0 ? f > at && (best === null || f < best) : f < at && (best === null || f > best)) best = f
  }
  see(0)
  for (const t of cuts.length ? cuts : seq.tracks) for (const i of t.items) see(i.start), see(itemEnd(i))
  return best
}

/** The frames each linked clip is away from its partner; clips in step are left out. */
export function drifts(seq: Sequence): Map<string, number> {
  const pairs = new Map<string, ClipItem[]>()
  for (const t of seq.tracks) for (const i of t.items) if (i.type === 'clip' && i.link !== undefined) pairs.set(i.link, [...(pairs.get(i.link) ?? []), i])
  const out = new Map<string, number>()
  for (const clips of pairs.values()) {
    if (clips.length < 2) continue
    // `drift` looks through the whole sequence: only the clips of this link are given to it.
    const few = { ...seq, tracks: [{ ...seq.tracks[0]!, items: clips }] }
    for (const c of clips) {
      const n = drift(few, c.id)
      if (n) out.set(c.id, n)
    }
  }
  return out
}

/** A clipboard to be pasted on `track`: the lowest of its items of that kind go there, the others of that kind as far from
 *  them as they were. As it is when it holds nothing of that kind. */
export function clipOnto(seq: Sequence, clip: Clipboard, track: string): Clipboard {
  const to = seq.tracks.find((t) => t.id === track)
  const mine = clip.items.filter((i) => i.kind === to?.kind)
  if (!to || !mine.length) return clip
  const by = seq.tracks.filter((t) => t.kind === to.kind).indexOf(to) - Math.min(...mine.map((i) => i.row))
  return { ...clip, items: clip.items.map((i) => (i.kind === to.kind ? { ...i, row: i.row + by } : i)) }
}

/** Moves a clip to a track of another kind (its picture's sound track, or back): to track `to`, or the next one of that
 *  kind where the place is free, or a new one. */
export function acrossPlan(seq: Sequence, item: Item, start: number, to: number, newTrackId: () => string = () => newId('t')): Plan {
  const kind = seq.tracks[to]?.kind
  if (!kind || !canDropOn(item, kind)) return { ops: [] }
  const at = Math.max(0, Math.round(start))
  const end = at + itemEnd(item) - item.start
  const free = (t: Track, i: number) => i >= to && t.kind === kind && !t.locked && !t.items.some((o) => o.id !== item.id && o.start < end && itemEnd(o) > at)
  const there = seq.tracks.find(free)
  if (there) return { ops: [{ op: 'moveItem', sequence: seq.id, item: item.id, start: at, track: there.id, expect: item.version }] }
  const id = newTrackId()
  return {
    ops: [
      ...newTrackOps(seq.id, seq.tracks, { kind, name: newTrackName(seq.tracks, kind), id }),
      { op: 'moveItem', sequence: seq.id, item: item.id, start: at, track: id, expect: item.version },
    ],
  }
}
