// Cutting frames out of the video: what lies in them goes, what reaches over an edge is trimmed to it, what lies across is
// cut in two (a caption only gets shorter: its words are one line), and the gap closes. The closing is rippleDelete, so
// links, copies, markers, comments and "Follow cuts" follow its rules. Pure; a plan as in plan.ts. The Rust twin is
// ovs-project cut_range.rs; conformance/plan/cut-cases.json pins both.
import { applyOps, type Op, type OpState } from './ops.js'
import { rippleDelete, type IdMaker, type Plan, type Stop } from './plan.js'
import { cutWords } from './caption-words.js'
import { itemEnd, newId as randomId, type CaptionItem, type Item, type Sequence, type Track } from './schema.js'

/** Frames of the sequence, `end` not among them. */
export type Range = { start: number; end: number }

/** The ranges as whole frames, in order, those that overlap or touch made one, empty ones left out. */
export function mergeRanges(ranges: readonly Range[]): Range[] {
  const out: Range[] = []
  const whole = ranges.map((r) => ({ start: Math.max(0, Math.round(r.start)), end: Math.round(r.end) }))
  for (const r of whole.filter((x) => x.end > x.start).sort((a, b) => a.start - b.start)) {
    const last = out[out.length - 1]
    if (last && r.start <= last.end) last.end = Math.max(last.end, r.end)
    else out.push({ ...r })
  }
  return out
}

/** The tracks a cut goes through: those named, else every one that follows cuts. A locked one never does. */
export const cutTracks = (seq: Sequence, tracks?: readonly string[]): Track[] =>
  seq.tracks.filter((t) => !t.locked && (tracks ? tracks.includes(t.id) : t.ripple !== false))

const VIRTUAL = 'ovs:cut'
const PLANNER = { kind: 'agent', name: 'plan' } as const

/** The fade of a sound at a soft join, in frames. */
const SOFT = 1
/** How far a cut by the words moves an edge away from the words' own times, in seconds (Rust `cut_edges.rs`). */
const REACH = 0.15

/** Whether a cut by the words takes a caption: every word of it by its middle, or with no times of its words all but the
 *  bit that an edge moved by. */
function lineGoes(c: CaptionItem, start: number, end: number, reach: number): boolean {
  const inIt = (a: number, b: number) => (a + b) / 2 >= start && (a + b) / 2 < end
  if (c.words && c.words.length > 0) return c.words.every((w) => inIt(c.start + w.start, c.start + w.end))
  return inIt(c.start, itemEnd(c)) && start - c.start <= reach && itemEnd(c) - end <= reach
}

/**
 * Cuts the ranges out of every track the cut goes through. The other tracks stay as they are, as "Follow cuts" off keeps
 * them; only what belongs to something that moves goes along with it. All or nothing: a clip whose Subject-on-top copy is
 * on a locked track cannot be cut in two, and stops the whole plan (`locked`).
 * `soft`, for a cut by the words: the sound goes out and comes in over a frame on each side of the join, and a caption
 * whose words all go goes whole, though the edges lie a little off its own.
 */
export function cutRanges(state: OpState, sequence: string, ranges: readonly Range[], o: { tracks?: readonly string[]; newId?: IdMaker; soft?: boolean } = {}): Plan {
  const newId = o.newId ?? randomId
  const first = state.sequences.get(sequence)
  if (!first) return { ops: [] }
  const through = new Set(cutTracks(first, o.tracks).map((t) => t.id))
  const ops: Op[] = []
  let stopped: Stop | undefined
  let now = state
  const seq = () => now.sequences.get(sequence)!
  const make = (more: Op[]) => {
    if (!more.length) return
    const r = applyOps(now, more, PLANNER, new Map())
    if (!r.ok) throw new Error(`cutRanges: ${r.error.message}`)
    now = r.state
    ops.push(...more)
  }
  const inCut = () => seq().tracks.filter((t) => through.has(t.id))

  // From the last to the first, so that the frames of the ones before stay true.
  for (const { start, end } of mergeRanges(ranges).reverse()) {
    // In two at the start: what lies across the whole range. Splitting a clip splits its copies.
    const across = inCut().flatMap((t) => t.items.filter((i) => i.type !== 'caption' && i.start < start && itemEnd(i) > end))
    const ids = new Set(across.map((i) => i.id))
    const own = across.filter((i) => !(i.type === 'clip' && i.linkedTo !== undefined && i.linkedTo !== i.id && ids.has(i.linkedTo)))
    for (const i of own) {
      const held = seq().tracks.find((t) => t.locked && t.items.some((c) => c.type === 'clip' && c.linkedTo === i.id && itemEnd(c) > start))
      if (held) return { ops: [], stopped: { why: 'locked', track: held.id } }
    }
    make(own.map((i): Op => ({ op: 'splitItem', sequence, item: i.id, at: start, rightId: newId('i'), expect: i.version })))

    const inside: string[] = []
    const trims: Op[] = []
    /** The captions across: shorter by the frames that go, once what follows has moved. */
    const shorter: Op[] = []
    const trim = (i: Item, edge: 'start' | 'end', to: number): Op => ({ op: 'trimItem', sequence, item: i.id, edge, to, expect: i.version })
    for (const t of inCut())
      for (const i of t.items) {
        const e = itemEnd(i)
        if (e <= start || i.start >= end) continue
        if (o.soft && i.type === 'caption' && lineGoes(i, start, end, Math.round(REACH * now.project.fps))) {
          trims.push({ op: 'deleteItem', sequence, item: i.id, expect: i.version })
          continue
        }
        if (i.start < start) {
          trims.push(trim(i, 'end', start))
          if (e > end) {
            shorter.push({ op: 'trimItem', sequence, item: i.id, edge: 'end', to: e - (end - start) })
            if (i.type === 'caption' && i.words) shorter.push({ op: 'setItem', sequence, item: i.id, patch: { words: cutWords(i.words, start - i.start, end - i.start) } })
          }
        } else if (e > end) trims.push(trim(i, 'start', end))
        else inside.push(i.id)
      }
    make(trims)
    if (o.soft) {
      const [out, into] = [new Set(ids), new Set<string>()]
      for (const op of trims) if (op.op === 'trimItem') (op.edge === 'end' ? out : into).add(op.item)
      const heard = inCut().flatMap((t) => t.items.filter((i) => i.type === 'clip' && i.audio !== false && now.project.assets[i.asset]?.hasAudio === true))
      make(
        heard.flatMap((i): Op[] => {
          const patch = { ...(into.has(i.id) ? { soundFadeIn: SOFT } : {}), ...(out.has(i.id) ? { soundFadeOut: SOFT } : {}) }
          return Object.keys(patch).length > 0 ? [{ op: 'setItem', sequence, item: i.id, patch }] : []
        }),
      )
    }

    // A caption that is not there stands in for the range, so the gap is exactly it even where nothing ends at its edges.
    const cut: Item = { id: VIRTUAL, type: 'caption', version: 1, start, duration: end - start, text: '', style: 'default' }
    const tracks = seq().tracks.map((t): Track => {
      const { ripple: _, ...rest } = t
      return t.locked ? t : through.has(t.id) ? rest : { ...rest, ripple: false }
    })
    const plan = rippleDelete({ ...seq(), tracks: [...tracks, { id: VIRTUAL, kind: 'caption', name: '', muted: false, items: [cut] }] }, [...inside, VIRTUAL])
    stopped ??= plan.stopped
    make(plan.ops.filter((op) => !('item' in op && op.item === VIRTUAL)))
    make(shorter)
  }
  return { ops, ...(stopped ? { stopped } : {}) }
}

/** What a cut takes from one track: how many of its items go whole and how many get shorter. `state`: `cut`, the cut goes
 *  through it; `stays`, it could; `locked`, it cannot. */
export type CutPart = { track: string; whole: number; part: number; state: 'cut' | 'stays' | 'locked' }

/** What the cut takes, track by track (those with something in the ranges), for showing it before it is made. */
export function cutParts(seq: Sequence, ranges: readonly Range[], tracks?: readonly string[]): CutPart[] {
  const cuts = mergeRanges(ranges)
  const through = new Set(cutTracks(seq, tracks).map((t) => t.id))
  return seq.tracks.flatMap((t): CutPart[] => {
    let [whole, part] = [0, 0]
    for (const i of t.items) {
      const e = itemEnd(i)
      const hit = cuts.filter((c) => c.start < e && c.end > i.start)
      if (hit.some((c) => c.start <= i.start && c.end >= e)) whole++
      else if (hit.length) part++
    }
    return whole || part ? [{ track: t.id, whole, part, state: t.locked ? 'locked' : through.has(t.id) ? 'cut' : 'stays' }] : []
  })
}
