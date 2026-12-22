// Every planner with random arguments on random sequences, its ops through the real applyOps. A failure names its seed:
// run that one with PLAN_SEED=<n>; PLAN_RUNS=<n> tries more.
import { describe, expect, it } from 'vitest'
import {
  CAPTION_MIN,
  applyOps,
  closeGap,
  copyItems,
  detachAudio,
  drift,
  duplicateItems,
  insertGap,
  itemEnd,
  linkItems,
  moveItems,
  pasteItems,
  reorderItem,
  rippleDelete,
  rippleOn,
  slipItems,
  trimItems,
  unlinkItems,
  withCopies,
  withLinked,
  withSpeed,
  type ClipItem,
  type Item,
  type Keyed,
  type Op,
  type Plan,
  type Sequence,
  type Track,
} from '../src/index.js'
import { ASSETS, cap, clip, commented, hasSound, human, idMaker, marked, marks, notes, scene, sequence, sourceFrames, stateOf, track } from './plan-kit.js'

const RUNS = Number(process.env.PLAN_RUNS ?? 250)
const ONLY = process.env.PLAN_SEED === undefined ? undefined : Number(process.env.PLAN_SEED)

class Rand {
  constructor(private s: number) {}
  /** mulberry32 */
  next(): number {
    this.s = (this.s + 0x6d2b79f5) | 0
    let t = Math.imul(this.s ^ (this.s >>> 15), 1 | this.s)
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
  int(lo: number, hi: number): number {
    return lo + Math.floor(this.next() * (hi - lo + 1))
  }
  chance(p: number): boolean {
    return this.next() < p
  }
  pick<T>(list: readonly T[]): T {
    return list[this.int(0, list.length - 1)]!
  }
  some<T>(list: readonly T[], p: number): T[] {
    return list.filter(() => this.chance(p))
  }
}

const SPEEDS = (r: Rand): Keyed =>
  r.pick<Keyed>([2, 0.5, 1.7, -1, -2.3, -0.4, { keys: [{ f: 0, v: 1 }, { f: 7, v: 3.3, ease: 'inOut' }] }, { keys: [{ f: -4, v: -2 }, { f: 9, v: -0.5 }] }, { keys: [{ f: 3, v: 0.3 }] }])

/** A clip from `start`, at a random place of the source, now and then at its very start or end, with or without speed. */
function randomClip(r: Rand, id: string, start: number, len: number): Item {
  const from = r.chance(0.2) ? 0 : r.chance(0.2) ? 1000 - len : r.int(0, 1000 - len)
  const c = clip(id, start, start + len, { in: from, ...(r.chance(0.2) ? { volumeDb: -3 } : {}) }) as ClipItem
  if (!r.chance(0.4)) return c
  const s = withSpeed(c, SPEEDS(r), null)
  return s.duration! <= 60 ? s : c
}

const len = (i: Item) => itemEnd(i) - i.start

function randomSequence(r: Rand): Sequence {
  let n = 0
  const id = () => `x${++n}`
  const kinds: Track['kind'][] = [
    ...Array.from({ length: r.int(1, 4) }, () => 'video' as const),
    ...Array.from({ length: r.int(1, 3) }, () => 'audio' as const),
    ...Array.from({ length: r.int(0, 6) }, () => 'caption' as const),
  ]
  if (r.chance(0.3)) kinds.sort(() => r.next() - 0.5)
  const tracks = kinds.map((kind, i) => track(`t${i}`, kind, [], { ...(r.chance(0.12) ? { locked: true } : {}), ...(r.chance(0.2) ? { ripple: false as const } : {}), ...(r.chance(0.1) ? { muted: true } : {}) }))
  for (const t of tracks) {
    let at = r.chance(0.6) ? 0 : r.int(1, 20)
    for (let k = r.int(0, 7); k > 0; k--) {
      const len = r.int(1, 25)
      const it =
        t.kind === 'caption'
          ? cap(id(), at, at + len)
          : t.kind === 'video' && r.chance(0.2)
            ? scene(id(), at, at + len, r.int(0, 12))
            : t.kind === 'video' && r.chance(0.08)
              ? ({ id: id(), type: 'blur', version: 1, start: at, duration: len, region: { x: 0, y: 0, w: 10, h: 10 }, kind: 'blur', strength: 5 } as Item)
              : t.kind === 'video' && r.chance(0.08)
                ? clip(id(), at, at + len, { asset: 'still', in: 0 })
                : randomClip(r, id(), at, len)
      it.version = r.int(1, 9)
      t.items.push(it)
      at = itemEnd(it) + (r.chance(0.6) ? 0 : r.int(1, 12))
    }
  }
  const put = (t: Track, it: Item): boolean => {
    if (it.start < 0 || t.items.some((x) => x.start < itemEnd(it) && it.start < itemEnd(x))) return false
    t.items.push(it)
    t.items.sort((a, b) => a.start - b.start)
    return true
  }
  // Pairs: the sound of a clip on a sound track, some of them drifted, some beginning and ending apart (J and L cuts).
  // Copies: the cut-out over its original.
  for (const t of tracks.filter((x) => x.kind === 'video'))
    for (const it of [...t.items]) {
      if (it.type !== 'clip' || it.asset === 'still' || it.linkedTo !== undefined) continue
      if (r.chance(0.5)) {
        let sound = { ...it, id: id(), start: it.start + r.pick([0, 0, 0, r.int(-4, 4), r.int(-25, 25)]), link: `l${n}` }
        const [from, to] = [r.int(-15, 15), r.int(-15, 15)]
        if (r.chance(0.35) && it.speed === undefined && len(it) + to - from > 0 && it.in + from >= 0 && it.out + to <= 1000) sound = { ...sound, start: it.start + from, in: it.in + from, out: it.out + to }
        if (put(r.pick(tracks.filter((x) => x.kind === 'audio')), sound)) Object.assign(it, { audio: false, link: sound.link })
      }
      if (r.chance(0.25)) {
        const { link: _link, ...plain } = it
        put(r.pick(tracks.filter((x) => x.kind === 'video')), { ...plain, id: id(), audio: false, linkedTo: it.id })
      }
    }
  let seq = sequence(...tracks)
  // A few cuts, so that some clips with speed start inside their map.
  for (const t of seq.tracks.filter((x) => !x.locked))
    for (const it of t.items)
      if (it.type === 'clip' && it.linkedTo === undefined && itemEnd(it) - it.start > 2 && r.chance(0.2)) {
        const got = applyOps(stateOf(seq), [{ op: 'splitItem', sequence: 'q1', item: it.id, at: r.int(it.start + 1, itemEnd(it) - 1), rightId: id() }], human, new Map())
        if (got.ok) seq = got.state.sequences.get('q1')!
      }
  // Markers and comments at the starts of items and anywhere.
  const starts = seq.tracks.flatMap((t) => t.items.map((it) => it.start))
  const frames = (most: number) => Array.from({ length: r.int(0, most) }, () => (starts.length && r.chance(0.5) ? r.pick(starts) : r.int(0, 110)))
  // Comments where the markers are, and some of their own: they must go the same way.
  const at = frames(8)
  return commented(marked(seq, ...at), ...at, ...frames(3))
}

/** What cuts, colour and sound add to items, from a stream of its own (the seeds above stay what they were): transitions, fades, and
 *  adjustment clips in place of some blurs. */
function dressed(seq: Sequence, seed: number): Sequence {
  const r = new Rand(seed ^ 0x5bd1e995)
  const tracks = seq.tracks.map((t) => ({
    ...t,
    items: t.items.map((it, k): Item => {
      if (it.type === 'blur') return r.chance(0.5) ? { id: it.id, type: 'adjustment', version: it.version, start: it.start, duration: it.duration, color: { exposure: 0.5 } } : it
      if (it.type !== 'clip' && it.type !== 'scene') return it
      const next = t.items[k + 1]
      return {
        ...it,
        ...(r.chance(0.15) ? { fadeIn: r.int(1, 12) } : {}),
        ...(r.chance(0.15) ? { fadeOut: r.int(1, 12) } : {}),
        ...(next && next.start === itemEnd(it) && (next.type === 'clip' || next.type === 'scene') && r.chance(0.4) ? { transition: { to: next.id, kind: 'dissolve', length: r.int(1, 14) } } : {}),
      }
    }),
  }))
  return { ...seq, tracks }
}

const freeze = <T>(o: T): T => {
  if (typeof o === 'object' && o !== null && !Object.isFrozen(o)) {
    Object.freeze(o)
    Object.values(o).forEach(freeze)
  }
  return o
}

type Place = { item: Item; track: Track; row: number }
const places = (seq: Sequence): Map<string, Place> => {
  const m = new Map<string, Place>()
  const rows = { video: 0, audio: 0, caption: 0 }
  for (const t of seq.tracks) {
    const row = rows[t.kind]++
    for (const item of t.items) m.set(item.id, { item, track: t, row })
  }
  return m
}
const bare = (seq: Sequence) => ({ ...seq, tracks: seq.tracks.map((t) => ({ ...t, items: t.items.map(({ version: _v, ...i }) => i) })) })

type Go = (p: Plan, gone?: Iterable<string>) => Map<string, Place>
/** The captions a ripple that closes gaps may cut, and where that leaves each: its ends go where markers there go, and it
 *  goes itself when next to nothing is left of it. `on`: the tracks the ripple is made on, `edited`: the items. */
function cutCaptions(seq: Sequence, plan: (s: Sequence) => Plan, on: Iterable<Track>, edited: ReadonlySet<string>): Map<string, [number, number] | null> {
  const own = new Set([...on].map((t) => t.id))
  const caps = seq.tracks.flatMap((t) =>
    t.locked || (t.ripple === false && !own.has(t.id)) ? [] : t.items.flatMap((c, i) => (c.type === 'caption' && !edited.has(c.id) ? [{ ...c, after: t.items.slice(i + 1) }] : [])),
  )
  const ends = marked(seq, ...caps.flatMap((c) => [c.start, itemEnd(c)]))
  const res = applyOps(stateOf(ends), plan(ends).ops, human, new Map())
  if (!res.ok) throw new Error(res.error.message)
  const at = marks(res.state.sequences.get('q1')!)
  const now = places(res.state.sequences.get('q1')!)
  return new Map(
    caps.map((c, i) => {
      const [from, to] = [at[2 * i]!, at[2 * i + 1]!]
      // Gaps that lie over each other can take what follows it into it: it makes way for that too.
      const next = c.after.find((x) => now.has(x.id))
      if (next && now.get(next.id)!.item.start < to) return [c.id, now.has(c.id) ? [from, itemEnd(now.get(c.id)!.item)] : null]
      return [c.id, to - from < Math.min(CAPTION_MIN, len(c)) ? null : [from, to]]
    }),
  )
}
const lost = (cut: Map<string, unknown>) => [...cut].flatMap(([id, to]) => (to ? [] : [id]))
function captionsCut(cut: Map<string, [number, number] | null>, now: Map<string, Place>) {
  for (const [id, to] of cut) if (to) expect([now.get(id)!.item.start, itemEnd(now.get(id)!.item)], `caption ${id}`).toEqual(to)
}
/** A ripple that was held up goes on as if the tracks in its way had not followed cuts, when nothing linked is in the way. */
function goesOn(seq: Sequence, plan: (s: Sequence) => Plan) {
  const first = plan(seq)
  if (first.stopped?.why !== 'collision' || !first.stopped.held) return
  const { tracks, linked } = first.stopped.held
  expect(new Set([...tracks, ...linked]).size).toBe(tracks.length + linked.length)
  for (const id of [...tracks, ...linked]) expect(seq.tracks.find((t) => t.id === id)).toMatchObject({ id })
  const off = { ...seq, tracks: seq.tracks.map((t) => (tracks.includes(t.id) ? { ...t, ripple: false as const } : t)) }
  const now = after(seq, first)
  const target = after(off, plan(off))
  const there = after(now, rippleOn(now, target))
  const shape = (s: Sequence) => [s.tracks.map((t) => t.items.map((i) => [i.id, i.start, itemEnd(i)])), marks(s), notes(s)]
  expect(shape(there)).toEqual(shape(target))
}
const after = (seq: Sequence, plan: Plan): Sequence => {
  const res = applyOps(stateOf(seq), plan.ops, human, new Map())
  if (!res.ok) throw new Error(`refused: ${res.error.code} ${res.error.message}\n${JSON.stringify(plan.ops)}`)
  return res.state.sequences.get('q1')!
}
/** What a ripple made on the tracks of `on` leaves alone but for partners: the items on the other tracks that do not
 *  follow cuts. */
const left = (was: Map<string, Place>, on: Iterable<Track>): Set<string> => {
  const edited = new Set([...on].map((t) => t.id))
  return new Set([...was].filter(([, p]) => p.track.ripple === false && !p.track.locked && !edited.has(p.track.id)).map(([id]) => id))
}
/** Those stay, or go as far as something they belong to; one that stays while all it belongs to goes is told. */
function partners(seq: Sequence, was: Map<string, Place>, now: Map<string, Place>, stay: ReadonlySet<string>, plan: Plan, edited: ReadonlySet<string>) {
  const by = (id: string) => now.get(id)!.item.start - was.get(id)!.item.start
  for (const id of stay) {
    const key = (i: string) => withLinked(seq, [i])
    const mates = [...was.keys()].filter((m) => m !== id && now.has(m) && !stay.has(m) && !edited.has(m) && !was.get(m)!.track.locked && (key(m).includes(id) || key(id).includes(m)))
    if (by(id) !== 0) expect(now.get(id)!.track.id).toBe(was.get(id)!.track.id)
    else if (mates.length && mates.every((m) => by(m) !== 0)) expect(plan.stopped, `${id} stayed`).toBeDefined()
    if (mates.length && by(id) !== 0) expect(mates.map(by)).toContain(by(id))
    // Belongs to nothing, not even over others.
    if (by(id) !== 0) expect([...was.keys()].some((m) => m !== id && (key(m).includes(id) || key(id).includes(m)))).toBe(true)
  }
}

/** The items that belong to something that begins on another frame: these go, or stay, with it, whatever their own place. */
function uneven(was: Map<string, Place>, seq: Sequence, rows: (t: Track) => boolean): Set<string> {
  const out = new Set<string>()
  for (const id of was.keys()) {
    const mates = [...family(seq, id)].filter((m) => was.has(m) && rows(was.get(m)!.track))
    if (mates.some((m) => was.get(m)!.item.start !== was.get(mates[0]!)!.item.start)) out.add(id)
  }
  return out
}
/** All that belongs to an item, over any number of links and copies. */
function family(seq: Sequence, id: string): Set<string> {
  const out = new Set([id])
  const clips = seq.tracks.flatMap((t) => t.items).filter((i): i is ClipItem => i.type === 'clip')
  for (let n = 0; n !== out.size; ) {
    n = out.size
    const mine = clips.filter((c) => out.has(c.id))
    for (const c of clips) if (mine.some((m) => (m.link !== undefined && m.link === c.link) || m.linkedTo === c.id || c.linkedTo === m.id || (m.linkedTo !== undefined && m.linkedTo === c.linkedTo))) out.add(c.id)
  }
  return out
}
/** What belongs together goes the same way on the tracks that ripple, or the plan says that it did not. A family with
 *  several items on one track is passed over: those have a place each. */
function together(seq: Sequence, was: Map<string, Place>, now: Map<string, Place>, skip: ReadonlySet<string>, edited: ReadonlySet<string>, plan: Plan, only: (t: Track) => boolean = () => true): number {
  let pairs = 0
  for (const id of was.keys()) {
    const all = family(seq, id)
    if (all.size < 2 || [...all].some((m) => edited.has(m))) continue
    const mates = [...all].filter((m) => now.has(m) && !skip.has(m) && !was.get(m)!.track.locked && only(was.get(m)!.track))
    if (mates.length < 2 || new Set(mates.map((m) => was.get(m)!.track.id)).size < mates.length) continue
    pairs++
    const by = new Set(mates.map((m) => now.get(m)!.item.start - was.get(m)!.item.start))
    if (by.size > 1) expect(plan.stopped, `${mates} came apart`).toBeDefined()
    if (by.size > 1) expect(plan.ops.some((o) => o.op === 'moveItem' && now.get(o.item)!.item.start > was.get(o.item)!.item.start), `${mates} came apart when a gap closed`).toBe(true)
  }
  return pairs
}

type Run = { r: Rand; seq: Sequence; was: Map<string, Place>; ids: string[]; open: Set<string>; go: Go; marks: () => number[] }

/** What every plan must keep: accepted, no overlap, nothing lost, locked tracks untouched, and the inverse undoes it. */
function check(seq: Sequence, plan: Plan, gone: Iterable<string>, done: (after: Sequence) => void): Map<string, Place> {
  const state = stateOf(seq)
  const res = applyOps(state, plan.ops, human, new Map())
  if (!res.ok) throw new Error(`refused: ${res.error.code} ${res.error.message}\n${JSON.stringify(plan.ops)}`)
  const after = res.state.sequences.get('q1')!
  for (const t of after.tracks) t.items.forEach((it, i) => expect(it.start, `overlap at ${it.id}`).toBeGreaterThanOrEqual(i ? itemEnd(t.items[i - 1]!) : 0))
  const was = places(seq)
  const now = places(after)
  done(after)
  expect(after.markers.map((m) => ({ ...m, at: 0 }))).toEqual(seq.markers.map((m) => ({ ...m, at: 0 })))
  expect(after.comments.map((c) => ({ ...c, at: 0 }))).toEqual(seq.comments.map((c) => ({ ...c, at: 0 })))
  for (const at of [...marks(after), ...notes(after)]) expect(at).toBeGreaterThanOrEqual(0)
  // A comment goes where a marker on its frame goes.
  const went = new Map(seq.markers.map((m, i) => [m.at, after.markers[i]!.at]))
  seq.comments.forEach((c, i) => went.has(c.at) && expect(after.comments[i]!.at, `comment at ${c.at}`).toBe(went.get(c.at)))
  const missing = [...was.keys()].filter((id) => !now.has(id)).sort()
  expect(missing).toEqual([...gone].sort())
  for (const t of seq.tracks) if (t.locked) expect(after.tracks.find((x) => x.id === t.id)).toEqual(t)
  if (plan.ops.length) {
    const back = applyOps(res.state, res.inverse, human, new Map())
    if (!back.ok) throw new Error(`undo refused: ${back.error.message}`)
    expect(bare(back.state.sequences.get('q1')!)).toEqual(bare(seq))
  }
  return now
}

/** How far each item that is still there went, by its start: a ripple must take all from one frame along alike, and never
 *  a later one less far. */
function ripple(was: Map<string, Place>, now: Map<string, Place>, skip: ReadonlySet<string>): number[] {
  const by = new Map<number, number>()
  for (const [id, p] of was) {
    const q = now.get(id)
    if (!q || p.track.locked || skip.has(id)) continue
    expect(q.track.id).toBe(p.track.id)
    const d = q.item.start - p.item.start
    const same = by.get(p.item.start)
    if (same !== undefined) expect(d, `items from frame ${p.item.start} went different ways`).toBe(same)
    by.set(p.item.start, d)
  }
  return [...by].sort((a, b) => a[0] - b[0]).map(([, d]) => d)
}
/** Markers beside an item go where it goes, but for items in the part that closes (`inside`): those stay, their markers do not. */
function withItems(x: Run, now: Map<string, Place>, inside: (at: number) => boolean, skip: ReadonlySet<string> = new Set()) {
  const to = x.marks()
  for (const [id, p] of x.was) {
    const q = now.get(id)
    if (q && !p.track.locked && !skip.has(id) && !inside(p.item.start)) marks(x.seq).forEach((at, i) => at === p.item.start && expect(to[i], `marker at ${at} beside ${id}`).toBe(q.item.start))
  }
}
/** Where a marker goes when the `by` frames before `end` close. */
const closed = (end: number, by: number) => (at: number) => (at >= end ? at - by : Math.min(at, end - by))
/** 0 up to some frame, then one amount. */
const oneAmount = (moves: number[]): number => {
  const d = moves.find((x) => x !== 0) ?? 0
  const i = moves.findIndex((x) => x !== 0)
  if (i >= 0) for (const x of moves.slice(i)) expect(x).toBe(d)
  return d
}

const planners: Record<string, (x: Run) => void> = {
  moveItems({ r, seq, was, ids, open, go }) {
    const kind = r.chance(0.3) ? r.pick(['video', 'audio', 'caption'] as const) : undefined
    const o = { delta: r.int(-30, 30), trackDelta: r.pick([0, 0, 0, 1, -1, 2, -3]), ...(kind ? { kind } : {}), newId: idMaker() }
    const plan = moveItems(seq, ids, o)
    const now = go(plan)
    const all = new Set(withCopies(seq, ids).filter((i) => open.has(i)))
    const moved = [...all].map((i) => [was.get(i)!, now.get(i)!] as const)
    const d = moved.length ? moved[0]![1].item.start - moved[0]![0].item.start : 0
    for (const [p, q] of moved) expect(q.item.start - p.item.start).toBe(d)
    if (moved.length && !plan.stopped) expect(d).toBe(o.delta)
    // The selection keeps its shape over the tracks of each kind.
    for (const k of ['video', 'audio', 'caption'] as const) expect(new Set(moved.filter(([p]) => p.track.kind === k).map(([p, q]) => q.row - p.row)).size).toBeLessThanOrEqual(1)
    for (const [i, p] of was) if (!all.has(i)) expect(now.get(i)!.item).toEqual(p.item)
  },
  nudge({ r, seq, was, ids, open, go }) {
    const delta = r.int(-12, 12)
    const plan = moveItems(seq, ids, { delta, trackDelta: 0, keepTracks: true })
    const now = go(plan)
    const all = withCopies(seq, ids).filter((i) => open.has(i))
    const ds = new Set(all.map((i) => now.get(i)!.item.start - was.get(i)!.item.start))
    expect(ds.size).toBeLessThanOrEqual(1)
    for (const i of all) expect(now.get(i)!.track.id).toBe(was.get(i)!.track.id)
    if (all.length && !plan.stopped) expect([...ds]).toEqual([delta])
  },
  trimItems(x) {
    const { r, seq, was, ids, open, go } = x
    const [edge, rip, delta] = [r.pick(['start', 'end'] as const), r.chance(0.6), r.int(-20, 20)]
    const make = (s: Sequence) => trimItems(s, ids, edge, delta, { ripple: rip, sourceFrames })
    const plan = make(seq)
    const named = ids.filter((i) => open.has(i))
    const took = new Set(withCopies(seq, ids).filter((i) => open.has(i)))
    const closes = rip && (edge === 'start' ? delta > 0 : delta < 0)
    const cut = closes ? cutCaptions(seq, make, [...took].map((i) => was.get(i)!.track), took) : new Map()
    const now = go(plan, lost(cut))
    captionsCut(cut, now)
    if (closes) goesOn(seq, make)
    const grew = new Set(named.map((i) => len(now.get(i)!.item) - len(was.get(i)!.item)))
    expect(grew.size).toBeLessThanOrEqual(1)
    const by = [...grew][0] ?? 0
    expect(Math.abs(by)).toBeLessThanOrEqual(Math.abs(delta))
    if (named.length && !plan.stopped) expect(by).toBe((edge === 'end' ? delta : -delta) + 0)
    const trimmed = new Set([...was.keys()].filter((i) => !cut.has(i) && len(was.get(i)!.item) !== len(now.get(i)!.item)))
    for (const i of trimmed) expect(withCopies(seq, ids)).toContain(i)
    if (!rip) {
      for (const i of was.keys()) if (!trimmed.has(i)) expect(now.get(i)!.item).toEqual(was.get(i)!.item)
      expect(x.marks()).toEqual(marks(seq))
      return
    }
    // Everything but the trimmed items themselves went alike, by whole gaps when nothing stood in the way.
    const stay = left(was, named.map((i) => was.get(i)!.track).concat([...trimmed].map((i) => was.get(i)!.track)))
    partners(seq, was, now, stay, plan, trimmed)
    const takes = (t: Track) => !t.locked && (t.ripple !== false || [...took].some((i) => was.get(i)!.track === t))
    if (by !== 0) together(seq, was, now, stay, took, plan)
    const still = new Set([...trimmed, ...stay, ...cut.keys(), ...uneven(was, seq, takes)])
    const moves = ripple(was, now, still)
    moves.forEach((m, k) => expect(Math.abs(m)).toBeGreaterThanOrEqual(Math.abs(moves[k - 1] ?? 0)))
    if (by !== 0 && !plan.stopped) for (const m of moves) expect(Math.abs(m % by)).toBe(0)
    const gaps = by > 0 ? [] : [...trimmed].map((i) => was.get(i)!.item).map((i) => (edge === 'start' ? [i.start, i.start - by] : [itemEnd(i) + by, itemEnd(i)]) as [number, number])
    withItems(x, now, (at) => gaps.some(([from, to]) => at >= from && at < to), still)
    if (named.length === 1 && trimmed.size === 1) {
      const d = oneAmount(moves)
      const { item } = was.get(named[0]!)!
      const from = edge === 'start' ? item.start : itemEnd(item)
      if (by > 0) expect(x.marks()).toEqual(marks(seq).map((at) => (at >= from ? at + by : at)))
      else if (d !== 0 || !plan.stopped) expect(x.marks()).toEqual(marks(seq).map(closed(edge === 'start' ? from - by : from, d === 0 ? -by : -d)))
    }
  },
  slipItems({ r, seq, was, ids, go }) {
    const delta = r.int(-60, 60)
    const plan = slipItems(seq, ids, delta, { sourceFrames })
    const now = go(plan)
    const by = new Set<number>()
    for (const [i, p] of was) {
      const q = now.get(i)!
      expect([q.item.start, len(q.item), q.track.id]).toEqual([p.item.start, len(p.item), p.track.id])
      const from = (x: Item) => ('in' in x ? (x.in ?? 0) : 0)
      if (from(q.item) !== from(p.item)) by.add(from(q.item) - from(p.item))
    }
    expect(by.size).toBeLessThanOrEqual(1)
    if (by.size && !plan.stopped) expect([...by]).toEqual([delta])
  },
  rippleDelete(x) {
    const { seq, was, ids, open, go } = x
    const gone = withCopies(seq, ids).filter((i) => open.has(i))
    const plan = rippleDelete(seq, ids)
    const cut = cutCaptions(seq, (s) => rippleDelete(s, ids), gone.map((i) => was.get(i)!.track), new Set(gone))
    const now = go(plan, [...gone, ...lost(cut)])
    captionsCut(cut, now)
    goesOn(seq, (s) => rippleDelete(s, ids))
    const off = left(was, gone.map((i) => was.get(i)!.track))
    partners(seq, was, now, new Set([...off].filter((i) => now.has(i))), plan, new Set(gone))
    together(seq, was, now, off, new Set(gone), plan)
    const stay = new Set([...off, ...cut.keys(), ...uneven(was, seq, (t) => !t.locked && (t.ripple !== false || gone.some((i) => was.get(i)!.track === t)))])
    const moves = ripple(was, now, stay)
    moves.forEach((m, k) => expect(m).toBeLessThanOrEqual(moves[k - 1] ?? 0))
    withItems(x, now, (at) => gone.some((i) => at >= was.get(i)!.item.start && at < itemEnd(was.get(i)!.item)), stay)
    // Gaps lie apart, so markers never pass each other.
    const order = marks(seq).map((at, i) => [at, x.marks()[i]!] as const).sort((a, b) => a[0] - b[0])
    order.forEach(([, to], k) => expect(to).toBeGreaterThanOrEqual(order[k - 1]?.[1] ?? 0))
    if (!gone.length) expect(x.marks()).toEqual(marks(seq))
    if (gone.length === 1) {
      const d = oneAmount(moves)
      const { item } = was.get(gone[0]!)!
      if (d !== 0 || !plan.stopped) expect(x.marks()).toEqual(marks(seq).map(closed(itemEnd(item), d === 0 ? len(item) : -d)))
      if (d !== 0 && !plan.stopped) expect(d).toBe(-len(was.get(gone[0]!)!.item))
    }
  },
  rippleDeleteLinked(x) {
    planners.rippleDelete!({ ...x, ids: withLinked(x.seq, x.ids) })
  },
  closeGap(x) {
    const { r, seq, was, go } = x
    const t = r.pick(seq.tracks)
    const next = t.items.find((it, i) => it.start > (i ? itemEnd(t.items[i - 1]!) : 0))
    const at = next ? next.start - 1 : r.int(0, 80)
    const plan = closeGap(seq, t.id, at)
    const cut = cutCaptions(seq, (s) => closeGap(s, t.id, at), [t], new Set())
    const now = go(plan, lost(cut))
    captionsCut(cut, now)
    goesOn(seq, (s) => closeGap(s, t.id, at))
    const off = left(was, [t])
    partners(seq, was, now, off, plan, new Set())
    together(seq, was, now, off, new Set(), plan)
    const stay = new Set([...off, ...[...cut.keys()].filter((i) => was.get(i)!.item.start < (next?.start ?? 0)), ...uneven(was, seq, (x) => !x.locked && (x.ripple !== false || x === t))])
    // When all that went belongs to something: as far as the item after the gap.
    const d = oneAmount(ripple(was, now, stay)) || (next && now.has(next.id) ? now.get(next.id)!.item.start - next.start : 0)
    withItems(x, now, (at) => next !== undefined && at < next.start, stay)
    expect(x.marks()).toEqual(d === 0 ? marks(seq) : marks(seq).map(closed(next!.start, -d)))
  },
  insertGap(x) {
    const { r, seq, was, go } = x
    const [at, n] = [r.int(0, 80), r.int(1, 30)]
    const tracks = r.chance(0.3) ? r.some(seq.tracks, 0.5).map((t) => t.id) : undefined
    const plan = insertGap(seq, at, n, tracks ? { tracks } : {})
    const now = go(plan)
    const stay = tracks ? new Set<string>() : left(was, [])
    partners(seq, was, now, stay, plan, new Set())
    for (const [i, p] of was) expect(len(now.get(i)!.item)).toBe(len(p.item))
    const takes = (t: Track) => !t.locked && (tracks ? tracks.includes(t.id) : t.ripple !== false)
    together(seq, was, now, stay, new Set(), plan, takes)
    const odd = uneven(was, seq, takes)
    for (const [i, p] of was) if (!stay.has(i) && !odd.has(i)) expect(now.get(i)!.item.start - p.item.start).toBe(!p.track.locked && p.item.start >= at && (!tracks || tracks.includes(p.track.id)) ? n : 0)
    expect(x.marks()).toEqual(marks(seq).map((m) => (!tracks && m >= at ? m + n : m)))
  },
  pasteItems({ r, seq, was, ids, go }) {
    const from = r.chance(0.2) ? randomSequence(r) : seq
    const clipboard = freeze(copyItems(from, from === seq ? ids : [...places(from).keys()]))
    const at = r.int(0, 90)
    const plan = r.chance(0.3) && from === seq ? duplicateItems(seq, ids, { newId: idMaker() }) : pasteItems(seq, clipboard, at, { newId: idMaker() })
    const now = go(plan)
    expect(plan.stopped).toBeUndefined()
    expect(plan.created).toHaveLength(clipboard.items.length)
    for (const [i, p] of was) expect(now.get(i)!.item).toEqual(p.item)
    const shape = new Map<string, Set<number>>()
    const starts = new Set<number>()
    clipboard.items.forEach((c, k) => {
      const q = now.get(plan.created[k]!)!
      expect(q.track.kind).toBe(c.kind)
      starts.add(q.item.start - c.at)
      shape.set(c.kind, (shape.get(c.kind) ?? new Set()).add(q.row - c.row))
      expect(len(q.item)).toBe(itemEnd({ ...c.item, id: 'x', version: 1, start: 0 } as Item))
      if (q.item.type === 'clip') {
        const mates = q.item.link === undefined ? [] : [...now.values()].filter((x) => x.item.type === 'clip' && x.item.link === (q.item as ClipItem).link)
        if (q.item.link !== undefined) expect(mates.length).toBeGreaterThan(1)
        for (const m of mates) expect(plan.created).toContain(m.item.id)
        if (q.item.linkedTo !== undefined) expect(plan.created).toContain(q.item.linkedTo)
      }
    })
    expect(starts.size).toBeLessThanOrEqual(1)
    for (const s of shape.values()) expect(s.size).toBe(1)
  },
  reorderItem({ r, seq, was, go }) {
    const id = r.pick([...was.keys(), 'none'])
    const linked = r.chance(0.7)
    const plan = reorderItem(seq, id, r.int(0, 100), { linked, newId: idMaker() })
    const now = go(plan)
    if (!plan.ops.length) return
    const home = was.get(id)!.track
    const moved = new Set<string>()
    for (const it of home.items) {
      expect(now.get(it.id)!.track.id).toBe(home.id)
      if (now.get(it.id)!.item.start !== it.start) moved.add(it.id)
    }
    expect(moved.has(id)).toBe(true)
    for (const m of moved) if (m !== id) expect(Math.abs(now.get(m)!.item.start - was.get(m)!.item.start)).toBe(len(was.get(id)!.item))
    // Partners keep their distance to what they belong to; everything else stays.
    const mates = new Set<string>()
    for (const m of moved)
      for (const p of (linked ? withLinked : withCopies)(seq, [m])) {
        if (was.get(p)!.track === home) continue
        mates.add(p)
      }
    for (const [i, p] of was) if (!moved.has(i) && !mates.has(i)) expect(now.get(i)!.item).toEqual(p.item)
    if (linked && !plan.stopped) for (const m of moved) expect(drift(seqOf(now), m)).toBe(drift(seq, m))
  },
  detachAudio({ seq, was, ids, open, go }) {
    const plan = detachAudio(seq, ids, hasSound, { newId: idMaker() })
    const now = go(plan)
    const could = ids.filter((i) => {
      const p = was.get(i)!
      return open.has(i) && p.track.kind === 'video' && p.item.type === 'clip' && p.item.audio !== false && hasSound(p.item.asset)
    })
    expect(plan.created).toHaveLength(could.length)
    for (const i of could) {
      const c = now.get(i)!.item as ClipItem
      expect(c.audio).toBe(false)
      expect(drift(seqOf(now), i)).toBe(0)
      const [sound] = plan.created.map((x) => now.get(x)!).filter((x) => (x.item as ClipItem).link === c.link)
      expect(sound!.track.kind).toBe('audio')
      for (const k of ['start', 'in', 'out', 'speed', 'speedFrom', 'speedCut', 'duration', 'volumeDb'] as const) expect((sound!.item as ClipItem)[k]).toEqual(c[k])
    }
  },
  links({ r, seq, ids, go }) {
    go(r.chance(0.5) ? linkItems(seq, ids, { newId: idMaker() }) : unlinkItems(seq, ids))
  },
}

/** What moves markers; the others leave them where they are. */
const RIPPLES = new Set(['trimItems', 'rippleDelete', 'rippleDeleteLinked', 'closeGap', 'insertGap'])

/** A sequence to ask `drift` about, from where things are. */
const seqOf = (now: Map<string, Place>): Sequence => sequence(...new Set([...now.values()].map((p) => p.track)))

describe('random plans', () => {
  it('the generator makes what the plans must stand', () => {
    const seen = new Set<string>()
    for (let s = 0; s < 60; s++)
      for (const t of dressed(randomSequence(new Rand(s)), s).tracks) {
        if (t.locked) seen.add('locked')
        if (t.ripple === false) seen.add('stays')
        for (const i of t.items) {
          seen.add(i.type === 'scene' && i.in ? 'scene in' : i.type)
          if ((i.type === 'clip' || i.type === 'scene') && i.transition) seen.add('transition')
          if ((i.type === 'clip' || i.type === 'scene') && (i.fadeIn || i.fadeOut)) seen.add('fade')
          if (i.type !== 'clip') continue
          if (i.link) seen.add('link')
          if (i.linkedTo) seen.add('copy')
          if (i.speed !== undefined) seen.add(typeof i.speed !== 'number' ? 'ramp' : i.speed < 0 ? 'reverse' : 'speed')
          if (i.speedCut) seen.add('cut')
          if (i.asset === 'still') seen.add('still')
        }
      }
    expect([...seen].sort()).toEqual(['adjustment', 'blur', 'caption', 'clip', 'copy', 'cut', 'fade', 'link', 'locked', 'ramp', 'reverse', 'scene', 'scene in', 'speed', 'stays', 'still', 'transition'])
    expect(Object.keys(ASSETS)).toContain('still')
  })
  for (const [name, run] of Object.entries(planners))
    it(name, () => {
      let did = 0
      for (let s = ONLY ?? 0; s < (ONLY === undefined ? RUNS : ONLY + 1); s++) {
        const r = new Rand(s * 7919 + name.length)
        const seq = freeze(dressed(randomSequence(r), s))
        const was = places(seq)
        const all = [...was.keys()]
        const ids = r.chance(0.35) && all.length ? [r.pick(all)] : r.some(all, r.pick([0.1, 0.3, 0.8]))
        const open = new Set([...was].filter(([, p]) => !p.track.locked).map(([i]) => i))
        let ops: Op[] = []
        let to: number[] = []
        try {
          run({ r, seq, was, ids, open, go: (plan, gone = []) => ((ops = plan.ops), check(seq, plan, gone, (after) => (to = marks(after)))), marks: () => to })
          if (!RIPPLES.has(name)) expect(to).toEqual(marks(seq))
          if (!RIPPLES.has(name)) expect(ops.filter((o) => o.op === 'setComment')).toEqual([])
        } catch (e) {
          ;(e as Error).message = `seed ${s}: ${(e as Error).message}\nids ${JSON.stringify(ids)}\nops ${JSON.stringify(ops)}`
          throw e
        }
        if (ops.length) did++
      }
      // Enough runs must have something to do, or the test checks nothing.
      if (ONLY === undefined) expect(did).toBeGreaterThan(RUNS / 20)
    }, 5000 + RUNS * 20)
})
