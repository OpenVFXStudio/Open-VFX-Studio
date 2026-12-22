// Runs one conformance case through the TypeScript implementation and returns what the case file's
// `expect` must contain. Used by scripts/gen-conformance.ts (to write expectations) and by
// conformance.test.ts (to check the committed files). Everything in and out is plain JSON data.
import { applyOps, History, type Actor, type ClipItem, type Item, type Op, type OpState, type Project, type Sequence } from '../src/index.js'
import { cutLook, heldFrames, rampGain, rampOpacity, sequenceCuts, type CutLook, type CutSettings, type Ramp } from '../src/cuts.js'
import { valueAt, type Keyed } from '../src/keys.js'
import { layerLevels } from '../src/levels.js'
import { resolveTimeline, type Layer } from '../src/resolve.js'
import { isReverse, keyFrameAt, keyTime, shownFrame, shownRange, speedLength, timelineOfKey, withSpeed, type SpeedMap } from '../src/timemap.js'
import { layerPagePropsAt, layerShapesAt, layerValuesAt, type FrameValues, type PageProps } from '../src/values.js'

export type WireState = { project: Project; sequences: Sequence[] }
export type Json = null | boolean | number | string | Json[] | { [k: string]: Json }

export type OpsCase = {
  name: string
  state: WireState
  actor: Actor
  /** itemId -> holder; absent = no locks. */
  locks?: Record<string, Actor>
  ops: Op[]
  /** Big states: expect itemCounts + these items instead of the whole resulting state. */
  probe?: { items: string[] }
  expect: Record<string, Json>
}

export type HistoryCase = {
  name: string
  state: WireState
  history: { entries: unknown[]; runs: unknown[] }
  target: { runId: string } | { entryId: string }
  force: boolean
  /** Pass the current state to undoPlan (R35 non-item guards). The core always does. */
  withState: boolean
  expect: Record<string, Json>
}

export type ResolveCase = {
  name: string
  project: Project
  sequences: Sequence[]
  sequence: string
  range: { start: number; end: number }
  projectDir: string
  expect: Record<string, Json>
}

export type ScalarCase = { name: string; keyed: Keyed; frames: number[]; expect: { values: number[] } }

/** A tone in a channel of a source: `hz` a multiple of 100, so 10 ms of it are whole cycles. */
export type Tone = { hz: number; amp: number }
export type LevelsCase = {
  name: string
  project: Project
  sequences: Sequence[]
  sequence: string
  /** The sound of each asset: a tone in each of its channels (one or two), its own `hz` each. */
  sources: Record<string, Tone[]>
  /** The render's chunks, in seconds. */
  chunkSec: number
  /** Decibels the measured level may be off by. */
  tolerance: number
  /** Where to measure: 10 ms from the start of each of these frames. */
  frames: number[]
  /** What the ducked tracks do, by sequence and track: the render works this line out from the files itself. */
  ducking?: Record<string, Record<string, Array<[number, number]>>>
  expect: { levels: Array<{ frame: number; hz: number; left: number; right: number }> }
}

/** conformance/sound/levels.json: how loud each tone is on each side at each frame, as the preview plays it. */
export function runLevelsCase(c: Omit<LevelsCase, 'expect'>): LevelsCase['expect'] {
  const layers = resolveTimeline(c.project, new Map(c.sequences.map((s) => [s.id, s])), c.sequence, { start: 0, end: Math.max(...c.frames) + 1 })
  const levels: LevelsCase['expect']['levels'] = []
  for (const frame of c.frames) {
    // The middle of the 10 ms.
    const at = frame + 0.005 * c.project.fps
    for (const [assetId, tones] of Object.entries(c.sources)) {
      const heard = layers.filter((l) => l.kind === 'audio' && frame >= l.start && frame < l.end && (l.source as { assetId?: string }).assetId === assetId)
      tones.forEach(({ hz, amp }, ch) => {
        let [left, right] = [0, 0]
        for (const l of heard) {
          const [a, b, x, y] = layerLevels(l, at, tones.length, (s, t) => c.ducking?.[s]?.[t])
          const one = tones.length === 1
          left += amp * (one ? a + b : ch === 0 ? a : b)
          right += amp * (one ? x + y : ch === 0 ? x : y)
        }
        const six = (v: number) => Math.round(v * 1e6) / 1e6
        levels.push({ frame, hz, left: six(left), right: six(right) })
      })
    }
  }
  return { levels }
}

/** conformance/keys/scalar.json: the value of a keyed number at each frame (exact f64). */
export function runScalarCase(c: Omit<ScalarCase, 'expect'>): { values: number[] } {
  return { values: c.frames.map((f) => valueAt(c.keyed, f)) }
}

export type TimeMapCase = {
  name: string
  map: SpeedMap
  /** Query frames from the clip's start; may be fractional. */
  frames: number[]
  /** The clip's length, for `range` and `timeline`. */
  len: number
  /** Source frames to pass, for `length`. */
  source: number
  /** Source frames of source-time keys, for `timeline`. */
  keys: number[]
  expect: {
    keyTimes: number[]
    shown: number[]
    keyFrames: number[]
    length: number
    range: { in: number; out: number }
    timeline: (number | null)[]
  }
}

/** conformance/keys/timemap.json: the clip speed time map (exact f64). */
export function runTimeMapCase(c: Omit<TimeMapCase, 'expect'>): TimeMapCase['expect'] {
  const rev = isReverse(c.map.speed)
  return {
    keyTimes: c.frames.map((t) => keyTime(c.map, t)),
    shown: c.frames.map((t) => shownFrame(rev, keyTime(c.map, t))),
    keyFrames: c.frames.map((t) => keyFrameAt(c.map, t)),
    length: speedLength(c.map, c.source),
    range: shownRange(c.map, c.len),
    timeline: c.keys.map((f) => timelineOfKey(c.map, c.len, f)),
  }
}

/** conformance/keys/timemap.json, the cases with a `clip`: a clip put at a new speed (`withSpeed`, the Rust
 *  `try_with_speed`), with the room before the next item (null for none). A speed it refuses expects `{ error: true }`. */
export type WithSpeedCase = { name: string; clip: ClipItem; speed: Keyed; room: number | null; expect: { clip: ClipItem } | { error: true } }

export function runWithSpeedCase(c: Omit<WithSpeedCase, 'expect'>): WithSpeedCase['expect'] {
  try {
    return { clip: jsonify(withSpeed(structuredClone(c.clip), structuredClone(c.speed), c.room)) as ClipItem }
  } catch {
    return { error: true }
  }
}

/** `pages`: a layer with page effects (stage 3) also expects each page's props at each frame (`layerPagePropsAt`). */
export type ValuesCase = { name: string; layer: Layer; frames: number[]; expect: { values: FrameValues[]; pages?: PageProps[][]; /** x, y, w, h, rotation, feather, inverted (1) of each drawn mask. */ shapes?: number[][][] } }

/** conformance/keys/values.json: a resolved layer's plain numbers at each frame (exact f64; frames may be fractional). */
export function runValuesCase(c: Omit<ValuesCase, 'expect'>): ValuesCase['expect'] {
  const values = c.frames.map((f) => layerValuesAt(structuredClone(c.layer), f))
  if (c.layer.shapes) return { values, shapes: c.frames.map((f) => layerShapesAt(structuredClone(c.layer), f).map((s) => [s.x, s.y, s.w, s.h, s.rotation, s.feather, s.invert ? 1 : 0])) }
  if (c.layer.pages === undefined) return { values }
  return { values, pages: c.frames.map((f) => layerPagePropsAt(structuredClone(c.layer), f)) }
}

/** conformance/keys/cuts.json: transitions and fades (cuts.ts), one of four questions a case. */
export type CutsCase = { name: string } & (
  | { kind: string; settings?: CutSettings; at: number[]; frame?: number; expect: { looks: CutLook[] } }
  | { ramps: Ramp[]; frames: number[]; expect: { opacity: number[]; gain: number[] } }
  | { layer: Layer; frames: number[]; expect: { values: FrameValues[] } }
  | { project: Project; sequence: Sequence; expect: { cuts: Array<{ from: string; to: string; start: number; at: number; end: number; held: { from: number; to: number } }> } }
)

export function runCutsCase(c: Omit<CutsCase, 'expect'>): Json {
  const q = structuredClone(c) as CutsCase
  if ('kind' in q) return jsonify({ looks: q.at.map((p) => cutLook(q.kind, q.settings, p, q.frame)) })
  if ('ramps' in q) return jsonify({ opacity: q.frames.map((f) => rampOpacity(q.ramps, f)), gain: q.frames.map((f) => rampGain(q.ramps, f)) })
  if ('layer' in q) return jsonify({ values: q.frames.map((f) => layerValuesAt(q.layer, f)) })
  const cuts = [...sequenceCuts(q.sequence).values()]
  return jsonify({ cuts: cuts.map((x) => ({ from: x.from.id, to: x.to.id, start: x.start, at: x.at, end: x.end, held: heldFrames(q.project, x) })) })
}

/** Applies undo plans as this actor; irrelevant to results (no locks) but fixed for determinism. */
export const UNDO_ACTOR: Actor = { kind: 'human', name: 'josh' }

export const toOpState = (w: WireState): OpState => {
  const c = structuredClone(w)
  return { project: c.project, sequences: new Map(c.sequences.map((s) => [s.id, s])) }
}
export const toWire = (s: OpState): WireState => ({ project: s.project, sequences: [...s.sequences.values()] })

/** Drops `undefined`, the one thing JSON cannot carry. */
export const jsonify = <T>(x: T): Json => JSON.parse(JSON.stringify(x)) as Json

function probeOf(state: OpState, items: string[]): Record<string, Json> {
  const itemCounts: Record<string, number> = {}
  const found: Record<string, Item> = {}
  const want = new Set(items)
  for (const s of state.sequences.values())
    for (const t of s.tracks) {
      itemCounts[`${s.id}/${t.id}`] = t.items.length
      for (const it of t.items) if (want.has(it.id)) found[it.id] = it
    }
  return jsonify({ itemCounts, items: found }) as Record<string, Json>
}

export function runOpsCase(c: Omit<OpsCase, 'expect'>): Record<string, Json> {
  const state = toOpState(c.state)
  const locks = new Map(Object.entries(structuredClone(c.locks ?? {})))
  const r = applyOps(state, structuredClone(c.ops), structuredClone(c.actor), locks)
  if (!r.ok) return jsonify({ error: r.error.item === undefined ? { code: r.error.code } : { code: r.error.code, item: r.error.item } }) as Record<string, Json>
  const out: Record<string, unknown> = {}
  if (c.probe) Object.assign(out, probeOf(r.state, c.probe.items))
  else out.state = toWire(r.state)
  out.inverse = r.inverse
  out.touched = r.touched
  out.dirtySequences = r.dirtySequences
  return jsonify(out) as Record<string, Json>
}

export function runHistoryCase(c: Omit<HistoryCase, 'expect'>): Record<string, Json> {
  const state = toOpState(c.state)
  const versions = new Map<string, number>()
  for (const seq of state.sequences.values()) for (const t of seq.tracks) for (const it of t.items) versions.set(it.id, it.version)
  const h = new History(structuredClone(c.history.entries) as never, structuredClone(c.history.runs) as never)
  let plan
  try {
    plan = h.undoPlan(structuredClone(c.target), (id) => versions.get(id), c.withState ? state : undefined)
  } catch {
    return { throws: true }
  }
  // Same decision the core's undo makes: conflicts without force apply nothing.
  const applied = plan.conflicts.length === 0 || c.force
  const out: Record<string, unknown> = { ops: plan.ops, conflicts: plan.conflicts, applied }
  if (!applied) return jsonify({ ...out, undone: 0, markedUndone: [], state: toWire(state) }) as Record<string, Json>
  out.undone = plan.ops.reduce((n, op) => n + (op.op === 'restoreItems' ? op.items.length : 0), 0)
  out.markedUndone = h.markUndone(c.target).map((e) => e.id)
  if (plan.ops.length === 0) return jsonify({ ...out, state: toWire(state) }) as Record<string, Json>
  const r = applyOps(state, plan.ops, UNDO_ACTOR, new Map())
  if (!r.ok) {
    const { markedUndone: _m, undone: _u, ...rest } = out
    return jsonify({ ...rest, error: r.error.item === undefined ? { code: r.error.code } : { code: r.error.code, item: r.error.item } }) as Record<string, Json>
  }
  return jsonify({ ...out, inverse: r.inverse, touched: r.touched, state: toWire(r.state) }) as Record<string, Json>
}

export function runResolveCase(c: Omit<ResolveCase, 'expect'>): Record<string, Json> {
  const seqs = new Map(structuredClone(c.sequences).map((s) => [s.id, s]))
  try {
    const layers = resolveTimeline(structuredClone(c.project), seqs, c.sequence, { ...c.range }, c.projectDir)
    return jsonify({ layers }) as Record<string, Json>
  } catch (e) {
    return jsonify({ error: { code: (e as { code?: string }).code ?? 'Unknown' } }) as Record<string, Json>
  }
}
