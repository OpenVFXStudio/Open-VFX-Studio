// Putting a new clip where the playhead is, among what lies there: `insert` pushes what follows on, `overwrite` takes the
// place of what is there. One plan of ops, made step by step on the sequence as the steps before leave it, so each step is
// one of the plans in plan.ts. The Rust twin is place.rs, both pinned by conformance/plan/plan-cases.json.
// Spec: Open-VFX-Studio-dev specs/2026-12-23-source-marks.md.
//
// - Insert: what runs through the place is split there on the track of the clip and on all unlocked ones that follow cuts, so
//   everything stays in step; captions stay whole. A clip and its sound are split together or not at all: the picture
//   decides, as in a ripple.
// - Overwrite: only the clip's own track, but what is linked to a picture goes or stays with it. A clip that brings no sound
//   leaves the sound that is there: a picture's own is taken out onto a sound track first.
import { applyOps, type Actor, type NewItem, type Op, type OpState } from './ops.js'
import { detachAudio, insertGap, withCopies, type IdMaker, type Plan, type Stop } from './plan.js'
import { itemEnd, newId as randomId, type ClipItem, type Item, type Sequence, type Track } from './schema.js'

export type PlaceMode = 'insert' | 'overwrite'
export type NewClip = Extract<NewItem, { type: 'clip' }>

const PLANNER: Actor = { kind: 'human', name: 'plan' }

/** A stop that leaves everything as it was. */
class Refused extends Error {
  constructor(readonly stop: Stop) {
    super(stop.why)
  }
}

/** The steps so far, and the sequence as they leave it. */
class Steps {
  readonly ops: Op[] = []
  stopped: Stop | undefined
  constructor(
    private state: OpState,
    private readonly id: string,
    private readonly track: string,
  ) {}
  get seq(): Sequence {
    return this.state.sequences.get(this.id)!
  }
  /** The track the clip goes on. */
  get row(): Track {
    return this.seq.tracks.find((t) => t.id === this.track)!
  }
  sounds(asset: string): boolean {
    const a = this.state.project.assets[asset]
    return a?.kind === 'video' && a.hasAudio
  }
  do(ops: readonly Op[], stopped?: Stop) {
    if (stopped) this.stopped ??= stopped
    if (!ops.length) return
    const r = applyOps(this.state, [...ops], PLANNER, new Map())
    if (!r.ok) throw new Refused({ why: 'collision', track: this.track })
    this.state = r.state
    this.ops.push(...ops)
  }
}

const inside = (i: Item, at: number): boolean => at > i.start && at < itemEnd(i)
const linkOf = (i: Item): string | undefined => (i.type === 'clip' ? i.link : undefined)
const all = (seq: Sequence): { t: Track; i: Item }[] => seq.tracks.flatMap((t) => t.items.map((i) => ({ t, i })))
/** A Subject-on-top copy is split and deleted with its original, by the ops themselves. */
const isCopy = (seq: Sequence, i: Item): boolean => i.type === 'clip' && i.linkedTo !== undefined && i.linkedTo !== i.id && all(seq).some((x) => x.i.id === i.linkedTo)

/** Splits at `at` the items `want` picks. One with a copy on a locked track stays whole; on the clip's own track nothing can
 *  be done then. What is linked to one that is split and begins later belongs to its second half. */
function splitAt(s: Steps, at: number, want: (t: Track, i: Item) => boolean, newId: IdMaker): void {
  const { seq } = s
  for (const { t, i } of all(seq)) {
    if (!inside(i, at) || t.locked || isCopy(seq, i) || !want(t, i)) continue
    const held = seq.tracks.find((x) => x.locked && x.items.some((c) => c.type === 'clip' && c.linkedTo === i.id && c.id !== i.id && itemEnd(c) > at))
    if (held) {
      const stop: Stop = { why: 'locked', track: held.id }
      if (t.id === s.row.id) throw new Refused(stop)
      s.stopped ??= stop
      continue
    }
    const rightId = newId('i')
    const link = linkOf(i)
    s.do([{ op: 'splitItem', sequence: seq.id, item: i.id, at, rightId, expect: i.version }])
    if (link === undefined || t.kind !== 'video') continue
    const right = all(s.seq).find((x) => x.i.id === rightId)!.i as ClipItem
    s.do(all(s.seq).flatMap(({ t: u, i: c }): Op[] => (linkOf(c) === link && c.start >= at && !u.locked && right.link !== undefined ? [{ op: 'setItem', sequence: seq.id, item: c.id, patch: { link: right.link }, expect: c.version }] : [])))
  }
}

function insert(s: Steps, clip: NewClip, newId: IdMaker): void {
  const { seq, row } = s
  const goes = (t: Track) => !t.locked && (t.id === row.id || t.ripple !== false)
  const rank = (t: Track) => (t.id === row.id ? 2 : 0) + (t.kind === 'video' ? 1 : 0)
  /** Of what is linked together, the item that decides: on the clip's own track, else a picture; the nearest of several. */
  const leadOf = (i: Item, link: string): Item | undefined => {
    const group = all(seq).filter((x) => linkOf(x.i) === link && goes(x.t))
    const best = Math.max(...group.map((x) => rank(x.t)))
    const first = group.find((x) => rank(x.t) === best)?.t
    return group.filter((x) => x.t === first).reduce<Item | undefined>((m, x) => (m && Math.abs(m.start - i.start) <= Math.abs(x.i.start - i.start) ? m : x.i), undefined)
  }
  splitAt(
    s,
    clip.start,
    (t, i) => {
      if (i.type === 'caption') return false
      const link = linkOf(i)
      const lead = link === undefined ? undefined : leadOf(i, link)
      return link === undefined ? goes(t) : lead !== undefined && inside(lead, clip.start)
    },
    newId,
  )
  const gap = insertGap(s.seq, clip.start, lengthOf(clip), { on: row.id })
  s.do(gap.ops, gap.stopped)
}

function overwrite(s: Steps, clip: NewClip, linked: boolean, newId: IdMaker): void {
  const [from, to] = [clip.start, clip.start + lengthOf(clip)]
  const picture = s.row.kind === 'video'
  const sounds = picture && clip.audio !== false && s.sounds(clip.asset)
  const hits = (t: Track) => t.items.filter((i) => i.start < to && itemEnd(i) > from)
  for (const at of [from, to]) {
    // The sound of a picture is cut where it is, also when it stays: each piece keeps its own.
    const links = new Set(picture && linked ? hits(s.row).filter((i) => inside(i, at)).flatMap((i) => linkOf(i) ?? []) : [])
    splitAt(s, at, (t, i) => t.id === s.row.id || links.has(linkOf(i) ?? ''), newId)
  }
  const gone = hits(s.row)
  if (!gone.length) return
  const links = new Set(picture && linked ? gone.flatMap((i) => linkOf(i) ?? []) : [])
  let alone = all(s.seq).filter(({ t, i }) => t.id !== s.row.id && links.has(linkOf(i) ?? '') && i.start >= from && itemEnd(i) <= to)
  const ids = gone.map((i) => i.id)
  if (sounds) {
    const held = alone.find((x) => x.t.locked)
    if (held) s.stopped ??= { why: 'locked', track: held.t.id }
    ids.push(...alone.filter((x) => !x.t.locked).map((x) => x.i.id))
    alone = []
  } else if (picture) {
    const out = detachAudio(s.seq, ids, (a) => s.sounds(a), { newId })
    s.do(out.ops, out.stopped)
    const ofOwn = new Set([...out.created, ...alone.filter((x) => !x.t.locked).map((x) => x.i.id)])
    alone = all(s.seq).filter((x) => ofOwn.has(x.i.id))
  }
  const goes = new Set(withCopies(s.seq, ids))
  const found = all(s.seq).filter((x) => goes.has(x.i.id))
  const held = found.find((x) => x.t.locked)
  if (held) s.stopped ??= { why: 'locked', track: held.t.id }
  s.do(found.filter((x) => !x.t.locked).map(({ i }): Op => ({ op: 'deleteItem', sequence: s.seq.id, item: i.id, expect: i.version })))
  // Sound whose picture is gone belongs to nothing any more.
  s.do(alone.map(({ i }): Op => ({ op: 'setItem', sequence: s.seq.id, item: i.id, patch: { link: null }, expect: i.version })))
}

const lengthOf = (clip: NewClip): number => itemEnd({ ...clip, id: '', version: 1 } as Item) - clip.start

/**
 * Puts `clip` on `track` at its `start`. `linked` (as the linking switch): overwriting a picture takes its linked sound along.
 * Nothing at all is done when the track is locked, or when something that cannot be split there is in the way. `created` holds the clip's id. The ids are made in
 * this order: the second halves in the sequence's order, sounds taken out, the clip.
 */
export function placeClip(state: OpState, sequence: string, track: string, clip: NewClip, mode: PlaceMode, o: { linked?: boolean; newId?: IdMaker } = {}): Plan & { created: string[] } {
  const newId = o.newId ?? randomId
  const s = new Steps(state, sequence, track)
  if (s.row.locked) return { ops: [], stopped: { why: 'locked', track }, created: [] }
  try {
    if (mode === 'insert') insert(s, clip, newId)
    else overwrite(s, clip, o.linked !== false, newId)
    const id = newId('i')
    s.do([{ op: 'addItem', sequence, track, item: { ...clip, id } }])
    return { ops: s.ops, ...(s.stopped ? { stopped: s.stopped } : {}), created: [id] }
  } catch (e) {
    if (e instanceof Refused) return { ops: [], stopped: e.stop, created: [] }
    throw e
  }
}
