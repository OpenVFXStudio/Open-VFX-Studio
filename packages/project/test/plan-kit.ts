// Shared by the plan tests and scripts/gen-plan-cases.ts: building sequences, applying plans, calling a planner by name.
import {
  applyOps,
  closeGap,
  copyItems,
  detachAudio,
  duplicateItems,
  insertGap,
  itemEnd,
  moveItems,
  pasteSettings,
  placeClip,
  replaceClip,
  rippleDelete,
  settingsFrom,
  type Actor,
  type Asset,
  type Item,
  type NewClip,
  type Op,
  type OpState,
  type PlaceMode,
  type Plan,
  type Project,
  type Replaced,
  type Sequence,
  type Setting,
  type Stop,
  type Track,
} from '../src/index.js'
import { toOpState, toWire, type WireState } from './conformance-runner.js'

export const human: Actor = { kind: 'human', name: 'josh' }
export const TR = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }

export const asset = (id: string, durationFrames: number, over: Partial<Asset> = {}): Asset => ({
  id, path: `media/${id}.mp4`, kind: 'video', durationFrames, srcFps: 30, width: 1920, height: 1080, hasAudio: true, vfr: false, proxy: null, meta: {}, ...over,
})

export const ASSETS: Record<string, Asset> = {
  a1: asset('a1', 1000),
  silent: asset('silent', 1000, { hasAudio: false }),
  song: asset('song', 5000, { kind: 'audio', width: null, height: null }),
  still: asset('still', 0, { kind: 'image', hasAudio: false }),
}

type Over = Record<string, unknown>
/** A clip on [start, end) showing its source from `in` (100). */
export const clip = (id: string, start: number, end: number, over: Over = {}): Item => {
  const from = (over.in as number | undefined) ?? 100
  return { id, type: 'clip', version: 1, asset: 'a1', start, in: from, out: from + end - start, volumeDb: 0, transform: { ...TR }, ...over } as Item
}
export const cap = (id: string, start: number, end: number): Item => ({ id, type: 'caption', version: 1, start, duration: end - start, text: id, style: 'default' })
/** A caption with the times of its words, counted from its start. */
export const capWords = (id: string, start: number, end: number, words: readonly [text: string, start: number, end: number][]): Item =>
  ({ ...cap(id, start, end), text: words.map((w) => w[0]).join(''), words: words.map(([text, start, end]) => ({ text, start, end })) }) as Item
export const scene = (id: string, start: number, end: number, from?: number): Item => ({
  id, type: 'scene', version: 1, src: 'scenes/a.tsx', start, ...(from ? { in: from } : {}), duration: end - start, props: {}, transform: { ...TR },
})
export const track = (id: string, kind: Track['kind'], items: Item[] = [], over: Partial<Track> = {}): Track => ({ id, kind, name: id.toUpperCase(), muted: false, ...over, items })

export const sequence = (...tracks: Track[]): Sequence => ({ id: 'q1', name: 'Main', tracks, markers: [], comments: [] })
/** The sequence with a marker at each of these frames: m0, m1, ... */
export const marked = (seq: Sequence, ...frames: number[]): Sequence => ({
  ...seq,
  markers: frames.map((at, i) => ({ id: `m${i}`, at, label: `from ${at}`, kind: i % 2 ? ('chapter' as const) : ('marker' as const) })),
})
/** Where the markers are. */
export const marks = (seq: Sequence): number[] => seq.markers.map((m) => m.at)
/** The sequence with a review comment at each of these frames: n0, n1, ... (every other one resolved). */
export const commented = (seq: Sequence, ...frames: number[]): Sequence => ({
  ...seq,
  comments: frames.map((at, i) => ({
    id: `n${i}`, at, region: null, drawing: null, itemIds: [], text: `from ${at}`, screenshot: null, author: 'josh',
    ...(i % 2 ? { status: 'resolved' as const, resolution: 'done' } : { status: 'pending' as const, resolution: null }),
    createdAt: '2026-12-22T00:00:00.000Z',
  })),
})
/** Where the comments are. */
export const notes = (seq: Sequence): number[] => seq.comments.map((c) => c.at)

export const projectOf = (assets: Record<string, Asset> = ASSETS): Project => ({
  schema: 1, id: 'p1', name: 'Plans', fps: 30, width: 1920, height: 1080, sampleRate: 48000, mainSequence: 'q1', sequenceIds: ['q1'], assets, settings: { loudnessLufs: -14 },
})
export const stateOf = (seq: Sequence): OpState => ({ project: projectOf(), sequences: new Map([[seq.id, seq]]) })

export const sourceFrames = (id: string): number | undefined => (ASSETS[id] === undefined || ASSETS[id]!.kind === 'image' ? undefined : ASSETS[id]!.durationFrames)
/** What detachAudio may take the sound of. */
export const hasSound = (id: string): boolean => ASSETS[id]?.kind === 'video' && ASSETS[id]!.hasAudio

/** The sequence after the plan's ops, through the real applyOps; throws when they are refused. */
export function applied(seq: Sequence, plan: { ops: Op[] }): Sequence {
  const r = applyOps(stateOf(seq), plan.ops, human, new Map())
  if (!r.ok) throw new Error(`${r.error.code}: ${r.error.message}`)
  return r.state.sequences.get(seq.id)!
}

/** `{ v1: 'a 0-10, b 10-20' }`: where everything is. */
export const view = (seq: Sequence): Record<string, string> => Object.fromEntries(seq.tracks.map((t) => [t.id, t.items.map((i) => `${i.id} ${i.start}-${itemEnd(i)}`).join(', ')]))

export const find = (seq: Sequence, id: string): Item => {
  for (const t of seq.tracks) for (const i of t.items) if (i.id === id) return i
  throw new Error(`no item ${id}`)
}

/** Ids counted from 1 over all prefixes: i-1, l-2, t-3… */
export const idMaker = (): ((prefix: string) => string) => {
  let n = 0
  return (prefix) => `${prefix}-${++n}`
}

// conformance/plan/plan-cases.json --------------------------------------------------------------------------------------

export type PlanCall =
  | { fn: 'rippleDelete'; items: string[] }
  | { fn: 'closeGap'; track: string; at: number }
  | { fn: 'insertGap'; at: number; length: number; tracks?: string[] }
  | { fn: 'detachAudio'; items: string[] }
  | { fn: 'duplicateItems'; items: string[] }
  | { fn: 'placeClip'; track: string; clip: NewClip; mode: PlaceMode; linked?: boolean }
  /** `from` copied and its settings put on `items`; `at`: the playhead then, counted from the first one's start. */
  | { fn: 'pasteSettings'; from: string[]; items: string[]; what: Setting[]; keys: boolean; at?: number }
  /** `asset` put in `item`; `said`: what the plan tells beside its ops. */
  | { fn: 'replaceClip'; item: string; asset: string; linked?: boolean; from?: number; short?: 'cut' | 'slow' }
  | { fn: 'moveItems'; items: string[]; delta: number; trackDelta: number; kind?: Track['kind']; keepTracks?: boolean }

export type PlanCase = {
  name: string
  state: WireState
  sequence: string
  call: PlanCall
  expect: { state: WireState; stopped: Stop | null; created?: string[]; said?: Said }
}

type Said = Omit<Replaced, 'ops' | 'stopped'>
function runCall(state: OpState, seq: Sequence, call: PlanCall, assets: Record<string, Asset>): Plan & { created?: string[]; said?: Said } {
  const newId = idMaker()
  switch (call.fn) {
    case 'rippleDelete':
      return rippleDelete(seq, call.items)
    case 'closeGap':
      return closeGap(seq, call.track, call.at)
    case 'insertGap':
      return insertGap(seq, call.at, call.length, call.tracks ? { tracks: call.tracks } : undefined)
    case 'detachAudio':
      return detachAudio(seq, call.items, (a) => assets[a]?.kind === 'video' && assets[a]!.hasAudio, { newId })
    case 'duplicateItems':
      return duplicateItems(seq, call.items, { newId })
    case 'placeClip':
      return placeClip(state, seq.id, call.track, call.clip, call.mode, { newId, ...(call.linked === undefined ? {} : { linked: call.linked }) })
    case 'pasteSettings':
      return pasteSettings(seq, settingsFrom(copyItems(seq, call.from), call.at), call.items, { what: call.what, keys: call.keys, asset: (a) => assets[a] })
    case 'replaceClip': {
      const { fn: _fn, item, asset, ...o } = call
      const { ops, stopped, ...said } = replaceClip(seq, item, assets[asset]!, { ...o, assets: (a) => assets[a] })
      return { ops, ...(stopped ? { stopped } : {}), said }
    }
    case 'moveItems': {
      const { fn: _fn, items, ...o } = call
      return moveItems(seq, items, { ...o, newId })
    }
  }
}

/** Runs a case through the planner and the real applyOps. */
export function runPlanCase(c: Omit<PlanCase, 'expect'>): PlanCase['expect'] {
  const state = toOpState(c.state)
  const plan = runCall(state, state.sequences.get(c.sequence)!, c.call, c.state.project.assets)
  const r = applyOps(state, plan.ops, human, new Map())
  if (!r.ok) throw new Error(`${c.name}: ${r.error.code}: ${r.error.message}`)
  return { state: toWire(r.state), stopped: plan.stopped ?? null, ...(plan.created ? { created: plan.created } : {}), ...(plan.said ? { said: plan.said } : {}) }
}
