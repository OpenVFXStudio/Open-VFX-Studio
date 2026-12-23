// Generates the language-neutral conformance corpus in conformance/{ops,history,resolve}/*.json by running
// every scenario through the TypeScript implementation. See conformance/README.md for the formats.
//
//   pnpm exec tsx scripts/gen-conformance.ts          (writes the files; re-running must leave `git diff` empty)
//
// Determinism: every id, timestamp and actor is spelled out below, and Math.random / Date.now are poisoned while
// cases are built, so an op that would invent an id (or a timestamp) fails loudly instead of leaking noise.
import { mkdirSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { applyOps, History, type Actor, type Asset, type Entry, type Item, type Op, type OpState, type Project, type Run, type Sequence } from '../packages/project/src/index.js'
import { gradeAt, gradeTable, type GradeFields } from '../packages/project/src/grade.js'
import { pickAt, pickAxes, pickLevel, pickTable, type PickFields } from '../packages/project/src/pick.js'
import { resolveTimeline, type Layer } from '../packages/project/src/resolve.js'
import { shownRange, speedLength, withShownRange, withSpeed } from '../packages/project/src/timemap.js'
import type { ClipItem } from '../packages/project/src/schema.js'
import type { Handle, Keyed } from '../packages/project/src/keys.js'
import {
  jsonify,
  runCutsCase,
  type CutsCase,
  runHistoryCase,
  runLevelsCase,
  runOpsCase,
  runResolveCase,
  runScalarCase,
  runTimeMapCase,
  runWithSpeedCase,
  runValuesCase,
  toOpState,
  toWire,
  type HistoryCase,
  type Json,
  type LevelsCase,
  type OpsCase,
  type ResolveCase,
  type ScalarCase,
  type TimeMapCase,
  type WithSpeedCase,
  type ValuesCase,
  type WireState,
} from '../packages/project/test/conformance-runner.js'

const OUT = join(dirname(fileURLToPath(import.meta.url)), '..', 'conformance')

// ---------------------------------------------------------------------------------------------------------------
// fixtures

const human: Actor = { kind: 'human', name: 'josh' }
const agent: Actor = { kind: 'agent', name: 'claude' }
const other: Actor = { kind: 'human', name: 'someone-else' }
const TR = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }

function asset(id: string, durationFrames: number, over: Partial<Asset> = {}): Asset {
  return { id, path: `media/${id}.mp4`, kind: 'video', durationFrames, srcFps: 30, width: 1920, height: 1080, hasAudio: true, vfr: false, proxy: null, meta: {}, ...over }
}

function clip(id: string, start: number, inF: number, out: number, assetId = 'a1') {
  return { id, type: 'clip' as const, asset: assetId, start, in: inF, out, volumeDb: 0, transform: { ...TR } }
}
const caption = (id: string, start: number, duration: number, text = 'hello') => ({ id, type: 'caption' as const, start, duration, text, style: 'default' })
const scene = (id: string, start: number, duration: number) => ({ id, type: 'scene' as const, src: 'scenes/a.tsx', start, duration, props: { title: 'hi' }, transform: { ...TR } })

const V1 = 't-v1'
const A1 = 't-a1'
const CC = 't-cc'
const SEQ = 'q1'

function emptyState(): WireState {
  const sequence: Sequence = {
    id: SEQ,
    name: 'Main',
    tracks: [
      { id: V1, kind: 'video', name: 'V1', muted: false, items: [] },
      { id: A1, kind: 'audio', name: 'A1', muted: false, items: [] },
      { id: CC, kind: 'caption', name: 'CC', muted: false, items: [] },
    ],
    markers: [],
    comments: [],
  }
  const project: Project = {
    schema: 1,
    id: 'p1',
    name: 'Demo',
    fps: 30,
    width: 1920,
    height: 1080,
    sampleRate: 48000,
    mainSequence: SEQ,
    sequenceIds: [SEQ],
    assets: { a1: asset('a1', 300) },
    settings: { loudnessLufs: -14 },
  }
  return { project, sequences: [sequence] }
}

/** Applies ops to build a starting state; a failure here is a bug in this script. */
function build(w: WireState, ops: Op[], actor: Actor = human): WireState {
  const r = applyOps(toOpState(w), structuredClone(ops), actor, new Map())
  if (!r.ok) throw new Error(`fixture failed: ${r.error.code}: ${r.error.message}`)
  return toWire(r.state)
}

/** c1 [0,30), c2 [30,60) on V1, both version 1. */
const twoClips = (): WireState => build(emptyState(), [
  { op: 'addItem', sequence: SEQ, track: V1, item: clip('c1', 0, 0, 30) },
  { op: 'addItem', sequence: SEQ, track: V1, item: clip('c2', 30, 30, 60) },
])

const comment = (id: string, over: Record<string, unknown> = {}) => ({
  id,
  at: 10,
  region: null,
  drawing: null,
  itemIds: ['c1'],
  text: 'tighten this',
  screenshot: null,
  author: 'josh',
  status: 'pending' as const,
  resolution: null,
  createdAt: '2026-12-06T00:00:00.000Z',
  ...over,
})

const emptySeq = (id: string, name = id): Sequence => ({ id, name, tracks: [], markers: [], comments: [] })

/** twoClips + comment m1, caption k, an unused asset a9, an empty sequence q9 and marker mk0. */
const rich = (): WireState =>
  build(twoClips(), [
    { op: 'addComment', sequence: SEQ, comment: comment('m1') },
    { op: 'addItem', sequence: SEQ, track: CC, item: caption('k', 0, 30) },
    { op: 'addAsset', asset: asset('a9', 60) },
    { op: 'addSequence', sequence: emptySeq('q9') },
    { op: 'addMarker', sequence: SEQ, marker: { id: 'mk0', at: 3, label: 'start', kind: 'marker' } },
  ])

/** twoClips + a child sequence that holds a clip. */
const filled = (): WireState =>
  build(twoClips(), [
    { op: 'addSequence', sequence: { id: 'q-child', name: 'Child', tracks: [{ id: 'ct1', kind: 'video', name: 'V1', muted: false, items: [] }], markers: [], comments: [comment('mc')] } },
    { op: 'addItem', sequence: 'q-child', track: 'ct1', item: clip('inner', 0, 0, 60) },
  ])

/** twoClips + a child sequence and one item of every type (scene, caption, nested sequence). */
const mixed = (): WireState =>
  build(twoClips(), [
    { op: 'addSequence', sequence: { id: 'q-child', name: 'Child', tracks: [{ id: 'ct1', kind: 'video', name: 'V1', muted: false, items: [] }], markers: [], comments: [] } },
    { op: 'addItem', sequence: SEQ, track: V1, item: scene('s1', 100, 40) },
    { op: 'addItem', sequence: SEQ, track: V1, item: { id: 'n1', type: 'sequence', start: 200, sequence: 'q-child', in: 10, out: 70 } },
    { op: 'addItem', sequence: SEQ, track: CC, item: caption('k1', 0, 30) },
  ])

// ---------------------------------------------------------------------------------------------------------------
// collection

type Want = 'ok' | 'StaleVersion' | 'Locked' | 'Overlap' | 'NotFound' | 'Invalid'
const opsFiles = new Map<string, OpsCase[]>()
const histFiles = new Map<string, HistoryCase[]>()
const resFiles = new Map<string, ResolveCase[]>()
const scalarFiles = new Map<string, Array<ScalarCase | ValuesCase | TimeMapCase | WithSpeedCase | CutsCase>>()
const names = new Set<string>()

function uniq(kind: string, name: string) {
  const key = `${kind}:${name}`
  if (names.has(key)) throw new Error(`duplicate case name ${key}`)
  names.add(key)
}

type OpsOpts = { actor?: Actor; locks?: Record<string, Actor>; probe?: string[]; want?: Want }

/** Adds an ops case; returns it so a follow-up case can chain from its result. */
function ops(file: string, name: string, state: WireState, list: Op[], o: OpsOpts = {}): OpsCase {
  uniq('ops', name)
  const input = {
    name,
    state: structuredClone(state),
    actor: o.actor ?? human,
    ...(o.locks ? { locks: o.locks } : {}),
    ops: structuredClone(list),
    ...(o.probe ? { probe: { items: o.probe } } : {}),
  }
  const expect = runOpsCase(input)
  const got = 'error' in expect ? (expect.error as { code: string }).code : 'ok'
  const want = o.want ?? 'ok'
  if (got !== want) throw new Error(`case "${name}": wanted ${want}, got ${got} ${JSON.stringify(expect).slice(0, 300)}`)
  const c: OpsCase = { ...input, expect }
  const arr = opsFiles.get(file) ?? []
  arr.push(c)
  opsFiles.set(file, arr)
  return c
}

/** The state a successful case ended in. */
const after = (c: OpsCase): WireState => c.expect.state as unknown as WireState
const inverseOf = (c: OpsCase): Op[] => c.expect.inverse as unknown as Op[]

function hist(file: string, name: string, w: World, target: HistoryCase['target'], o: { force?: boolean; withState?: boolean; check?: (e: Record<string, Json>) => void } = {}): HistoryCase {
  uniq('history', name)
  const snap = w.snapshot()
  const input = { name, state: snap.state, history: snap.history, target, force: o.force ?? false, withState: o.withState ?? true }
  const expect = runHistoryCase(input)
  o.check?.(expect)
  const c: HistoryCase = { ...input, expect }
  const arr = histFiles.get(file) ?? []
  arr.push(c)
  histFiles.set(file, arr)
  return c
}

/** A live editing session whose every batch is recorded as a history entry with fixed ids and timestamps. */
class World {
  state: OpState = toOpState(emptyState())
  entries: Entry[] = []
  runs: Run[] = []
  private n = 0

  constructor(setup = true) {
    if (setup) {
      this.apply(
        [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c1', 0, 0, 30) }, { op: 'addItem', sequence: SEQ, track: V1, item: clip('c2', 30, 30, 60) }, { op: 'addItem', sequence: SEQ, track: V1, item: clip('c3', 60, 60, 90) }],
        human,
        'add clips',
        null,
      )
    }
  }

  private stamp(i: number) {
    return `2026-01-01T00:${String(Math.floor(i / 60)).padStart(2, '0')}:${String(i % 60).padStart(2, '0')}.000Z`
  }

  beginRun(id: string, actor: Actor, description: string): string {
    this.runs.push({ id, actor, description, startedAt: this.stamp(this.runs.length + 100), endedAt: null })
    return id
  }
  endRun(id: string) {
    this.runs.find((r) => r.id === id)!.endedAt = this.stamp(this.runs.length + 200)
  }

  /** Applies a batch and records it. */
  apply(list: Op[], actor: Actor, description: string, runId: string | null, extra: Partial<Entry> = {}) {
    const r = applyOps(this.state, structuredClone(list), actor, new Map())
    if (!r.ok) throw new Error(`world edit "${description}" failed: ${r.error.code}: ${r.error.message}`)
    this.state = r.state
    this.n++
    const entry: Entry = { id: `h${this.n}`, actor, runId, description, ops: structuredClone(list), inverse: r.inverse, touched: r.touched, at: this.stamp(this.n), undone: false, ...extra }
    this.entries.push(entry)
    return entry
  }

  /** An edit that never reaches the history (another session wrote it). */
  unrecorded(list: Op[], actor: Actor = human) {
    const r = applyOps(this.state, structuredClone(list), actor, new Map())
    if (!r.ok) throw new Error(`unrecorded edit failed: ${r.error.code}`)
    this.state = r.state
  }

  /** Performs an undo the way the core does: plan, apply, record an `Undo:` entry, mark the target undone. With
   * `force` the conflicting items are left out, as the core's forced undo does. */
  undo(target: HistoryCase['target'], force = false) {
    const h = new History(structuredClone(this.entries), structuredClone(this.runs))
    const versions = new Map<string, number>()
    for (const s of this.state.sequences.values()) for (const t of s.tracks) for (const it of t.items) versions.set(it.id, it.version)
    const plan = h.undoPlan(target, (id) => versions.get(id), this.state)
    if (plan.conflicts.length && !force) throw new Error('world undo has conflicts')
    const desc = 'runId' in target ? this.runs.find((r) => r.id === target.runId)!.description : this.entries.find((e) => e.id === target.entryId)!.description
    this.apply(plan.ops, human, `Undo: ${desc}`, null, { undoOf: target })
    for (const e of h.markUndone(target)) this.entries.find((x) => x.id === e.id)!.undone = true
  }

  find(id: string): Item | undefined {
    for (const s of this.state.sequences.values()) for (const t of s.tracks) for (const it of t.items) if (it.id === id) return it
    return undefined
  }

  snapshot() {
    return { state: structuredClone(toWire(this.state)), history: { entries: structuredClone(this.entries) as unknown[], runs: structuredClone(this.runs) as unknown[] } }
  }
}

const mv = (item: string, start: number, extra: Record<string, unknown> = {}): Op => ({ op: 'moveItem', sequence: SEQ, item, start, ...extra }) as Op

/** The agent run used by several history cases: 3 entries touching c1, c2 and c3 (as in history.test.ts). */
function agentRun(w: World, runId = 'r1') {
  w.beginRun(runId, agent, 'tighten the intro')
  w.apply([mv('c1', 100)], agent, 'move c1', runId)
  w.apply([{ op: 'trimItem', sequence: SEQ, item: 'c2', edge: 'end', to: 50 }], agent, 'trim c2', runId)
  w.apply([mv('c3', 200), { op: 'setItem', sequence: SEQ, item: 'c1', patch: { volumeDb: -6 } }], agent, 'move c3 and c1 again', runId)
  w.endRun(runId)
  return runId
}

// ---------------------------------------------------------------------------------------------------------------
// ops: versions

function versions() {
  const F = 'versions'
  const two = twoClips()
  ops(F, 'moveItem with the current version succeeds and bumps the version', two, [mv('c1', 100, { expect: 1 })])
  const moved = ops(F, 'moveItem without expect skips the version check', two, [mv('c1', 100)])
  ops(F, 'moveItem with a stale expect is rejected as StaleVersion', after(moved), [mv('c1', 200, { expect: 1 })], { actor: agent, want: 'StaleVersion' })
  ops(F, 'setItem with a stale expect is rejected', after(moved), [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { volumeDb: -3 }, expect: 1 }], { want: 'StaleVersion' })
  ops(F, 'trimItem with a stale expect is rejected', after(moved), [{ op: 'trimItem', sequence: SEQ, item: 'c1', edge: 'end', to: 20, expect: 1 }], { want: 'StaleVersion' })
  ops(F, 'splitItem with a stale expect is rejected', after(moved), [{ op: 'splitItem', sequence: SEQ, item: 'c1', at: 115, rightId: 'r', expect: 1 }], { want: 'StaleVersion' })
  ops(F, 'deleteItem with a stale expect is rejected', after(moved), [{ op: 'deleteItem', sequence: SEQ, item: 'c1', expect: 1 }], { want: 'StaleVersion' })
  ops(F, 'a batch applies a matching expect then fails on the next stale one', two, [mv('c1', 100, { expect: 1 }), mv('c1', 200, { expect: 1 })], { want: 'StaleVersion' })
  ops(F, 'a batch can chain expects by counting its own version bumps', two, [mv('c1', 100, { expect: 1 }), mv('c1', 110, { expect: 2 }), mv('c1', 120, { expect: 3 })])

  // R14: undo bumps versions instead of restoring them, so a stale expect still fails after undo (ABA).
  const fwd = ops(F, 'R14 forward: move c1 (version 2)', two, [mv('c1', 100)])
  const undo = ops(F, 'R14 undo of a move lands at version 3, never back at 1', after(fwd), inverseOf(fwd))
  ops(F, 'R14 after undo a stale expect of 1 is still rejected', after(undo), [mv('c1', 500, { expect: 1 })], { actor: agent, want: 'StaleVersion' })
  ops(F, 'R14 after undo a stale expect of 2 is still rejected', after(undo), [mv('c1', 500, { expect: 2 })], { actor: agent, want: 'StaleVersion' })
  ops(F, 'R14 after undo the current version 3 is accepted', after(undo), [mv('c1', 500, { expect: 3 })], { actor: agent })
  ops(F, 'R14 redo (inverse of the undo) keeps climbing to version 4', after(undo), inverseOf(undo))

  // R17: undo of a delete re-creates the item at snapshot version + 1.
  const del = ops(F, 'R17 forward: delete c1', two, [{ op: 'deleteItem', sequence: SEQ, item: 'c1' }])
  ops(F, 'R17 undo of a delete re-creates the item at snapshot version + 1', after(del), inverseOf(del))
  const del2 = ops(F, 'R17 forward: move c1 twice then delete it', two, [mv('c1', 100), mv('c1', 110), { op: 'deleteItem', sequence: SEQ, item: 'c1' }])
  ops(F, 'R17 undo of move-move-delete restores the pre-batch snapshot at version 2', after(del2), inverseOf(del2))

  const mixedBatch = ops(F, 'a batch touching one item three times coalesces to one restoreItems entry per item', two, [mv('c1', 100), { op: 'setItem', sequence: SEQ, item: 'c1', patch: { volumeDb: -2 } }, { op: 'splitItem', sequence: SEQ, item: 'c1', at: 110, rightId: 'r' }])
  ops(F, 'undo of the coalesced batch deletes the created half and restores the original', after(mixedBatch), inverseOf(mixedBatch))
  const dead = ops(F, 'an item created and deleted inside one batch leaves no trace in the inverse', two, [
    { op: 'addItem', sequence: SEQ, track: V1, item: clip('tmp', 100, 0, 10) },
    { op: 'deleteItem', sequence: SEQ, item: 'tmp' },
  ])
  void dead

  // the inverse carries `expect`: someone else editing afterwards makes the undo fail instead of clobbering
  const f = ops(F, 'inverse item entries carry the version they expect to undo', two, [mv('c1', 100)])
  const later = ops(F, 'another actor edits c1 after the batch', after(f), [mv('c1', 200)], { actor: agent })
  ops(F, 'undoing the first batch now fails with StaleVersion', after(later), inverseOf(f), { want: 'StaleVersion' })

  // restoreItems edge cases
  const d1 = ops(F, 'restoreItems put-without-expect after a delete', two, [{ op: 'deleteItem', sequence: SEQ, item: 'c1' }])
  const again = ops(F, 'a different actor re-creates the deleted id', after(d1), [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c1', 200, 0, 10) }], { actor: agent })
  ops(F, 'restoreItems put without expect fails with StaleVersion when the id exists again', after(again), inverseOf(d1), { want: 'StaleVersion' })
  ops(F, 'restoreItems with expect for a missing item is NotFound', two, [{ op: 'restoreItems', items: [{ sequence: SEQ, id: 'ghost', expect: 1 }] }], { want: 'NotFound' })
  ops(F, 'restoreItems for a missing item without a put is Invalid', two, [{ op: 'restoreItems', items: [{ sequence: SEQ, id: 'ghost' }] }], { want: 'Invalid' })
  ops(F, 'restoreItems naming the same id twice is Invalid', two, [{ op: 'restoreItems', items: [{ sequence: SEQ, id: 'c1', expect: 1 }, { sequence: SEQ, id: 'c1', expect: 1 }] }], { want: 'Invalid' })
  ops(F, 'restoreItems without a put deletes the item (guarded by expect)', two, [{ op: 'restoreItems', items: [{ sequence: SEQ, id: 'c1', expect: 1 }] }])
  ops(F, 'restoreItems with a wrong expect is StaleVersion', two, [{ op: 'restoreItems', items: [{ sequence: SEQ, id: 'c1', expect: 7 }] }], { want: 'StaleVersion' })
  const c1 = (two.sequences[0]!.tracks[0]!.items[0]) as Item
  ops(F, 'restoreItems puts a snapshot back with version = current + 1', two, [{ op: 'restoreItems', items: [{ sequence: SEQ, id: 'c1', expect: 1, put: { track: V1, item: { ...c1, start: 300, version: 1 } as Item } }] }])
  ops(F, 'restoreItems judges overlap only on the end result (atomic swap)', two, [
    {
      op: 'restoreItems',
      items: [
        { sequence: SEQ, id: 'c1', expect: 1, put: { track: V1, item: { ...c1, start: 30 } as Item } },
        { sequence: SEQ, id: 'c2', expect: 1, put: { track: V1, item: { ...(two.sequences[0]!.tracks[0]!.items[1] as Item), start: 0 } } },
      ],
    },
  ])
}

// ---------------------------------------------------------------------------------------------------------------
// ops: locks

function locks() {
  const F = 'locks'
  const two = twoClips()
  const setv: Op = { op: 'setItem', sequence: SEQ, item: 'c1', patch: { volumeDb: -6 } }
  const L = { c1: human }
  ops(F, 'a human lock rejects an agent edit', two, [setv], { actor: agent, locks: L, want: 'Locked' })
  ops(F, 'a human lock rejects a different human', two, [setv], { actor: other, locks: L, want: 'Locked' })
  ops(F, 'a human lock allows the same human', two, [setv], { actor: human, locks: L })
  ops(F, 'an agent lock rejects a human', two, [setv], { actor: human, locks: { c1: agent }, want: 'Locked' })
  ops(F, 'a lock on another item does not matter', two, [setv], { actor: agent, locks: { c2: human } })
  ops(F, 'a lock rejects moveItem', two, [mv('c1', 100)], { actor: agent, locks: L, want: 'Locked' })
  ops(F, 'a lock rejects trimItem', two, [{ op: 'trimItem', sequence: SEQ, item: 'c1', edge: 'end', to: 20 }], { actor: agent, locks: L, want: 'Locked' })
  ops(F, 'a lock rejects splitItem', two, [{ op: 'splitItem', sequence: SEQ, item: 'c1', at: 10, rightId: 'r' }], { actor: agent, locks: L, want: 'Locked' })
  ops(F, 'a lock rejects deleteItem', two, [{ op: 'deleteItem', sequence: SEQ, item: 'c1' }], { actor: agent, locks: L, want: 'Locked' })
  ops(F, 'a lock rejects restoreItems on that item', two, [{ op: 'restoreItems', items: [{ sequence: SEQ, id: 'c1', expect: 1 }] }], { actor: agent, locks: L, want: 'Locked' })
  ops(F, 'the lock check runs before the version check', two, [mv('c1', 100, { expect: 9 })], { actor: agent, locks: L, want: 'Locked' })
  ops(F, 'a locked item later in the batch fails the whole batch', two, [mv('c2', 100), mv('c1', 200)], { actor: agent, locks: L, want: 'Locked' })
  ops(F, 'adding an item is not blocked by a lock on another item', two, [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c3', 60, 0, 10) }], { actor: agent, locks: L })
}

// ---------------------------------------------------------------------------------------------------------------
// ops: overlap and ordering

function overlap() {
  const F = 'overlap'
  const two = twoClips()
  ops(F, 'moving onto an occupied range is rejected', two, [mv('c1', 45)], { want: 'Overlap' })
  ops(F, 'adding an item over an existing one is rejected', two, [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c3', 59, 0, 10) }], { want: 'Overlap' })
  ops(F, 'adding an item that would cover an existing one from the left is rejected', two, [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c3', 20, 0, 20) }], { want: 'Overlap' })
  ops(F, 'touching edges are fine', two, [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c3', 60, 0, 10) }])
  ops(F, 'an item may fit exactly into a gap', build(twoClips(), [mv('c2', 50)]), [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c3', 30, 0, 20) }])
  ops(F, 'track items stay sorted by start', emptyState(), [
    { op: 'addItem', sequence: SEQ, track: V1, item: clip('x', 100, 0, 10) },
    { op: 'addItem', sequence: SEQ, track: V1, item: clip('y', 0, 0, 10) },
    { op: 'addItem', sequence: SEQ, track: V1, item: clip('z', 50, 0, 10) },
    mv('x', 20),
  ])
  ops(F, 'trimming the end of a clip may not run into its neighbour', build(emptyState(), [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c1', 0, 0, 30) }, { op: 'addItem', sequence: SEQ, track: V1, item: clip('c2', 40, 0, 30) }]), [{ op: 'trimItem', sequence: SEQ, item: 'c1', edge: 'end', to: 45 }], { want: 'Overlap' })
  ops(F, 'splitting never overlaps: the right half takes the freed range', two, [{ op: 'splitItem', sequence: SEQ, item: 'c2', at: 45, rightId: 'c2b' }])
  const a1 = A1
  ops(F, 'moving to another track must also be free there', build(twoClips(), [{ op: 'addItem', sequence: SEQ, track: a1, item: clip('au', 10, 0, 30) }]), [mv('c1', 0, { track: a1 })], { want: 'Overlap' })
  ops(F, 'a move may swap two clips within one batch', two, [mv('c1', 100), mv('c2', 0), mv('c1', 30)])
  ops(F, 'a batch is checked op by op: overlapping in the middle fails even if the end state is free', two, [mv('c1', 30)], { want: 'Overlap' })
}

// ---------------------------------------------------------------------------------------------------------------
// ops: split

function split() {
  const F = 'split'
  const one = build(emptyState(), [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c1', 0, 0, 30) }])
  ops(F, 'splits a clip into aligned halves', one, [{ op: 'splitItem', sequence: SEQ, item: 'c1', at: 15, rightId: 'c1b' }])
  const two = twoClips()
  for (const at of [0, 30, 31]) ops(F, `rejects a split at ${at}, not strictly inside [0,30)`, two, [{ op: 'splitItem', sequence: SEQ, item: 'c1', at, rightId: 'r' }], { want: 'Invalid' })
  ops(F, 'rejects a non-integer split point', two, [{ op: 'splitItem', sequence: SEQ, item: 'c1', at: 10.5, rightId: 'r' }], { want: 'Invalid' })
  const cap = build(emptyState(), [{ op: 'addItem', sequence: SEQ, track: CC, item: caption('k', 10, 20) }])
  ops(F, 'splits a caption by duration and honours the caller-chosen right id', cap, [{ op: 'splitItem', sequence: SEQ, item: 'k', at: 18, rightId: 'k2' }])
  const m = mixed()
  ops(F, 'R2 splits a scene by duration', m, [{ op: 'splitItem', sequence: SEQ, item: 's1', at: 120, rightId: 's1b' }])
  ops(F, 'R2 splits a nested sequence item like a clip (in/out move)', m, [{ op: 'splitItem', sequence: SEQ, item: 'n1', at: 230, rightId: 'n1b' }])
  ops(F, 'R2 splitting a caption keeps its text and style on both halves', m, [{ op: 'splitItem', sequence: SEQ, item: 'k1', at: 5, rightId: 'k1b' }])
  ops(F, 'split into an id that exists in the same sequence is Invalid', two, [{ op: 'splitItem', sequence: SEQ, item: 'c1', at: 10, rightId: 'c2' }], { want: 'Invalid' })
  ops(F, 'split into an id that exists in another sequence is Invalid', build(twoClips(), [{ op: 'addSequence', sequence: { id: 'qz', name: 'Z', tracks: [{ id: 'tz', kind: 'video', name: 'V', muted: false, items: [{ ...clip('zz', 0, 0, 10), version: 1 }] }], markers: [], comments: [] } }]), [{ op: 'splitItem', sequence: SEQ, item: 'c1', at: 10, rightId: 'zz' }], { want: 'Invalid' })
  ops(F, 'a split bumps the left half and starts the right half at version 1', two, [{ op: 'splitItem', sequence: SEQ, item: 'c2', at: 40, rightId: 'c2b' }])
}

// ---------------------------------------------------------------------------------------------------------------
// ops: trim

function trim() {
  const F = 'trim'
  const two = twoClips()
  ops(F, 'rejects trimming a clip start before the source', two, [{ op: 'trimItem', sequence: SEQ, item: 'c1', edge: 'start', to: -5 }], { want: 'Invalid' })
  const edge = build(emptyState(), [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c', 0, 250, 290) }])
  ops(F, 'rejects trimming a clip end past the asset duration', edge, [{ op: 'trimItem', sequence: SEQ, item: 'c', edge: 'end', to: 51 }], { want: 'Invalid' })
  ops(F, 'accepts trimming a clip end exactly to the asset duration', edge, [{ op: 'trimItem', sequence: SEQ, item: 'c', edge: 'end', to: 50 }])
  const mid = build(emptyState(), [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c', 100, 40, 80) }])
  ops(F, 'keeps media aligned when trimming a clip start later', mid, [{ op: 'trimItem', sequence: SEQ, item: 'c', edge: 'start', to: 110 }])
  ops(F, 'keeps media aligned when trimming a clip start earlier', mid, [{ op: 'trimItem', sequence: SEQ, item: 'c', edge: 'start', to: 70 }])
  ops(F, 'rejects trimming a clip start earlier than its source allows', mid, [{ op: 'trimItem', sequence: SEQ, item: 'c', edge: 'start', to: 50 }], { want: 'Invalid' })
  ops(F, 'rejects a trim that leaves the clip empty (start)', mid, [{ op: 'trimItem', sequence: SEQ, item: 'c', edge: 'start', to: 140 }], { want: 'Invalid' })
  ops(F, 'rejects a trim that leaves the clip empty (end)', mid, [{ op: 'trimItem', sequence: SEQ, item: 'c', edge: 'end', to: 100 }], { want: 'Invalid' })
  const sc = build(emptyState(), [{ op: 'addItem', sequence: SEQ, track: V1, item: scene('s', 10, 20) }])
  ops(F, 'R2 trims a scene end by duration', sc, [{ op: 'trimItem', sequence: SEQ, item: 's', edge: 'end', to: 50 }])
  ops(F, 'R2 trims a scene start keeping its end fixed', sc, [{ op: 'trimItem', sequence: SEQ, item: 's', edge: 'start', to: 5 }])
  ops(F, 'R2 rejects trimming a scene start to its end', sc, [{ op: 'trimItem', sequence: SEQ, item: 's', edge: 'start', to: 30 }], { want: 'Invalid' })
  ops(F, 'a scene start trimmed later moves its in point', sc, [{ op: 'trimItem', sequence: SEQ, item: 's', edge: 'start', to: 16 }])
  const scIn = build(emptyState(), [{ op: 'addItem', sequence: SEQ, track: V1, item: { ...scene('s', 10, 20), in: 6 } }])
  ops(F, 'a scene start trimmed back past its beginning starts it at its beginning', scIn, [{ op: 'trimItem', sequence: SEQ, item: 's', edge: 'start', to: 2 }])
  ops(F, 'a scene start trimmed back within its in point keeps the rest', scIn, [{ op: 'trimItem', sequence: SEQ, item: 's', edge: 'start', to: 7 }])
  ops(F, 'a split scene with an in point continues it on the right', scIn, [{ op: 'splitItem', sequence: SEQ, item: 's', at: 15, rightId: 's2' }])
  const m = mixed()
  ops(F, 'R2 trims a caption end', m, [{ op: 'trimItem', sequence: SEQ, item: 'k1', edge: 'end', to: 10 }])
  ops(F, 'R2 trims a caption start', m, [{ op: 'trimItem', sequence: SEQ, item: 'k1', edge: 'start', to: 10 }])
  ops(F, 'R2 trims a nested sequence item end like a clip', m, [{ op: 'trimItem', sequence: SEQ, item: 'n1', edge: 'end', to: 230 }])
  ops(F, 'R2 trims a nested sequence item start like a clip', m, [{ op: 'trimItem', sequence: SEQ, item: 'n1', edge: 'start', to: 215 }])
  ops(F, 'R2 rejects trimming a nested sequence item start before its in', m, [{ op: 'trimItem', sequence: SEQ, item: 'n1', edge: 'start', to: 180 }], { want: 'Invalid' })
  ops(F, 'rejects an unknown trim edge', two, [{ op: 'trimItem', sequence: SEQ, item: 'c1', edge: 'middle', to: 10 } as unknown as Op], { want: 'Invalid' })
  ops(F, 'rejects a non-integer trim target', two, [{ op: 'trimItem', sequence: SEQ, item: 'c1', edge: 'end', to: 10.5 }], { want: 'Invalid' })

  // A shorter file in the place of the one it was cut from: `c` shows frames 40 to 80 of 60. It can be edited, no further past the end.
  const over = after(ops(F, 'a file may get shorter than what a clip shows of it', mid, [{ op: 'setAsset', asset: 'a1', patch: { durationFrames: 60 } }]))
  const trimOver = (edge: 'start' | 'end', to: number): Op => ({ op: 'trimItem', sequence: SEQ, item: 'c', edge, to })
  const patchOver = (patch: Record<string, unknown>): Op[] => [{ op: 'setItem', sequence: SEQ, item: 'c', patch } as Op]
  ops(F, 'a clip that reaches past its file can be moved and set', over, [mv('c', 10), ...patchOver({ volumeDb: -6 })])
  ops(F, 'a clip that reaches past its file can be trimmed back in steps', over, [trimOver('end', 130), trimOver('end', 120)])
  ops(F, 'a clip that reaches past its file can be split', over, [{ op: 'splitItem', sequence: SEQ, item: 'c', at: 110, rightId: 'r' }])
  ops(F, 'a clip that reaches past its file goes no further', over, [trimOver('end', 141)], { want: 'Invalid' })
  ops(F, 'a clip that was trimmed back goes no further than that', over, [trimOver('end', 130), trimOver('end', 135)], { want: 'Invalid' })
  ops(F, 'a clip that reaches past its file may not do so in another file', build(over, [{ op: 'addAsset', asset: asset('a2', 60) }]), patchOver({ asset: 'a2' }), { want: 'Invalid' })
  ops(F, 'a new clip may not reach past its file', over, [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('n', 300, 40, 80) }], { want: 'Invalid' })
  const cut = ops(F, 'a clip that reaches past its file is deleted', over, [{ op: 'deleteItem', sequence: SEQ, item: 'c' }])
  ops(F, 'and the undo of that brings it back as it was', after(cut), inverseOf(cut))
}

// ---------------------------------------------------------------------------------------------------------------
// ops: track kinds (R16), items, set patches

function itemRules() {
  const F = 'track-kinds'
  const two = twoClips()
  const cap = caption('k9', 500, 10)
  const sc = scene('s9', 500, 10)
  ops(F, 'R16 rejects a clip on a caption track', two, [{ op: 'addItem', sequence: SEQ, track: CC, item: clip('c9', 0, 0, 10) }], { want: 'Invalid' })
  ops(F, 'R16 rejects a caption on a video track', two, [{ op: 'addItem', sequence: SEQ, track: V1, item: cap }], { want: 'Invalid' })
  ops(F, 'R16 rejects a scene on an audio track', two, [{ op: 'addItem', sequence: SEQ, track: A1, item: sc }], { want: 'Invalid' })
  ops(F, 'R16 rejects a scene on a caption track', two, [{ op: 'addItem', sequence: SEQ, track: CC, item: sc }], { want: 'Invalid' })
  ops(F, 'R16 rejects a sequence item on an audio track', mixed(), [{ op: 'addItem', sequence: SEQ, track: A1, item: { id: 'n9', type: 'sequence', start: 0, sequence: 'q-child', in: 0, out: 10 } }], { want: 'Invalid' })
  ops(F, 'R16 rejects moving a clip onto a caption track', two, [mv('c1', 0, { track: CC })], { want: 'Invalid' })
  ops(F, 'R16 accepts a caption on a caption track', two, [{ op: 'addItem', sequence: SEQ, track: CC, item: cap }])
  ops(F, 'R16 accepts a scene on a video track', two, [{ op: 'addItem', sequence: SEQ, track: V1, item: sc }])
  ops(F, 'R16 accepts a clip on an audio track', two, [{ op: 'addItem', sequence: SEQ, track: A1, item: clip('c9', 0, 0, 10) }])
  ops(F, 'R16 accepts moving a clip to the audio track', two, [mv('c1', 0, { track: A1 })])
  ops(F, 'a move without a track keeps the item on its track', two, [mv('c2', 100)])

  const G = 'items'
  ops(G, 'addItem appends a clip at version 1 (any version in the input is ignored)', emptyState(), [{ op: 'addItem', sequence: SEQ, track: V1, item: { ...clip('c1', 0, 0, 30), version: 9 } as never }])
  ops(G, 'addItem of a scene, a caption and a nested sequence', mixed(), [
    { op: 'addItem', sequence: SEQ, track: V1, item: scene('s2', 300, 10) },
    { op: 'addItem', sequence: SEQ, track: CC, item: caption('k2', 40, 10, 'second') },
    { op: 'addItem', sequence: SEQ, track: V1, item: { id: 'n2', type: 'sequence', start: 400, sequence: 'q-child', in: 0, out: 30 } },
  ])
  ops(G, 'addItem fills in the default caption style', emptyState(), [{ op: 'addItem', sequence: SEQ, track: CC, item: { id: 'k', type: 'caption', start: 0, duration: 10, text: 'x' } as never }])
  ops(G, 'addItem with an id that exists in the same sequence is Invalid', two, [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c1', 100, 0, 10) }], { want: 'Invalid' })
  ops(G, 'addItem on a track in another sequence reusing an item id is Invalid (ids are unique project-wide)', build(twoClips(), [{ op: 'addSequence', sequence: { id: 'qz', name: 'Z', tracks: [{ id: 'tz', kind: 'video', name: 'V', muted: false, items: [] }], markers: [], comments: [] } }]), [{ op: 'addItem', sequence: 'qz', track: 'tz', item: clip('c1', 0, 0, 10) }], { want: 'Invalid' })
  ops(G, 'id reuse: delete then add the same id in one batch', two, [{ op: 'deleteItem', sequence: SEQ, item: 'c1' }, { op: 'addItem', sequence: SEQ, track: V1, item: clip('c1', 200, 0, 10) }])
  ops(G, 'addItem past the asset duration is Invalid', emptyState(), [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c1', 0, 0, 301) }], { want: 'Invalid' })
  ops(G, 'addItem with in before the source start is Invalid', emptyState(), [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c1', 0, -1, 10) }], { want: 'Invalid' })
  ops(G, 'addItem with out <= in is Invalid', emptyState(), [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c1', 0, 10, 10) }], { want: 'Invalid' })
  ops(G, 'a still image may be held for any duration', build(emptyState(), [{ op: 'addAsset', asset: asset('img', 0, { kind: 'image', hasAudio: false, path: 'media/i.png', srcFps: null }) }]), [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('i1', 0, 0, 5000, 'img') }])
  ops(G, 'a sequence item may not nest its own sequence', mixed(), [{ op: 'addItem', sequence: SEQ, track: V1, item: { id: 'self', type: 'sequence', start: 500, sequence: SEQ, in: 0, out: 10 } }], { want: 'Invalid' })
  ops(G, 'a sequence item must reference an existing sequence', two, [{ op: 'addItem', sequence: SEQ, track: V1, item: { id: 'n', type: 'sequence', start: 500, sequence: 'ghost', in: 0, out: 10 } }], { want: 'NotFound' })
  ops(G, 'deleteItem removes the item and omits it from touched', two, [{ op: 'deleteItem', sequence: SEQ, item: 'c1' }])

  const H = 'set-item'
  ops(H, 'setItem merges a partial transform and sets volume on a clip', two, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { volumeDb: -3, transform: { x: 50 } } }])
  ops(H, 'setItem text and style on a caption', mixed(), [{ op: 'setItem', sequence: SEQ, item: 'k1', patch: { text: 'bye', style: 'bold' } }])
  ops(H, 'setItem replaces a scene props object wholesale', mixed(), [{ op: 'setItem', sequence: SEQ, item: 's1', patch: { props: { subtitle: 'x' } } }])
  ops(H, 'setItem transform on a scene', mixed(), [{ op: 'setItem', sequence: SEQ, item: 's1', patch: { transform: { opacity: 0.5, rotation: 90 } } }])
  ops(H, 'setItem sets a scene in point alone', mixed(), [{ op: 'setItem', sequence: SEQ, item: 's1', patch: { in: 12 } }])
  ops(H, 'setItem of a scene in point 0 leaves none', mixed(), [
    { op: 'setItem', sequence: SEQ, item: 's1', patch: { in: 12 } },
    { op: 'setItem', sequence: SEQ, item: 's1', patch: { in: 0 } },
  ])
  ops(H, 'setItem rejects a negative scene in point', mixed(), [{ op: 'setItem', sequence: SEQ, item: 's1', patch: { in: -1 } }], { want: 'Invalid' })
  ops(H, 'setItem with an empty patch still bumps the version', two, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: {} }])
  ops(H, 'setItem text on a clip is Invalid', two, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { text: 'clips have no text' } }], { want: 'Invalid' })
  ops(H, 'setItem on a nested sequence item is always Invalid', mixed(), [{ op: 'setItem', sequence: SEQ, item: 'n1', patch: { volumeDb: 1 } }], { want: 'Invalid' })
  ops(H, 'setItem with transform opacity out of range is Invalid', two, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { transform: { opacity: 2 } } }], { want: 'Invalid' })
  ops(H, 'setItem with a non-object transform is Invalid', two, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { transform: 5 } } as unknown as Op], { want: 'Invalid' })
  ops(H, 'setItem with a non-object patch is Invalid', two, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: 'loud' } as unknown as Op], { want: 'Invalid' })
  // VFX spec: masks, silent clips, links, swapping the source.
  const masked = build(two, [
    { op: 'addAsset', asset: asset('m1', 300, { role: 'mask', of: 'a1', path: 'generated/m1/mask.mkv', hasAudio: false, maskFromSec: 0, maskToSec: 10 }) },
    { op: 'addAsset', asset: asset('a2', 90) },
  ])
  const M = { asset: 'm1', invert: false, feather: 2, grow: 0 }
  ops(H, 'setItem sets a mask on a clip', masked, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { mask: M } }])
  const withMask = build(masked, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { mask: M } }])
  ops(H, 'setItem mask null removes the mask', withMask, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { mask: null } } as unknown as Op])
  ops(H, 'setItem with feather out of range is Invalid', masked, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { mask: { ...M, feather: 51 } } }], { want: 'Invalid' })
  ops(H, 'setItem with a missing mask asset is NotFound', masked, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { mask: { ...M, asset: 'nope' } } }], { want: 'NotFound' })
  ops(H, 'setItem with an asset that is not a mask is Invalid', masked, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { mask: { ...M, asset: 'a2' } } }], { want: 'Invalid' })
  ops(H, 'setItem audio false and a link on a clip', masked, [{ op: 'setItem', sequence: SEQ, item: 'c2', patch: { audio: false, linkedTo: 'c1' } }])
  ops(H, 'setItem swaps the source together with its range', masked, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { asset: 'a2', in: 10, out: 40 } }])
  ops('assets-sequences', 'removeAsset of a mask a clip uses is Invalid', withMask, [{ op: 'removeAsset', asset: 'm1' }], { want: 'Invalid' })
  ops(H, 'setItem with a source but no range is Invalid', masked, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { asset: 'a2' } }], { want: 'Invalid' })
  ops('split', 'a split copies the mask, the link and silence to both halves', build(withMask, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { linkedTo: 'c2', audio: false } }]), [{ op: 'splitItem', sequence: SEQ, item: 'c1', at: 10, rightId: 'r' }])
  ops(H, 'setItem with a wrongly typed value is Invalid', two, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { volumeDb: 'loud' } } as unknown as Op], { want: 'Invalid' })
}

// ---------------------------------------------------------------------------------------------------------------
// ops: errors and malformed input

function errors() {
  const F = 'errors'
  const two = twoClips()
  const bad: Array<[string, Op, Want]> = [
    ['NotFound: moveItem of a missing item', mv('nope', 0), 'NotFound'],
    ['NotFound: addItem to a missing track', { op: 'addItem', sequence: SEQ, track: 'nope', item: clip('c9', 500, 0, 10) }, 'NotFound'],
    ['NotFound: addItem to a missing sequence', { op: 'addItem', sequence: 'nope', track: V1, item: clip('c9', 500, 0, 10) }, 'NotFound'],
    ['NotFound: addItem of a clip whose asset is missing', { op: 'addItem', sequence: SEQ, track: V1, item: clip('c9', 500, 0, 10, 'missing-asset') }, 'NotFound'],
    ['NotFound: moveItem to a missing track', mv('c1', 0, { track: 'nope' }), 'NotFound'],
    ['NotFound: splitItem of a missing item', { op: 'splitItem', sequence: SEQ, item: 'nope', at: 5, rightId: 'r' }, 'NotFound'],
    ['NotFound: deleteItem of a missing item', { op: 'deleteItem', sequence: SEQ, item: 'nope' }, 'NotFound'],
    ['NotFound: setComment of a missing comment', { op: 'setComment', sequence: SEQ, comment: 'nope', patch: { status: 'sent' } }, 'NotFound'],
    ['NotFound: removeMarker of a missing marker', { op: 'removeMarker', sequence: SEQ, marker: 'nope' }, 'NotFound'],
    ['NotFound: removeTrack of a missing track', { op: 'removeTrack', sequence: SEQ, track: 'nope' }, 'NotFound'],
    ['NotFound: setAsset of a missing asset', { op: 'setAsset', asset: 'nope', patch: { proxy: 'x' } }, 'NotFound'],
    ['NotFound: removeAsset of a missing asset', { op: 'removeAsset', asset: 'nope' }, 'NotFound'],
    ['NotFound: removeSequence of a missing sequence', { op: 'removeSequence', sequence: 'nope' }, 'NotFound'],
    ['Invalid: moveItem with a string start', { op: 'moveItem', sequence: SEQ, item: 'c1', start: 'soon' } as unknown as Op, 'Invalid'],
    ['Invalid: moveItem with a fractional start', { op: 'moveItem', sequence: SEQ, item: 'c1', start: 1.5 }, 'Invalid'],
    ['Invalid: moveItem with a negative start', { op: 'moveItem', sequence: SEQ, item: 'c1', start: -1 }, 'Invalid'],
    ['Invalid: moveItem with a non-integer expect', { op: 'moveItem', sequence: SEQ, item: 'c1', start: 5, expect: 1.5 }, 'Invalid'],
    ['Invalid: an unknown op name', { op: 'explode' } as unknown as Op, 'Invalid'],
    ['Invalid: an op that is not an object', 'moveItem' as unknown as Op, 'Invalid'],
    ['Invalid: addItem without an item', { op: 'addItem', sequence: SEQ, track: V1 } as unknown as Op, 'Invalid'],
    ['Invalid: addItem with an unknown item type', { op: 'addItem', sequence: SEQ, track: V1, item: { id: 'x', type: 'banana', start: 0 } } as unknown as Op, 'Invalid'],
    ['Invalid: addMarker with a negative frame', { op: 'addMarker', sequence: SEQ, marker: { id: 'm', at: -1, label: 'x', kind: 'marker' } }, 'Invalid'],
    ['Invalid: addMarker with an unknown kind', { op: 'addMarker', sequence: SEQ, marker: { id: 'm', at: 1, label: 'x', kind: 'bookmark' } } as unknown as Op, 'Invalid'],
    ['Invalid: addTrack with an unknown kind', { op: 'addTrack', sequence: SEQ, kind: 'subtitle', name: 'S', id: 'ts' } as unknown as Op, 'Invalid'],
    ['Invalid: addTrack with an id that exists', { op: 'addTrack', sequence: SEQ, kind: 'video', name: 'V2', id: V1 }, 'Invalid'],
    ['Invalid: addTrack with a negative index', { op: 'addTrack', sequence: SEQ, kind: 'video', name: 'V2', id: 'tx', index: -1 }, 'Invalid'],
    ['Invalid: addAsset with an id that exists', { op: 'addAsset', asset: asset('a1', 10) }, 'Invalid'],
    ['Invalid: addAsset with a negative duration', { op: 'addAsset', asset: asset('a5', -1) }, 'Invalid'],
    ['Invalid: setAsset that tries to change the id', { op: 'setAsset', asset: 'a1', patch: { id: 'a2' } } as unknown as Op, 'Invalid'],
    ['Invalid: addSequence with an id that exists', { op: 'addSequence', sequence: emptySeq(SEQ) }, 'Invalid'],
    ['Invalid: removeSequence of the last sequence', { op: 'removeSequence', sequence: SEQ }, 'Invalid'],
    ['NotFound: setSequence of a missing sequence', { op: 'setSequence', sequence: 'nope', patch: { name: 'X' } }, 'NotFound'],
    ['Invalid: setSequence without a patch', { op: 'setSequence', sequence: SEQ } as unknown as Op, 'Invalid'],
    ['Invalid: setSequence that sets nothing', { op: 'setSequence', sequence: SEQ, patch: {} }, 'Invalid'],
    ['Invalid: setSequence with an empty name', { op: 'setSequence', sequence: SEQ, patch: { name: ' ' } }, 'Invalid'],
    ['Invalid: setSequence with a field it does not have', { op: 'setSequence', sequence: SEQ, patch: { tracks: [] } } as unknown as Op, 'Invalid'],
  ]
  for (const [name, op, want] of bad) ops(F, name, two, [op], { want })
  ops(F, 'a failing op in a batch of three leaves the state unchanged (all-or-nothing)', two, [
    mv('c1', 100, { expect: 1 }),
    { op: 'addItem', sequence: SEQ, track: V1, item: clip('c3', 200, 0, 10) },
    mv('c2', 105),
  ], { want: 'Overlap' })
  ops(F, 'the first failing op decides the error code', two, [mv('nope', 0), mv('c1', 45)], { want: 'NotFound' })
  ops(F, 'an empty batch succeeds and changes nothing', two, [])

  // I5: ids are plain tokens
  const G = 'id-rules'
  const badIds = ['..\\..\\x', '../x', 'a b', '', 'é', 'x'.repeat(65), 'a:b', '.', '..']
  const okSeq: Sequence = emptySeq('ok')
  const withSeq = twoClips()
  for (const id of badIds) {
    const label = JSON.stringify(id.length > 20 ? `${id.slice(0, 5)}...(${id.length})` : id)
    ops(G, `I5 addSequence rejects id ${label}`, withSeq, [{ op: 'addSequence', sequence: { ...okSeq, id } }], { want: 'Invalid' })
    ops(G, `I5 addTrack rejects id ${label}`, withSeq, [{ op: 'addTrack', sequence: SEQ, kind: 'video', name: 'x', id }], { want: 'Invalid' })
    ops(G, `I5 addItem rejects id ${label}`, withSeq, [{ op: 'addItem', sequence: SEQ, track: V1, item: { ...clip('ok', 500, 0, 10), id } }], { want: 'Invalid' })
    ops(G, `I5 addMarker rejects id ${label}`, withSeq, [{ op: 'addMarker', sequence: SEQ, marker: { id, at: 0, label: 'x', kind: 'marker' } }], { want: 'Invalid' })
    ops(G, `I5 addAsset rejects id ${label}`, withSeq, [{ op: 'addAsset', asset: asset(id, 10) }], { want: 'Invalid' })
    ops(G, `I5 splitItem rejects rightId ${label}`, withSeq, [{ op: 'splitItem', sequence: SEQ, item: 'c1', at: 10, rightId: id }], { want: 'Invalid' })
  }
  ops(G, 'I5 accepts ids made of A-Z a-z 0-9 _ - up to 64 characters', withSeq, [
    { op: 'addItem', sequence: SEQ, track: V1, item: clip('Z_9-z', 100, 0, 10) },
    { op: 'addItem', sequence: SEQ, track: V1, item: clip('y'.repeat(64), 200, 0, 10) },
  ])
}

// ---------------------------------------------------------------------------------------------------------------
// ops: context ops (tracks, markers, comments, assets, sequences) and inverses of every op

function context() {
  const F = 'tracks-markers-comments'
  const r = rich()
  const two = twoClips()
  ops(F, 'addTrack appends an unmuted empty track', two, [{ op: 'addTrack', sequence: SEQ, kind: 'video', name: 'V2', id: 'tV2' }])
  ops(F, 'addTrack inserts at an index (internal)', two, [{ op: 'addTrack', sequence: SEQ, kind: 'audio', name: 'A0', id: 'tA0', index: 0 }])
  ops(F, 'removeTrack removes an empty track', two, [{ op: 'removeTrack', sequence: SEQ, track: CC }])
  ops(F, 'addTrack at an index past the end goes to the end', two, [{ op: 'addTrack', sequence: SEQ, kind: 'video', name: 'V2', id: 'tV2', index: 9 }])
  ops(F, 'a track emptied earlier in the batch can then be removed', two, [{ op: 'deleteItem', sequence: SEQ, item: 'c1' }, { op: 'deleteItem', sequence: SEQ, item: 'c2' }, { op: 'removeTrack', sequence: SEQ, track: V1 }])
  ops(F, 'addMarker appends a marker', two, [{ op: 'addMarker', sequence: SEQ, marker: { id: 'm1', at: 5, label: 'intro', kind: 'chapter' } }])
  ops(F, 'addMarker with an existing id is Invalid', r, [{ op: 'addMarker', sequence: SEQ, marker: { id: 'mk0', at: 5, label: 'dup', kind: 'marker' } }], { want: 'Invalid' })
  ops(F, 'removeMarker removes the marker', r, [{ op: 'removeMarker', sequence: SEQ, marker: 'mk0' }])
  ops(F, 'addComment appends a comment', two, [{ op: 'addComment', sequence: SEQ, comment: comment('m1') }])
  ops(F, 'addComment with an existing id is Invalid', r, [{ op: 'addComment', sequence: SEQ, comment: comment('m1') }], { want: 'Invalid' })
  ops(F, 'addComment with an unknown status is Invalid', two, [{ op: 'addComment', sequence: SEQ, comment: comment('mx', { status: 'done' }) }], { want: 'Invalid' })
  ops(F, 'addComment with a region and a screenshot path', two, [{ op: 'addComment', sequence: SEQ, comment: comment('mr', { region: { x: 0.1, y: 0.2, w: 0.3, h: 0.4 }, screenshot: 'cache/comments/mr.png', drawing: 'M0 0L10 10' }) }])
  ops(F, 'setComment changes status and resolution', r, [{ op: 'setComment', sequence: SEQ, comment: 'm1', patch: { status: 'resolved', resolution: 'done' } }])
  ops(F, 'setComment status only leaves the resolution alone', r, [{ op: 'setComment', sequence: SEQ, comment: 'm1', patch: { status: 'sent' } }])
  ops(F, 'setComment with an unknown status is Invalid', r, [{ op: 'setComment', sequence: SEQ, comment: 'm1', patch: { status: 'bogus' } } as unknown as Op], { want: 'Invalid' })
  ops(F, 'setComment moves a comment and leaves the rest alone', r, [{ op: 'setComment', sequence: SEQ, comment: 'm1', patch: { at: 90 } }])
  ops(F, 'setComment sets at, status and resolution together', r, [{ op: 'setComment', sequence: SEQ, comment: 'm1', patch: { at: 0, status: 'resolved', resolution: 'done' } }])
  ops(F, 'setComment to a frame before 0 is Invalid', r, [{ op: 'setComment', sequence: SEQ, comment: 'm1', patch: { at: -1 } }], { want: 'Invalid' })
  ops(F, 'setComment to part of a frame is Invalid', r, [{ op: 'setComment', sequence: SEQ, comment: 'm1', patch: { at: 1.5 } }], { want: 'Invalid' })
  ops(F, 'setComment of a field other than at/status/resolution is Invalid', r, [{ op: 'setComment', sequence: SEQ, comment: 'm1', patch: { text: 'rewrite' } } as unknown as Op], { want: 'Invalid' })
  ops(F, 'removeComment removes the comment', r, [{ op: 'removeComment', sequence: SEQ, comment: 'm1' }])

  const G = 'assets-sequences'
  ops(G, 'addAsset registers an asset', two, [{ op: 'addAsset', asset: asset('a2', 90) }])
  ops(G, 'setAsset patches proxy and missing', two, [{ op: 'setAsset', asset: 'a1', patch: { proxy: 'cache/a1.mp4', missing: true } }])
  ops(G, 'setAsset patches metadata and dimensions', two, [{ op: 'setAsset', asset: 'a1', patch: { meta: { codec: 'h264' }, width: 1280, height: 720 } }])
  const opaque = build(two, [{ op: 'setAsset', asset: 'a1', patch: { alpha: null, role: null } } as unknown as Op])
  const clear = ops(G, 'setAsset gives an asset a field it lacked', opaque, [{ op: 'setAsset', asset: 'a1', patch: { alpha: true, width: null } }])
  ops(G, 'its inverse takes the field away again', after(clear), inverseOf(clear))
  const part = ops(G, 'setAsset marks a part of the file, in seconds', two, [{ op: 'setAsset', asset: 'a1', patch: { marks: { in: 1.5, out: 4 } } }])
  ops(G, 'its inverse takes the marks away again', after(part), inverseOf(part))
  ops(G, 'setAsset of marks that end before they begin is Invalid', two, [{ op: 'setAsset', asset: 'a1', patch: { marks: { in: 2, out: 2 } } }], { want: 'Invalid' })
  ops(G, 'setAsset with null where a value must be is Invalid', two, [{ op: 'setAsset', asset: 'a1', patch: { hasAudio: null } } as unknown as Op], { want: 'Invalid' })
  ops(G, 'setAsset with a wrongly typed value is Invalid', two, [{ op: 'setAsset', asset: 'a1', patch: { durationFrames: 'long' } } as unknown as Op], { want: 'Invalid' })
  ops(G, 'removeAsset removes an unused asset', r, [{ op: 'removeAsset', asset: 'a9' }])
  ops(G, 'removeAsset of an asset a clip still uses is Invalid', two, [{ op: 'removeAsset', asset: 'a1' }], { want: 'Invalid' })
  // The media library's folders (bins.ts).
  const binned = build(two, [{ op: 'editBins', bins: [{ id: 'b2', name: 'Music' }, { id: 'b1', name: '인터뷰' }], put: [{ asset: 'a1', bin: 'b1' }] }])
  ops(G, 'editBins makes folders and moves a file in', two, [{ op: 'editBins', bins: [{ id: 'b1', name: 'B-roll' }], put: [{ asset: 'a1', bin: 'b1' }] }])
  ops(G, 'editBins renames, moves and removes at once', binned, [{ op: 'editBins', removed: ['b1'], bins: [{ id: 'b2', name: 'Sound' }], put: [{ asset: 'a1', bin: 'b2' }] }])
  ops(G, 'editBins takes a file out of its folder', binned, [{ op: 'editBins', put: [{ asset: 'a1', bin: null }] }])
  ops(G, 'editBins of the last folders leaves none', binned, [{ op: 'editBins', removed: ['b1', 'b2'] }])
  ops(G, 'editBins that changes nothing', binned, [{ op: 'editBins', removed: ['nope'], put: [{ asset: 'a1', bin: 'b1' }] }])
  ops(G, 'editBins to a folder that is not there is NotFound', binned, [{ op: 'editBins', put: [{ asset: 'a1', bin: 'nope' }] }], { want: 'NotFound' })
  ops(G, 'editBins with an empty name is Invalid', two, [{ op: 'editBins', bins: [{ id: 'b1', name: '' }] }], { want: 'Invalid' })
  ops(G, 'editBins without the folder a file goes to is Invalid', binned, [{ op: 'editBins', put: [{ asset: 'a1' }] } as unknown as Op], { want: 'Invalid' })
  ops(G, 'a file removed from the project keeps its folder for undo', binned, [{ op: 'editBins', put: [{ asset: 'gone', bin: 'b2' }] }])
  ops(G, 'addSequence registers a sequence after the existing ones', two, [{ op: 'addSequence', sequence: emptySeq('q-nested', 'B-roll') }])
  ops(G, 'addSequence with items validates and inserts them (overlap, kinds, sources)', two, [{
    op: 'addSequence',
    sequence: { id: 'q-filled', name: 'Filled', tracks: [{ id: 'tf', kind: 'video', name: 'V', muted: false, items: [{ ...clip('f1', 0, 0, 10), version: 1 }] }], markers: [], comments: [] },
  }])
  ops(G, 'addSequence whose items overlap is Overlap', two, [{
    op: 'addSequence',
    sequence: { id: 'q-bad', name: 'Bad', tracks: [{ id: 'tf', kind: 'video', name: 'V', muted: false, items: [{ ...clip('f1', 0, 0, 20), version: 1 }, { ...clip('f2', 10, 0, 20), version: 1 }] }], markers: [], comments: [] },
  }], { want: 'Overlap' })
  ops(G, 'addSequence at an index (internal)', r, [{ op: 'addSequence', sequence: emptySeq('qI'), index: 1 }])
  ops(G, 'removeSequence removes an unused sequence', r, [{ op: 'removeSequence', sequence: 'q9' }])
  ops(G, 'removeSequence of a sequence a nested item still uses is Invalid', mixed(), [{ op: 'removeSequence', sequence: 'q-child' }], { want: 'Invalid' })
  ops(G, 'removeSequence of the main one makes the first of the rest the main one', r, [{ op: 'removeSequence', sequence: SEQ }])
  ops(G, 'setSequence renames', r, [{ op: 'setSequence', sequence: 'q9', patch: { name: '예고편' } }])
  ops(G, 'a sequence cannot nest one it lies in', mixed(), [{ op: 'addItem', sequence: 'q-child', track: 'ct1', item: { id: 'loop', type: 'sequence', start: 0, sequence: SEQ, in: 0, out: 10 } }], { want: 'Invalid' })
  ops(G, 'removeSequence with an item another holds the lock of is Locked', filled(), [{ op: 'removeSequence', sequence: 'q-child' }], { locks: { inner: agent }, want: 'Locked' })
  ops(G, 'dirtySequences lists every touched sequence once, in first-touched order', r, [
    { op: 'addSequence', sequence: emptySeq('qA') },
    { op: 'addMarker', sequence: SEQ, marker: { id: 'mm', at: 1, label: 'x', kind: 'marker' } },
    { op: 'addMarker', sequence: 'qA', marker: { id: 'mq', at: 1, label: 'x', kind: 'marker' } },
    { op: 'removeSequence', sequence: 'q9' },
    mv('c1', 100),
  ])
  ops(G, 'setAsset and addAsset leave dirtySequences empty', two, [{ op: 'addAsset', asset: asset('a2', 90) }, { op: 'setAsset', asset: 'a2', patch: { proxy: 'p.mp4' } }])
}

const inverseTable = (): Array<[string, WireState, Op[]]> => {
  const b = rich()
  const nested = emptySeq('q-nested', 'B-roll')
  return [
    ['addTrack', b, [{ op: 'addTrack', sequence: SEQ, kind: 'video', name: 'V2', id: 'tV2' }]],
    ['addTrack at an index', b, [{ op: 'addTrack', sequence: SEQ, kind: 'video', name: 'V0', id: 'tV0', index: 1 }]],
    ['addItem', b, [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c3', 60, 0, 10) }]],
    ['moveItem', b, [mv('c1', 100, { expect: 1 })]],
    ['moveItem across tracks', b, [mv('c2', 0, { track: A1 })]],
    ['trimItem start', b, [{ op: 'trimItem', sequence: SEQ, item: 'c2', edge: 'start', to: 40 }]],
    ['trimItem end', b, [{ op: 'trimItem', sequence: SEQ, item: 'k', edge: 'end', to: 10 }]],
    ['splitItem', b, [{ op: 'splitItem', sequence: SEQ, item: 'c1', at: 15, rightId: 'c1b' }]],
    ['deleteItem', b, [{ op: 'deleteItem', sequence: SEQ, item: 'c1', expect: 1 }]],
    ['setItem', b, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { volumeDb: -3, transform: { x: 50 } } }]],
    ['setItem caption', b, [{ op: 'setItem', sequence: SEQ, item: 'k', patch: { text: 'bye', style: 'bold' } }]],
    ['addMarker', b, [{ op: 'addMarker', sequence: SEQ, marker: { id: 'm5', at: 5, label: 'intro', kind: 'chapter' } }]],
    ['removeMarker', b, [{ op: 'removeMarker', sequence: SEQ, marker: 'mk0' }]],
    ['addComment', b, [{ op: 'addComment', sequence: SEQ, comment: comment('m2') }]],
    ['removeComment', b, [{ op: 'removeComment', sequence: SEQ, comment: 'm1' }]],
    ['setComment', b, [{ op: 'setComment', sequence: SEQ, comment: 'm1', patch: { status: 'resolved', resolution: 'done' } }]],
    ['setComment at', b, [{ op: 'setComment', sequence: SEQ, comment: 'm1', patch: { at: 90 } }]],
    ['addAsset', b, [{ op: 'addAsset', asset: asset('a2', 90) }]],
    ['removeAsset', b, [{ op: 'removeAsset', asset: 'a9' }]],
    ['setAsset', b, [{ op: 'setAsset', asset: 'a1', patch: { proxy: 'cache/a1.mp4', missing: true } }]],
    ['addSequence', b, [{ op: 'addSequence', sequence: nested }]],
    ['removeSequence', b, [{ op: 'removeSequence', sequence: 'q9' }]],
    ['removeSequence of the main one, with its clips', b, [{ op: 'removeSequence', sequence: SEQ }]],
    ['removeSequence after its clip was moved, and of the clip that held it', filled(), [
      { op: 'addItem', sequence: SEQ, track: V1, item: { id: 'n1', type: 'sequence', start: 200, sequence: 'q-child', in: 0, out: 60 } },
      { op: 'moveItem', sequence: 'q-child', item: 'inner', start: 40 },
      { op: 'deleteItem', sequence: SEQ, item: 'n1' },
      { op: 'removeSequence', sequence: 'q-child' },
    ]],
    ['setSequence', b, [{ op: 'setSequence', sequence: 'q9', patch: { name: 'Teaser' } }]],
    ['removeTrack', b, [{ op: 'deleteItem', sequence: SEQ, item: 'k' }, { op: 'removeTrack', sequence: SEQ, track: CC }]],
    ['a mixed batch touching one item repeatedly', b, [
      mv('c1', 100),
      { op: 'splitItem', sequence: SEQ, item: 'c1', at: 110, rightId: 'r' },
      { op: 'trimItem', sequence: SEQ, item: 'r', edge: 'end', to: 125 },
      { op: 'deleteItem', sequence: SEQ, item: 'c2' },
      { op: 'addItem', sequence: SEQ, track: V1, item: clip('c4', 30, 0, 20) },
      { op: 'setItem', sequence: SEQ, item: 'c1', patch: { volumeDb: 2 } },
    ]],
    ['a swap whose undo needs an atomic restore', b, [mv('c1', 100), mv('c2', 0), mv('c1', 30)]],
    ['removeTrack T then addTrack U in one batch', b, [{ op: 'removeTrack', sequence: SEQ, track: A1 }, { op: 'addTrack', sequence: SEQ, kind: 'video', name: 'V2', id: 'tU' }]],
    ['deleting from T, removing T, adding U and filling U in one batch', b, [
      { op: 'deleteItem', sequence: SEQ, item: 'k' },
      { op: 'removeTrack', sequence: SEQ, track: CC },
      { op: 'addTrack', sequence: SEQ, kind: 'video', name: 'V2', id: 'tU' },
      mv('c1', 0, { track: 'tU' }),
      { op: 'addItem', sequence: SEQ, track: 'tU', item: clip('c9', 50, 0, 10) },
    ]],
    ['markers, comments and sequences added and removed together', b, [
      { op: 'addMarker', sequence: SEQ, marker: { id: 'm6', at: 6, label: 'f', kind: 'marker' } },
      { op: 'removeMarker', sequence: SEQ, marker: 'mk0' },
      { op: 'addSequence', sequence: emptySeq('qA') },
      { op: 'removeSequence', sequence: 'q9' },
      { op: 'removeComment', sequence: SEQ, comment: 'm1' },
      { op: 'addComment', sequence: SEQ, comment: comment('m7') },
    ]],
  ]
}

function inverses() {
  const F = 'inverse'
  for (const [name, state, list] of inverseTable()) {
    const fwd = ops(F, `forward: ${name}`, state, list)
    ops(F, `inverse of ${name} restores the state (versions climb, R14)`, after(fwd), inverseOf(fwd))
  }

  // Inverses stay exact when someone else appended after the batch (R15/R19: index on add ops).
  const G = 'inverse-order'
  const b = twoClips()
  const add = ops(G, 'agent adds track tA2', b, [{ op: 'addTrack', sequence: SEQ, kind: 'audio', name: 'A2', id: 'tA2' }], { actor: agent })
  const later = ops(G, 'human then adds track tA3', after(add), [{ op: 'addTrack', sequence: SEQ, kind: 'audio', name: 'A3', id: 'tA3' }])
  ops(G, 'undoing the agent track add leaves the later track in place', after(later), inverseOf(add), { actor: agent })

  const base = build(twoClips(), [
    { op: 'addMarker', sequence: SEQ, marker: { id: 'm1', at: 1, label: 'a', kind: 'chapter' } },
    { op: 'addMarker', sequence: SEQ, marker: { id: 'm2', at: 2, label: 'b', kind: 'chapter' } },
    { op: 'addSequence', sequence: emptySeq('qA', 'A') },
    { op: 'addSequence', sequence: emptySeq('qB', 'B') },
  ])
  const agentBatch = ops(G, 'agent adds marker m3 and sequence qC', base, [
    { op: 'addMarker', sequence: SEQ, marker: { id: 'm3', at: 3, label: 'c', kind: 'chapter' } },
    { op: 'addSequence', sequence: emptySeq('qC', 'C') },
  ], { actor: agent })
  const humanBatch = ops(G, 'human then adds marker m4 and sequence qD', after(agentBatch), [
    { op: 'addMarker', sequence: SEQ, marker: { id: 'm4', at: 4, label: 'd', kind: 'chapter' } },
    { op: 'addSequence', sequence: emptySeq('qD', 'D') },
  ])
  ops(G, 'undoing the agent batch removes only m3 and qC and keeps the order of the rest', after(humanBatch), inverseOf(agentBatch), { actor: agent })
  const rm = ops(G, 'removing a middle marker and sequence directly', base, [
    { op: 'removeMarker', sequence: SEQ, marker: 'm1' },
    { op: 'removeSequence', sequence: 'qA' },
  ])
  ops(G, 'the inverse of a middle removal puts both back at their index', after(rm), inverseOf(rm))
}

// ---------------------------------------------------------------------------------------------------------------
// ops: scale (5,000 items)

function scale() {
  const F = 'scale'
  const big = emptyState()
  const items: Item[] = []
  for (let i = 0; i < 5000; i++) items.push({ ...clip(`p${i}`, i * 10, 0, 10), version: 1 } as Item)
  big.sequences[0]!.tracks[0]!.items = items
  ops(F, '5,000-item track: a mixed batch of set, move, trim, split, delete and add', big, [
    { op: 'setItem', sequence: SEQ, item: 'p2500', patch: { volumeDb: -3 }, expect: 1 },
    { op: 'moveItem', sequence: SEQ, item: 'p0', start: 50000 },
    { op: 'trimItem', sequence: SEQ, item: 'p2', edge: 'end', to: 25 },
    { op: 'splitItem', sequence: SEQ, item: 'p4999', at: 49995, rightId: 'p5000' },
    { op: 'deleteItem', sequence: SEQ, item: 'p1' },
    { op: 'addItem', sequence: SEQ, track: V1, item: clip('p5001', 50010, 0, 10) },
    { op: 'moveItem', sequence: SEQ, item: 'p3000', start: 1, track: A1 },
  ], { probe: ['p2500', 'p0', 'p2', 'p4999', 'p5000', 'p5001', 'p3000'] })
}

// ---------------------------------------------------------------------------------------------------------------
// ops: keyframes, colour, effects and linked copies

function keyOps() {
  const F = 'keys'
  const two = twoClips()
  const set = (item: string, patch: Record<string, unknown>, extra: Record<string, unknown> = {}): Op => ({ op: 'setItem', sequence: SEQ, item, patch, ...extra }) as Op
  const xKeys = { keys: [{ f: 0, v: 0 }, { f: 20, v: 100, ease: 'inOut' }] }
  const flash = (id: string) => ({ id, effect: 'flash', on: true, settings: { at: 0, length: 5, strength: 1, color: '#ffffff' }, channels: { wash: [{ f: 0, v: 1, ease: 'out' }, { f: 5, v: 0 }] } })
  const punch = (id: string) => ({ id, effect: 'zoomPunch', on: true, settings: { at: 4, length: 6, strength: 0.2 }, channels: { scale: [{ f: 4, v: 1 }, { f: 6, v: 1.2, ease: 'out' }, { f: 9, v: 1 }] } })
  const glow = (id: string, over: Record<string, unknown> = {}) => ({ id, effect: 'effects/글로우 효과.html', on: true, settings: { strength: { keys: [{ f: 0, v: 0 }, { f: 10, v: 1 }] }, tint: '#ff0000', soft: true }, ...over })

  const keyed = ops(F, 'setItem sets keyed transform values', two, [set('c1', { transform: { x: xKeys, opacity: { keys: [{ f: 0, v: 0 }, { f: 10, v: 1 }] } } })])
  ops(F, 'undo of the keyed transform set', after(keyed), inverseOf(keyed))
  const vol = ops(F, 'setItem sets keyed volume', two, [set('c1', { volumeDb: { keys: [{ f: 0, v: 0 }, { f: 30, v: -60, ease: 'in' }] } })])
  ops(F, 'a plain number after keyed volume clears the keys', after(vol), [set('c1', { volumeDb: -6 })])
  ops(F, 'undo of the keyed volume set', after(vol), inverseOf(vol))

  const col = ops(F, 'setItem merges a colour patch into a new colour block', two, [set('c1', { color: { exposure: 1, contrast: { keys: [{ f: 0, v: 0 }, { f: 30, v: 0.5 }] } } })])
  const col2 = ops(F, 'setItem merges a second colour patch shallowly', after(col), [set('c1', { color: { saturation: -0.5, exposure: 0.5 } })])
  const colOff = ops(F, 'setItem colour null removes the colour block', after(col2), [set('c1', { color: null })])
  ops(F, 'undo of the colour merge', after(col2), inverseOf(col2))
  ops(F, 'undo of the colour removal', after(colOff), inverseOf(colOff))

  const fxSet = ops(F, 'setItem replaces the effects list', two, [set('c1', { effects: [flash('e1'), punch('e2')] })])
  const fxRep = ops(F, 'setItem replaces an existing effects list wholesale', after(fxSet), [set('c1', { effects: [punch('e3')] })])
  ops(F, 'undo of the effects replacement', after(fxRep), inverseOf(fxRep))

  // Subject on top: c2 is a copy of c1.
  const linked = build(two, [set('c2', { linkedTo: 'c1' })])
  const lt = ops(F, 'linked copy follows a transform edit', linked, [set('c1', { transform: { x: xKeys, rotation: 15 } })])
  ops(F, 'undo of the linked transform edit restores both clips', after(lt), inverseOf(lt))
  const lc = ops(F, 'linked copy follows a colour edit', linked, [set('c1', { color: { exposure: 1, vibrance: 0.3 } })])
  ops(F, 'undo of the linked colour edit restores both clips', after(lc), inverseOf(lc))
  const le = ops(F, 'linked copy follows an effects edit', linked, [set('c1', { effects: [flash('e1')] })])
  ops(F, 'undo of the linked effects edit restores both clips', after(le), inverseOf(le))
  // Stage 3: a page effect rides in the same list, so the mirror copies it as it copies presets.
  const lp = ops(F, 'linked copy follows a page effects edit', linked, [set('c1', { effects: [flash('e1'), glow('e2')] })])
  ops(F, 'undo of the linked page effects edit restores both clips', after(lp), inverseOf(lp))
  const lr = ops(F, 'linked copy loses a colour block the original lost', build(linked, [set('c1', { color: { exposure: 1 } })]), [set('c1', { color: null })])
  ops(F, 'undo of the linked colour removal', after(lr), inverseOf(lr))
  ops(F, 'a linked edit that leaves the linked fields alone leaves the copy', linked, [set('c1', { volumeDb: -3 })])
  ops(F, 'an edit on the linked copy leaves the original', linked, [set('c2', { transform: { x: 40 }, color: { exposure: 1 } })])
  ops(F, 'a linked copy held by another run refuses the whole edit', linked, [set('c1', { transform: { x: 40 } })], { actor: agent, locks: { c2: human }, want: 'Locked' })
  ops(F, 'a linked copy held by the same run is edited with its original', linked, [set('c1', { transform: { x: 40 } })], { actor: agent, locks: { c2: agent } })
  ops(F, 'a clip linked to itself is edited once, not mirrored onto itself', build(two, [set('c1', { linkedTo: 'c1' })]), [set('c1', { transform: { x: 40 } })])

  // Keys live in the item's own key time (source frames), so cuts rewrite none.
  const withKeys = build(two, [set('c1', { transform: { x: xKeys }, color: { exposure: { keys: [{ f: 0, v: 0 }, { f: 25, v: 1 }] } }, effects: [flash('e1')] })])
  ops(F, 'split keeps keys on both halves', withKeys, [{ op: 'splitItem', sequence: SEQ, item: 'c1', at: 12, rightId: 'r' }])
  ops(F, 'trim of a keyed clip start rewrites no keys', withKeys, [{ op: 'trimItem', sequence: SEQ, item: 'c1', edge: 'start', to: 8 }])
  ops(F, 'trim of a keyed clip end rewrites no keys', withKeys, [{ op: 'trimItem', sequence: SEQ, item: 'c1', edge: 'end', to: 20 }])
  const sceneKeyed = build(mixed(), [set('s1', { transform: { opacity: { keys: [{ f: 0, v: 0 }, { f: 20, v: 1 }] }, x: xKeys } })])
  ops(F, 'a scene trimmed at its start keeps its keys', sceneKeyed, [{ op: 'trimItem', sequence: SEQ, item: 's1', edge: 'start', to: 115 }])
  ops(F, 'a scene split keeps its keys on both halves', sceneKeyed, [{ op: 'splitItem', sequence: SEQ, item: 's1', at: 115, rightId: 's2' }])

  ops(F, 'unsorted keys are Invalid', two, [set('c1', { transform: { x: { keys: [{ f: 10, v: 0 }, { f: 5, v: 1 }] } } })], { want: 'Invalid' })
  ops(F, 'keys on one frame are Invalid', two, [set('c1', { transform: { x: { keys: [{ f: 5, v: 0 }, { f: 5, v: 1 }] } } })], { want: 'Invalid' })
  ops(F, 'a keyed opacity out of range is Invalid', two, [set('c1', { transform: { opacity: { keys: [{ f: 0, v: 0 }, { f: 5, v: 1.5 }] } } })], { want: 'Invalid' })
  ops(F, 'two effects with one id are Invalid', two, [set('c1', { effects: [flash('e1'), punch('e1')] })], { want: 'Invalid' })
  ops(F, 'colour on a scene is Invalid', mixed(), [set('s1', { color: { exposure: 1 } })], { want: 'Invalid' })
  ops(F, 'effects on a scene are Invalid', mixed(), [set('s1', { effects: [flash('e1')] })], { want: 'Invalid' })
  ops(F, 'a page effect outside effects/ is Invalid', two, [set('c1', { effects: [glow('e1', { effect: 'glow.html' })] })], { want: 'Invalid' })
  ops(F, 'a page effect path with .. is Invalid', two, [set('c1', { effects: [glow('e1', { effect: 'effects/../glow.html' })] })], { want: 'Invalid' })
  ops(F, 'a page effect setting named ovs_ is Invalid', two, [set('c1', { effects: [glow('e1', { settings: { ovs_time: 1 } })] })], { want: 'Invalid' })
  // Paths Windows would read as another file (a . part, a name ending in a dot), a drive or stream colon; a setting
  // name a page's props object would take for its prototype (own property, as JSON.parse gives it).
  ops(F, 'a page effect path with a . part is Invalid', two, [set('c1', { effects: [glow('e1', { effect: 'effects/./glow.html' })] })], { want: 'Invalid' })
  ops(F, 'a page effect name ending in a dot is Invalid', two, [set('c1', { effects: [glow('e1', { effect: 'effects/glow.' })] })], { want: 'Invalid' })
  ops(F, 'a page effect path with a colon is Invalid', two, [set('c1', { effects: [glow('e1', { effect: 'effects/c:glow.html' })] })], { want: 'Invalid' })
  ops(F, 'a page effect setting named __proto__ is Invalid', two, [set('c1', { effects: [glow('e1', { settings: JSON.parse('{"__proto__":1}') })] })], { want: 'Invalid' })
  ops(F, 'a page effect and a preset with one id are Invalid', two, [set('c1', { effects: [flash('e1'), glow('e1')] })], { want: 'Invalid' })
  ops(F, 'a colour value out of range is Invalid', two, [set('c1', { color: { exposure: 4 } })], { want: 'Invalid' })
  ops(F, 'a colour patch that is not an object is Invalid', two, [set('c1', { color: 5 })], { want: 'Invalid' })
}

// ---------------------------------------------------------------------------------------------------------------
// ops: clip speed (stage 2). Trims and splits keep a clip's map (speedCut, duration; never its keys) and the engine
// sets in/out to the range the map shows; linked copies follow by the rule in Open-VFX-Studio-dev
// plans/2026-12-17-clip-speed ("Linked copies").

function speedOps() {
  const F = 'speed'
  const set = (item: string, patch: Record<string, unknown>): Op => ({ op: 'setItem', sequence: SEQ, item, patch }) as Op
  const trim = (item: string, edge: 'start' | 'end', to: number): Op => ({ op: 'trimItem', sequence: SEQ, item, edge, to })
  const cut = (item: string, at: number, rightId: string): Op => ({ op: 'splitItem', sequence: SEQ, item, at, rightId })
  /** c1 [20,50) in 10..40 and c2 [200,230) on V1; a second video a2, a still im and a 40-frame video s40. */
  const base = build(emptyState(), [
    { op: 'addAsset', asset: asset('a2', 300) },
    { op: 'addAsset', asset: asset('im', 1, { kind: 'image', path: 'media/im.png' }) },
    { op: 'addAsset', asset: asset('s40', 40) },
    { op: 'addItem', sequence: SEQ, track: V1, item: clip('c1', 20, 10, 40) },
    { op: 'addItem', sequence: SEQ, track: V1, item: clip('c2', 200, 100, 130) },
  ])
  const sped = (speed: number, from: number, duration: number) => build(base, [set('c1', { speed, speedFrom: from, duration })])

  const s05 = ops(F, 'set speed 0.5 by setItem', base, [set('c1', { speed: 0.5, speedFrom: 10, duration: 60, asset: 'a1', in: 10, out: 40 })])
  ops(F, 'undo of set speed 0.5', after(s05), inverseOf(s05))
  const half = after(s05)
  ops(F, 'trim end of a 0.5x clip', half, [trim('c1', 'end', 61)])
  ops(F, 'trim start of a 0.5x clip adds to speedCut', half, [trim('c1', 'start', 35)])
  ops(F, 'trim start back out past the map start', half, [trim('c1', 'start', 10)])
  ops(F, 'a start trimmed back to the map start drops speedCut', build(half, [trim('c1', 'start', 35)]), [trim('c1', 'start', 20)])
  ops(F, 'trim end of a reversed clip past the source start is Invalid', sped(-0.5, 40, 60), [trim('c1', 'end', 120)], { want: 'Invalid' })
  const quarter = ops(F, 'split of a 0.25x clip between source frames is seamless', sped(0.25, 10, 120), [cut('c1', 41, 'r')])
  ops(F, 'undo of the 0.25x split', after(quarter), inverseOf(quarter))
  ops(F, 'reverse split is seamless', sped(-0.5, 40, 60), [cut('c1', 31, 'r')])
  ops(F, 'trim start of a reversed clip adds to speedCut', sped(-0.5, 40, 60), [trim('c1', 'start', 31)])
  ops(F, 'trim end of a reversed clip', sped(-0.5, 40, 60), [trim('c1', 'end', 61)])
  ops(F, 'trim start of a reversed clip back out past the map start', sped(-0.5, 40, 60), [trim('c1', 'start', 10)])
  const ramp = withSpeed({ ...clip('c1', 20, 10, 40), version: 1 }, { keys: [{ f: 0, v: 1, ease: 'inOut' }, { f: 20, v: 0.5 }] }, 180)
  const ramped = build(base, [set('c1', { speed: ramp.speed, speedFrom: ramp.speedFrom, duration: ramp.duration })])
  ops(F, 'a ramp clip split keeps its keys', ramped, [cut('c1', 30, 'r')])
  ops(F, 'a ramp clip trimmed at its start keeps its keys', ramped, [trim('c1', 'start', 27)])
  ops(F, 'addItem with speed fields stores the range the map shows', base, [{ op: 'addItem', sequence: SEQ, track: V1, item: { ...clip('n', 100, 0, 1), speed: 2, speedFrom: 50, duration: 10 } }])
  // A clip with speed is at most four hours at 240 fps long (3,456,000 frames), however long its source.
  const long = build(base, [{ op: 'addAsset', asset: asset('long', 400000) }])
  const tenth = (duration: number): Op => ({ op: 'addItem', sequence: SEQ, track: V1, item: { ...clip('n', 300, 0, 1, 'long'), speed: 0.1, speedFrom: 0, duration } })
  ops(F, 'a speed clip of four hours at 240 fps is allowed', long, [tenth(3456000)], { probe: ['n'] })
  ops(F, 'a speed clip one frame longer than four hours at 240 fps is Invalid', long, [tenth(3456001)], { want: 'Invalid' })

  ops(F, 'speed on an image clip is refused', build(base, [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('p', 100, 0, 30, 'im') }]), [set('p', { speed: 0.5, speedFrom: 0, duration: 60 })], { want: 'Invalid' })
  ops(F, 'a speed clip running into the next is Overlap', half, [set('c1', { duration: 200 })], { want: 'Overlap' })
  const smooth = ops(F, 'smooth on a slowed clip', half, [set('c1', { smooth: true })])
  ops(F, 'undo of smooth', after(smooth), inverseOf(smooth))
  const flowing = after(smooth)
  ops(F, 'smooth comes with the speed', base, [set('c1', { speed: 0.5, speedFrom: 10, duration: 60, smooth: true })])
  ops(F, 'smooth on a clip without speed is Invalid', base, [set('c1', { smooth: true })], { want: 'Invalid' })
  ops(F, 'smooth false is Invalid', half, [set('c1', { smooth: false })], { want: 'Invalid' })
  ops(F, 'smooth null removes it', flowing, [set('c1', { smooth: null })])
  ops(F, 'smooth stays with another speed', flowing, [set('c1', { speed: 0.25 })])
  ops(F, 'speed null removes smooth too', flowing, [set('c1', { speed: null })])
  ops(F, 'both halves of a split stay smooth', flowing, [cut('c1', 41, 'r')])
  ops(F, 'asset swap on a speed clip moves speedFrom', half, [set('c1', { asset: 'a2', in: 50, out: 80 })])
  ops(F, 'asset swap on a speed clip must keep out - in', half, [set('c1', { asset: 'a2', in: 50, out: 81 })], { want: 'Invalid' })
  ops(F, 'asset swap with speedFrom given and the range it shows takes it', half, [set('c1', { asset: 'a2', in: 52, out: 82, speedFrom: 52 })])
  // in/out of a clip with speed are the range its map shows: a range the map would overwrite is refused, not ignored.
  ops(F, 'asset swap with speedFrom and another range is Invalid', half, [set('c1', { asset: 'a2', in: 50, out: 80, speedFrom: 52 })], { want: 'Invalid' })
  ops(F, 'a range set with a new speed is Invalid', base, [set('c1', { asset: 'a1', in: 0, out: 30, speed: 0.5, speedFrom: 10, duration: 60 })], { want: 'Invalid' })
  ops(F, 'a range set with speed null is kept', half, [set('c1', { asset: 'a1', in: 0, out: 20, speed: null })])
  const off = ops(F, 'speed null removes the group', build(half, [trim('c1', 'start', 35)]), [set('c1', { speed: null })])
  ops(F, 'undo of speed null', after(off), inverseOf(off))
  ops(F, 'speed null with another speed field is Invalid', half, [set('c1', { speed: null, speedFrom: 12 })], { want: 'Invalid' })
  ops(F, 'speedCut null removes it', build(half, [trim('c1', 'start', 35)]), [set('c1', { speedCut: null })])
  ops(F, 'setItem speedCut 0 is written as absent', build(half, [trim('c1', 'start', 35)]), [set('c1', { speedCut: 0 })])
  ops(F, 'addItem with speedCut 0 writes it as absent', base, [{ op: 'addItem', sequence: SEQ, track: V1, item: { ...clip('n', 100, 50, 60), speed: 0.5, speedFrom: 50, speedCut: 0, duration: 20 } }])

  // Subject on top: k1 on track v2 is a copy of c1 (the whole of it, or starting later). A speed edit gives the copy
  // the original's timing; trims and a new source of the original leave it; a split splits it at the same frame.
  const linked = (offset: number, copyAsset = 'a1') =>
    build(base, [
      { op: 'addTrack', sequence: SEQ, kind: 'video', name: 'Subject', id: 'v2' },
      { op: 'addItem', sequence: SEQ, track: 'v2', item: { ...clip('k1', 20 + offset, 10 + offset, 40, copyAsset), linkedTo: 'c1', audio: false } },
    ])
  const speedSet = set('c1', { speed: 0.5, speedFrom: 10, duration: 60 })
  const follow = ops(F, 'linked copy follows speed', linked(0), [speedSet])
  ops(F, 'undo of a speed change restores the copy', after(follow), inverseOf(follow))
  ops(F, 'a linked copy starting later takes speedCut plus its offset', linked(10), [speedSet])
  ops(F, 'a copy held by another run refuses the speed edit', linked(0), [speedSet], { actor: agent, locks: { k1: human }, want: 'Locked' })
  const both = after(follow)
  ops(F, 'a linked copy is smooth with its original', both, [set('c1', { smooth: true })])
  ops(F, 'a linked copy stops being smooth with its original', build(both, [set('c1', { smooth: true })]), [set('c1', { smooth: null })])
  ops(F, 'a linked copy takes the timing of a speed change whatever its own length', build(both, [trim('k1', 'end', 60)]), [set('c1', { speed: 0.25 })])
  ops(F, 'a copy whose source is another asset refuses the speed edit', linked(0, 's40'), [set('c1', { speed: 2, speedFrom: 10, duration: 30 })], { want: 'Invalid' })
  ops(F, 'a copy starting after its original ends refuses the speed edit', linked(25), [set('c1', { speed: 2, speedFrom: 10, duration: 15 })], { want: 'Invalid' })
  const held = { actor: agent, locks: { k1: human } }
  ops(F, 'trim start of original with speed keeps copy', both, [trim('c1', 'start', 35)], held)
  ops(F, 'trim end of original with speed keeps copy', both, [trim('c1', 'end', 61)], held)
  // A split of the original splits each copy at the same frame and links the right half to the new piece (id
  // `<rightId>-<copy id>`), so a later speed edit on either piece keeps its own copy.
  const splitBoth = ops(F, 'split of original with speed splits its copy too', both, [cut('c1', 41, 'r')])
  ops(F, 'undo of a split that split the copy', after(splitBoth), inverseOf(splitBoth))
  ops(F, 'a speed edit on the left piece after a split leaves the right copy', after(splitBoth), [set('c1', { speed: 0.25 })])
  ops(F, 'a held copy refuses the split of its original', both, [cut('c1', 41, 'r')], { ...held, want: 'Locked' })
  ops(F, 'split of an original without speed splits its copy too', linked(0), [cut('c1', 30, 'r')])
  ops(F, 'a copy starting after the split point goes to the right piece', linked(25), [cut('c1', 41, 'r')])
  ops(F, 'a copy ending before the split point stays with the left piece', build(linked(0), [trim('k1', 'end', 30)]), [cut('c1', 41, 'r')])
  ops(F, 'a taken id for the right half of a copy is Invalid', build(linked(0), [{ op: 'addItem', sequence: SEQ, track: V1, item: clip('r-k1', 100, 0, 10) }]), [cut('c1', 30, 'r')], { want: 'Invalid' })
  const swap = ops(F, 'asset swap of original with speed leaves the copy', both, [set('c1', { asset: 'a2', in: 50, out: 80 })], held)
  ops(F, 'asset swap with speedFrom of the original leaves the copy', both, [set('c1', { asset: 'a2', in: 50, out: 80, speedFrom: 50 })], held)
  ops(F, 'a speed patch that leaves a held copy in step does not touch it', both, [set('c1', { speed: 0.5 })], held)
  // Two copies: k1 on v2, k2 on v3. Every copy's lock is checked before any copy's range.
  const twoCopies = (asset1: string, asset2: string) =>
    build(linked(0, asset1), [
      { op: 'addTrack', sequence: SEQ, kind: 'video', name: 'Subject 2', id: 'v3' },
      { op: 'addItem', sequence: SEQ, track: 'v3', item: { ...clip('k2', 20, 10, 40, asset2), linkedTo: 'c1', audio: false } },
    ])
  const fast = set('c1', { speed: 2, speedFrom: 10, duration: 30 })
  ops(F, 'a held copy refuses as Locked before another copy that cannot follow', twoCopies('s40', 'a1'), [fast], { actor: agent, locks: { k2: human }, want: 'Locked' })
  ops(F, 'of two copies that cannot follow the first in track order is named', twoCopies('s40', 's40'), [fast], { want: 'Invalid' })
  ops(F, 'two copies both follow a speed edit', twoCopies('a1', 'a1'), [fast])
  ops(F, 'undo of the asset swap of the original', after(swap), inverseOf(swap))
  // The copy's frames are counted in its own asset: after a swap of the original it cannot take the original's map.
  ops(F, 'a copy of another asset than its original refuses a speed edit', after(swap), [set('c1', { speed: 0.25 })], { want: 'Invalid' })
  ops(F, 'a copy of another asset than its original refuses speed null', after(swap), [set('c1', { speed: null })], { want: 'Invalid' })
  ops(F, 'the original losing speed takes it off the copy', both, [set('c1', { speed: null })])
  ops(F, 'a copy starting later ends with its original when the original loses speed', build(linked(10), [speedSet]), [set('c1', { speed: null })])
  ops(F, 'a copy without speed takes it from a trimmed original', build(linked(0), [trim('c1', 'start', 25)]), [set('c1', { speed: 0.5, speedFrom: 15, duration: 50 })])
  // Speed off where the range it showed would run into the next item: the clip ends there (no ripple), and so does its
  // linked copy. c1 at 2x is [20,35) showing 10..39; the next clip n starts at 40.
  const nextAt40 = { op: 'addItem', sequence: SEQ, track: V1, item: clip('n', 40, 100, 130) } as Op
  const fast15 = set('c1', { speed: 2, speedFrom: 10, duration: 15 })
  const offAtNext = ops(F, 'speed null ends the kept range at the next item', build(base, [fast15, nextAt40]), [set('c1', { speed: null })])
  ops(F, 'undo of speed null ended at the next item', after(offAtNext), inverseOf(offAtNext))
  ops(F, 'speed null with room for the whole range keeps it', build(base, [fast15]), [set('c1', { speed: null })])
  ops(F, 'a linked copy ends with its original when speed null ends it at the next item', build(linked(0), [fast15, nextAt40]), [set('c1', { speed: null })])
}

// ---------------------------------------------------------------------------------------------------------------
// history: undo plans

function history() {
  const F = 'undo-plan'

  {
    const w = new World()
    const run = agentRun(w)
    hist(F, 'undoes an agent run of 3 entries as one coalesced restoreItems', w, { runId: run }, {
      check: (e) => {
        if ((e.conflicts as Json[]).length !== 0) throw new Error('unexpected conflicts')
      },
    })
    hist(F, 'the same run undone with the R35 guard off gives the same plan', w, { runId: run }, { withState: false })
    hist(F, 'undoes one entry of the run by id', w, { entryId: 'h4' })
    hist(F, 'undoing only the first entry of a run conflicts with the later entry of the run on the same item', w, { entryId: 'h2' })
  }
  {
    const w = new World()
    const run = agentRun(w)
    w.apply([mv('c3', 250)], human, 'nudge c3', null)
    const c = hist(F, 'a clip the human edited after the run is a conflict; without force nothing is applied', w, { runId: run }, { check: (e) => assertEq(e.conflicts, ['c3']) })
    void c
    hist(F, 'with force the rest of the run is undone and the human edit stays', w, { runId: run }, { force: true, check: (e) => assertEq(e.conflicts, ['c3']) })
  }
  {
    const w = new World()
    w.beginRun('r1', agent, 'restructure')
    w.apply([{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c4', 120, 0, 10) }], agent, 'add c4', 'r1')
    w.apply([mv('c2', 300)], agent, 'move c2', 'r1')
    w.apply([{ op: 'deleteItem', sequence: SEQ, item: 'c2' }, mv('c4', 130)], agent, 'delete c2, move c4', 'r1')
    w.endRun('r1')
    hist(F, 'removes items the run created and re-creates items it deleted above any version they had', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, []) })
  }
  {
    const w = new World()
    w.beginRun('r1', agent, 'cleanup')
    w.apply([{ op: 'deleteItem', sequence: SEQ, item: 'c1' }], agent, 'delete c1', 'r1')
    w.apply([mv('c2', 300)], agent, 'move c2', 'r1')
    w.apply([mv('c3', 400)], agent, 'move c3', 'r1')
    w.apply([{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c1', 500, 0, 10) }], human, 'my own c1', null)
    w.apply([{ op: 'deleteItem', sequence: SEQ, item: 'c2' }], human, 'drop c2', null)
    hist(F, 'an item the run deleted but someone re-created, or deleted after the run, is a conflict', w, { runId: 'r1' }, { check: (e) => assertEq([...(e.conflicts as string[])].sort(), ['c1', 'c2']) })
    hist(F, 'with force the non-conflicting items are still undone', w, { runId: 'r1' }, { force: true })
  }
  {
    const w = new World()
    const before = w.snapshot()
    void before
    w.beginRun('r1', agent, 'retrack')
    w.apply([{ op: 'removeTrack', sequence: SEQ, track: CC }], agent, 'remove CC', 'r1')
    w.apply([{ op: 'addTrack', sequence: SEQ, kind: 'video', name: 'V2', id: 'tU' }], agent, 'add V2', 'r1')
    w.apply([mv('c1', 0, { track: 'tU' })], agent, 'c1 onto V2', 'r1')
    hist(F, 'undoes track removal and addition across entries in reverse order', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, []) })
  }
  {
    const w = new World()
    const run = agentRun(w)
    const last = w.entries.at(-1)!
    w.undo({ entryId: last.id })
    hist(F, 'an entry that was already undone has nothing left to undo', w, { entryId: last.id }, { check: (e) => assertEq(e.ops, []) })
    hist(F, 'undoing the rest of a run counts the earlier undo of its entry as part of the run', w, { runId: run }, { check: (e) => assertEq(e.conflicts, []) })
  }
  {
    const w = new World()
    w.beginRun('r1', agent, 'shuffle')
    w.apply([mv('c1', 100)], agent, 'move c1', 'r1')
    w.apply([mv('c1', 110)], agent, 'move c1 again', 'r1')
    w.apply([mv('c2', 300)], agent, 'move c2', 'r1')
    w.apply([{ op: 'deleteItem', sequence: SEQ, item: 'c1' }], human, 'delete c1', null)
    w.apply([{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c1', 500, 0, 10) }], human, 'my c1', null)
    w.apply([{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { volumeDb: -1 } }], human, 'edit c1', null)
    w.apply([{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { volumeDb: -2 } }], human, 'edit c1 again', null)
    if (w.find('c1')!.version !== 3) throw new Error('ABA setup: c1 should be back at version 3')
    hist(F, 'ABA via id reuse: deleted, re-added and edited back to the same version is still a conflict', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, ['c1']) })
  }
  {
    const w = new World()
    w.beginRun('r1', agent, 'shuffle')
    w.apply([mv('c1', 100)], agent, 'move c1', 'r1')
    w.apply([mv('c1', 110)], agent, 'move c1 again', 'r1')
    w.apply([{ op: 'deleteItem', sequence: SEQ, item: 'c1' }], human, 'delete c1', null)
    w.apply([{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c1', 500, 0, 10) }], human, 'my c1', null)
    hist(F, 'an item whose current version is below the recorded one is a conflict, not a failing plan', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, ['c1']) })
    hist(F, 'with force the below-recorded-version conflict still leaves the human item untouched', w, { runId: 'r1' }, { force: true })
  }
  {
    const w = new World()
    w.beginRun('r1', agent, 'shuffle')
    w.apply([mv('c1', 100)], agent, 'move c1', 'r1')
    w.apply([{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { volumeDb: -9 } }], human, 'quieter c1', null)
    w.apply([mv('c1', 110)], agent, 'move c1 again', 'r1')
    w.apply([mv('c2', 300)], agent, 'move c2', 'r1')
    hist(F, 'a human edit sandwiched between two run entries is a conflict', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, ['c1']) })
    hist(F, 'with force the sandwiched item is skipped and the rest undone', w, { runId: 'r1' }, { force: true })
  }
  {
    const w = new World()
    w.beginRun('r1', agent, 'shuffle')
    w.apply([mv('c1', 100)], agent, 'move c1', 'r1')
    w.unrecorded([{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { volumeDb: -9 } }])
    w.apply([mv('c1', 110)], agent, 'move c1 again', 'r1')
    hist(F, 'a sandwiched edit is detected from versions alone when the history lacks that entry', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, ['c1']) })
  }
  {
    const w = new World()
    w.beginRun('r1', agent, 'add and drop')
    w.apply([{ op: 'addItem', sequence: SEQ, track: V1, item: clip('tmp', 200, 0, 10) }], agent, 'add tmp', 'r1')
    w.apply([{ op: 'deleteItem', sequence: SEQ, item: 'tmp' }], agent, 'delete tmp', 'r1')
    hist(F, 'an item created and deleted inside the target needs no undo', w, { runId: 'r1' }, { check: (e) => assertEq(e.ops, []) })
  }
  {
    const w = new World()
    w.beginRun('r1', agent, 'one batch, many touches')
    w.apply([mv('c1', 100), { op: 'setItem', sequence: SEQ, item: 'c1', patch: { volumeDb: -2 } }, { op: 'splitItem', sequence: SEQ, item: 'c1', at: 110, rightId: 'c1r' }], agent, 'move, set and split c1', 'r1')
    hist(F, 'restoreItems coalescing: one batch touching an item three times undoes to the pre-run snapshot', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, []) })
  }
  {
    const w = new World()
    const run = agentRun(w)
    w.undo({ runId: run })
    hist(F, 'a run that was undone as a whole has an empty plan', w, { runId: run }, { check: (e) => assertEq(e.ops, []) })
    // redo = undo of the undo entry
    const undoEntry = w.entries.at(-1)!
    hist(F, 'undoing the undo entry (redo) restores the run result', w, { entryId: undoEntry.id }, { check: (e) => assertEq(e.conflicts, []) })
  }
  {
    // Ctrl+Z twice on one clip: the second undo is not refused by the first edit's own undone pair.
    const quieter = (v: number): Op => ({ op: 'setItem', sequence: SEQ, item: 'c1', patch: { volumeDb: v } })
    const louder2 = (v: number): Op => ({ op: 'setItem', sequence: SEQ, item: 'c2', patch: { volumeDb: v } })
    const w = new World()
    const a = w.apply([quieter(-3)], human, 'quieter c1', null)
    const b = w.apply([quieter(-6)], human, 'quieter c1 again', null)
    w.undo({ entryId: b.id })
    hist(F, 'edit, edit, undo, undo: the second undo of one clip is conflict free', w, { entryId: a.id }, { check: (e) => assertEq(e.conflicts, []) })
    // Three deep: each undo's pair sits inside the next one.
    const w3 = new World()
    const e1 = w3.apply([quieter(-1)], human, 'c1 -1', null)
    const e2 = w3.apply([quieter(-2)], human, 'c1 -2', null)
    const e3 = w3.apply([quieter(-3)], human, 'c1 -3', null)
    w3.undo({ entryId: e3.id })
    w3.undo({ entryId: e2.id })
    hist(F, 'three edits undone in turn: the third undo of one clip is conflict free', w3, { entryId: e1.id }, { check: (e) => assertEq(e.conflicts, []) })
    // A redo brings the later edit back: undoing the earlier one would lose it.
    const wr = new World()
    const ra = wr.apply([quieter(-3)], human, 'edit A', null)
    const rb = wr.apply([quieter(-6)], human, 'edit B', null)
    wr.undo({ entryId: rb.id })
    wr.undo({ entryId: wr.entries.at(-1)!.id })
    hist(F, 'edit A, edit B, undo B, redo B: undoing A still conflicts', wr, { entryId: ra.id }, { check: (e) => assertEq(e.conflicts, ['c1']) })
    // Back, forward and back again: B's undo was itself undone, and that redo undone too. Nothing of B is left.
    const redone = wr.entries.at(-1)!
    wr.undo({ entryId: redone.id })
    hist(F, 'edit A, edit B, undo B, redo B, undo B: undoing A is conflict free', wr, { entryId: ra.id }, { check: (e) => assertEq(e.conflicts, []) })
    wr.undo({ entryId: wr.entries.at(-1)!.id })
    hist(F, 'B redone a second time: undoing A conflicts again', wr, { entryId: ra.id }, { check: (e) => assertEq(e.conflicts, ['c1']) })
    // The same for a redo: A and B undone, A redone, undone and redone. B can still be redone.
    const wq = new World()
    wq.apply([quieter(-3)], human, 'edit A', null)
    const qa = wq.entries.at(-1)!
    const qb = wq.apply([quieter(-6)], human, 'edit B', null)
    wq.undo({ entryId: qb.id })
    const undidB = wq.entries.at(-1)!
    wq.undo({ entryId: qa.id })
    for (let i = 0; i < 3; i++) wq.undo({ entryId: wq.entries.at(-1)!.id })
    hist(F, 'A undone, redone, undone, redone: redoing B is conflict free', wq, { entryId: undidB.id }, { check: (e) => assertEq(e.conflicts, []) })
    // A forced undo that left the clip out did not undo the later edit on it.
    const wf = new World()
    const fa = wf.apply([quieter(-3)], human, 'edit A', null)
    const fb = wf.apply([quieter(-6), louder2(2)], human, 'edit B', null)
    wf.unrecorded([quieter(-9)])
    wf.undo({ entryId: fb.id }, true)
    hist(F, 'a forced undo that skipped the clip is not a cancelled pair', wf, { entryId: fa.id }, { check: (e) => assertEq(e.conflicts, ['c1']) })
    // The same forced undo is a pair for the clip it did restore.
    const wp = new World()
    const pa = wp.apply([quieter(-3)], human, 'edit A', null)
    const pb = wp.apply([quieter(-6), louder2(2)], human, 'edit B', null)
    wp.apply([louder2(4)], agent, 'louder c2', null)
    wp.undo({ entryId: pb.id }, true)
    hist(F, 'a forced undo is a cancelled pair for the clip it restored', wp, { entryId: pa.id }, { check: (e) => assertEq(e.conflicts, []) })
  }
  {
    const w = new World()
    agentRun(w)
    hist(F, 'an unknown run id throws', w, { runId: 'nope' }, { check: (e) => assertEq(e, { throws: true }) })
    hist(F, 'an unknown entry id throws', w, { entryId: 'nope' }, { check: (e) => assertEq(e, { throws: true }) })
  }
  {
    // entries of two runs interleaved on different items do not interfere
    const w = new World()
    w.beginRun('r1', agent, 'run one')
    w.beginRun('r2', agent, 'run two')
    w.apply([mv('c1', 100)], agent, 'r1 move c1', 'r1')
    w.apply([mv('c2', 200)], agent, 'r2 move c2', 'r2')
    w.apply([mv('c3', 300)], agent, 'r1 move c3', 'r1')
    hist(F, 'two interleaved runs on different items undo independently', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, []) })
    w.apply([mv('c2', 210)], agent, 'r2 move c2 again', 'r2')
    hist(F, 'undoing run two after its own later entry is conflict free', w, { runId: 'r2' }, { check: (e) => assertEq(e.conflicts, []) })
  }
  {
    // items in a second sequence
    const w = new World()
    w.apply([{ op: 'addSequence', sequence: { id: 'q2', name: 'Two', tracks: [{ id: 't2', kind: 'video', name: 'V', muted: false, items: [] }], markers: [], comments: [] } }], human, 'add q2', null)
    w.beginRun('r1', agent, 'edit q2')
    w.apply([{ op: 'addItem', sequence: 'q2', track: 't2', item: clip('d1', 0, 0, 30) }], agent, 'add d1', 'r1')
    w.apply([mv('c1', 100), { op: 'splitItem', sequence: 'q2', item: 'd1', at: 10, rightId: 'd2' }], agent, 'move c1, split d1', 'r1')
    hist(F, 'a run touching items in two sequences undoes both', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, []) })
  }

  // R35: non-item effects are guarded
  const G = 'non-item-guards'
  {
    const w = new World()
    w.beginRun('r1', agent, 'comment pass')
    w.apply([{ op: 'addComment', sequence: SEQ, comment: comment('m1') }], agent, 'add comment', 'r1')
    w.apply([mv('c1', 100)], agent, 'move c1', 'r1')
    w.apply([{ op: 'setComment', sequence: SEQ, comment: 'm1', patch: { status: 'sent' } }], { kind: 'agent', name: 'ovs-core' }, 'send to agent', null)
    hist(G, 'R35 a comment whose status changed after the run is a conflict', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, ['comment:m1']) })
    hist(G, 'R35 with force the comment stays and the rest of the run is undone', w, { runId: 'r1' }, { force: true, check: (e) => assertEq(e.conflicts, ['comment:m1']) })
    hist(G, 'R35 with the guard off (no state passed) the comment is not reported', w, { runId: 'r1' }, { withState: false, check: (e) => assertEq(e.conflicts, []) })
  }
  {
    const w = new World()
    w.apply([{ op: 'addComment', sequence: SEQ, comment: comment('m1') }], human, 'add comment', null)
    w.beginRun('r1', agent, 'resolve')
    w.apply([{ op: 'setComment', sequence: SEQ, comment: 'm1', patch: { status: 'resolved', resolution: 'fixed' } }], agent, 'resolve m1', 'r1')
    hist(G, 'R35 a resolved comment with no later edits is reverted by the undo', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, []) })
    w.apply([{ op: 'setComment', sequence: SEQ, comment: 'm1', patch: { resolution: 'fixed differently' } }], human, 'edit resolution', null)
    hist(G, 'R35 a resolved comment edited afterwards is a conflict', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, ['comment:m1']) })
  }
  {
    // A ripple moves a comment, then the user resolves it: each undo takes back its own field.
    const w = new World()
    w.apply([{ op: 'addComment', sequence: SEQ, comment: comment('m1') }], human, 'add comment', null)
    w.beginRun('r1', agent, 'ripple')
    w.apply([{ op: 'setComment', sequence: SEQ, comment: 'm1', patch: { at: 90 } }], agent, 'move m1', 'r1')
    w.beginRun('r2', human, 'resolve')
    w.apply([{ op: 'setComment', sequence: SEQ, comment: 'm1', patch: { status: 'resolved', resolution: 'fixed' } }], human, 'resolve m1', 'r2')
    hist(G, 'R35 undoing a comment move keeps a later status', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, []) })
    w.apply([{ op: 'setComment', sequence: SEQ, comment: 'm1', patch: { at: 120 } }], agent, 'move m1 again', null)
    hist(G, 'R35 undoing a comment status keeps a later move', w, { runId: 'r2' }, { check: (e) => assertEq(e.conflicts, []) })
    hist(G, 'R35 a comment moved again afterwards is a conflict', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, ['comment:m1']) })
  }
  {
    const w = new World()
    w.beginRun('r1', agent, 'add a track')
    w.apply([{ op: 'addTrack', sequence: SEQ, kind: 'video', name: 'V2', id: 'tU' }], agent, 'add V2', 'r1')
    w.apply([{ op: 'addItem', sequence: SEQ, track: 'tU', item: clip('u1', 0, 0, 10) }], human, 'my clip on V2', null)
    hist(G, 'R35 undoing an added track that is no longer empty is a conflict (track:<id>)', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, ['track:tU']) })
    hist(G, 'R35 force skips the non-empty track instead of failing the undo', w, { runId: 'r1' }, { force: true })
  }
  {
    const w = new World()
    w.beginRun('r1', agent, 'add an asset')
    w.apply([{ op: 'addAsset', asset: asset('a2', 90) }], agent, 'add a2', 'r1')
    w.apply([{ op: 'addItem', sequence: SEQ, track: V1, item: clip('u1', 100, 0, 10, 'a2') }], human, 'use a2', null)
    hist(G, 'R35 undoing an added asset that an item now uses is a conflict (asset:<id>)', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, ['asset:a2']) })
  }
  {
    const w = new World()
    w.beginRun('r1', agent, 'add a sequence')
    w.apply([{ op: 'addSequence', sequence: { id: 'qX', name: 'X', tracks: [{ id: 'tx', kind: 'video', name: 'V', muted: false, items: [] }], markers: [], comments: [] } }], agent, 'add qX', 'r1')
    w.apply([{ op: 'addMarker', sequence: 'qX', marker: { id: 'mx', at: 1, label: 'x', kind: 'marker' } }], human, 'mark qX', null)
    hist(G, 'R35 undoing an added sequence that someone edited afterwards is a conflict (sequence:<id>)', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, ['sequence:qX']) })
    hist(G, 'R35 force skips the edited sequence', w, { runId: 'r1' }, { force: true })
  }
  {
    // A run that fills a sequence and removes another: its undo brings that one back with its clips.
    const w = new World()
    w.apply([{ op: 'addSequence', sequence: { id: 'q2', name: 'Two', tracks: [{ id: 't2', kind: 'video', name: 'V', muted: false, items: [] }], markers: [], comments: [] } }, { op: 'addItem', sequence: 'q2', track: 't2', item: clip('d1', 0, 0, 30) }], human, 'add q2', null)
    w.beginRun('r1', agent, 'tidy')
    w.apply([{ op: 'moveItem', sequence: 'q2', item: 'd1', start: 50 }], agent, 'move d1', 'r1')
    w.apply([{ op: 'removeSequence', sequence: 'q2' }], agent, 'delete Two', 'r1')
    hist(G, 'a run that changed a sequence and removed it undoes both', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, []) })
    w.undo({ runId: 'r1' })
    hist(G, 'the undo of a removed sequence can be undone', w, { entryId: w.entries.at(-1)!.id }, { check: (e) => assertEq(e.conflicts, []) })
  }
  {
    const w = new World()
    w.beginRun('r1', agent, 'rename')
    w.apply([{ op: 'setSequence', sequence: SEQ, patch: { name: 'Film' } }], agent, 'rename', 'r1')
    w.apply([mv('c1', 100)], human, 'move c1', null)
    hist(G, 'undoing a name keeps later edits in that sequence', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, []) })
    w.apply([{ op: 'setSequence', sequence: SEQ, patch: { name: 'My film' } }], human, 'rename again', null)
    hist(G, 'R35 a sequence renamed again afterwards is a conflict', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, [`sequence:${SEQ}`]) })
  }
  {
    const w = new World()
    w.beginRun('r1', agent, 'markers')
    w.apply([{ op: 'addMarker', sequence: SEQ, marker: { id: 'm1', at: 1, label: 'a', kind: 'chapter' } }], agent, 'add m1', 'r1')
    w.apply([{ op: 'addMarker', sequence: SEQ, marker: { id: 'm2', at: 2, label: 'b', kind: 'chapter' } }], human, 'my marker', null)
    hist(G, 'markers added later by someone else do not block undoing an earlier marker add', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, []) })
  }
  {
    const w = new World()
    w.beginRun('r1', agent, 'mixed context')
    w.apply([
      { op: 'addTrack', sequence: SEQ, kind: 'audio', name: 'A2', id: 'tA2' },
      { op: 'addMarker', sequence: SEQ, marker: { id: 'm1', at: 1, label: 'a', kind: 'chapter' } },
      { op: 'addComment', sequence: SEQ, comment: comment('m9') },
      { op: 'addAsset', asset: asset('a2', 90) },
      { op: 'addSequence', sequence: emptySeq('qZ') },
      mv('c1', 100),
    ], agent, 'a bit of everything', 'r1')
    hist(G, 'a run with one of every kind of effect undoes in the right phases', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, []) })
  }
  // Spec 2026-12-12: a track's off switch is guarded like a comment's status.
  {
    const w = new World()
    w.beginRun('r1', agent, 'hide captions')
    w.apply([{ op: 'setTrack', sequence: SEQ, track: CC, patch: { muted: true } }], agent, 'hide CC', 'r1')
    w.apply([mv('c1', 100)], agent, 'move c1', 'r1')
    hist(G, 'undoing a track switch with no later switch of that track turns it back', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, []) })
    w.apply([{ op: 'setTrack', sequence: SEQ, track: CC, patch: { muted: false } }], human, 'show CC', null)
    hist(G, 'R35 a track switched again by someone else is a conflict (track:<id>)', w, { runId: 'r1' }, { check: (e) => assertEq(e.conflicts, ['track:t-cc']) })
    hist(G, 'R35 force leaves the later switch and undoes the rest', w, { runId: 'r1' }, { force: true })
  }
  // A file's entry, the folders and the pins: field by field, like all else.
  const own: Actor = { kind: 'agent', name: 'ovs-core' }
  {
    const w = new World()
    const relink = w.apply([{ op: 'setAsset', asset: 'a1', patch: { path: 'media/b.mp4', durationFrames: 200, proxy: null, meta: { madeOf: 'b' } } }], human, 'relink', null)
    w.apply([{ op: 'setAsset', asset: 'a1', patch: { proxy: 'cache/b.mp4', meta: { madeOf: 'b', thumbs: 'b' } } }], own, 'Media ready: b.mp4', null)
    w.apply([{ op: 'setAsset', asset: 'a1', patch: { marks: { in: 1, out: 2 } } }], human, 'mark', null)
    hist(G, 'undoing a relink after its preview was made and the file was marked keeps the marks', w, { entryId: relink.id }, { check: (e) => assertEq(e.conflicts, []) })
    w.apply([{ op: 'setAsset', asset: 'a1', patch: { path: 'media/c.mp4' } }], agent, 'relink again', null)
    hist(G, 'R35 undoing a relink after a newer one is a conflict (asset:<id>)', w, { entryId: relink.id }, { check: (e) => assertEq(e.conflicts, ['asset:a1']) })
  }
  {
    const w = new World()
    const add = w.apply([{ op: 'addAsset', asset: asset('a2', 90) }], agent, 'import', null)
    w.apply([{ op: 'setAsset', asset: 'a2', patch: { proxy: 'cache/a2.mp4' } }], own, 'Media ready: a2.mp4', null)
    hist(G, 'undoing an import after its preview was made', w, { entryId: add.id }, { check: (e) => assertEq(e.conflicts, []) })
    w.apply([{ op: 'setAsset', asset: 'a2', patch: { path: 'media/better.mp4' } }], human, 'relink', null)
    hist(G, 'R35 undoing an import after a relink of the file is a conflict', w, { entryId: add.id }, { check: (e) => assertEq(e.conflicts, ['asset:a2']) })
  }
  {
    const w = new World()
    w.apply([{ op: 'addAsset', asset: asset('a2', 90) }], human, 'import', null)
    const make = w.apply([{ op: 'editBins', bins: [{ id: 'b1', name: 'Day 1' }], put: [{ asset: 'a1', bin: 'b1' }] }], agent, 'folder', null)
    const name = w.apply([{ op: 'editBins', bins: [{ id: 'b1', name: 'Monday' }] }], agent, 'rename', null)
    w.apply([{ op: 'editBins', bins: [{ id: 'b2', name: 'Day 2' }] }], human, 'another folder', null)
    hist(G, 'undoing the name of a folder after another was made', w, { entryId: name.id }, { check: (e) => assertEq(e.conflicts, []) })
    w.apply([{ op: 'editBins', put: [{ asset: 'a2', bin: 'b1' }] }], human, 'file a2', null)
    hist(G, 'undoing the name of a folder after a file was put in it', w, { entryId: name.id }, { check: (e) => assertEq(e.conflicts, []) })
    w.undo({ entryId: name.id })
    hist(G, 'R35 undoing a folder someone put a file in since is a conflict (folders)', w, { entryId: make.id }, { check: (e) => assertEq(e.conflicts, ['folders']) })
    const move = w.apply([{ op: 'editBins', put: [{ asset: 'a1', bin: 'b2' }] }], agent, 'move a1', null)
    w.apply([{ op: 'editBins', removed: ['b2'] }], human, 'remove folder', null)
    hist(G, 'R35 undoing a move into a folder that was removed since is a conflict', w, { entryId: move.id }, { check: (e) => assertEq(e.conflicts, ['folders']) })
  }
  {
    const w = new World()
    const [look, technique, style] = ([1, 2] as const).map((v) => [
      w.apply([{ op: 'setLookPin', look: 'neon', pin: { version: v } }], agent, 'look', null),
      w.apply([{ op: 'setTechniquePin', technique: 'relight', pin: { version: v, models: {} } }], agent, 'technique', null),
      w.apply([{ op: 'setStylePin', style: v === 1 ? 'one' : 'two', version: 1 }], agent, 'style', null),
    ])[0]!
    w.apply([{ op: 'setLookPin', look: 'other', pin: { version: 1 } }], human, 'other look', null)
    hist(G, 'R35 undoing the first use of a look after its pin moved is a conflict (look:<id>)', w, { entryId: look!.id }, { check: (e) => assertEq(e.conflicts, ['look:neon']) })
    hist(G, 'R35 undoing the first use of a technique after its pin moved is a conflict (technique:<id>)', w, { entryId: technique!.id }, { check: (e) => assertEq(e.conflicts, ['technique:relight']) })
    hist(G, 'R35 undoing the first style after another was taken is a conflict (style)', w, { entryId: style!.id }, { check: (e) => assertEq(e.conflicts, ['style']) })
  }
  {
    const w = new World(false)
    const rate = w.apply([{ op: 'setProject', patch: { fps: 60 } }], human, 'frame rate', null)
    const relink = w.apply([{ op: 'setAsset', asset: 'a1', patch: { path: 'media/b.mp4', durationFrames: 90 } }], human, 'relink', null)
    hist(G, 'R35 undoing a frame rate after a relink is a conflict', w, { entryId: rate.id }, { check: (e) => assertEq(e.conflicts, ['project']) })
    w.apply([{ op: 'setProject', patch: { fps: 25 } }], human, 'another rate', null)
    hist(G, 'R35 undoing a relink after a frame rate is a conflict', w, { entryId: relink.id }, { check: (e) => assertEq(e.conflicts, ['asset:a1']) })
  }
}

// ---------------------------------------------------------------------------------------------------------------
// ops: setTrack and blur items (spec 2026-12-12-hide-track-blur-area)

const blur = (id: string, start: number, duration: number, over: Record<string, unknown> = {}) => ({
  id, type: 'blur' as const, start, duration, region: { x: 100, y: 50, w: 400, h: 80 }, kind: 'blur' as const, strength: 20, ...over,
})

function trackSwitch() {
  const F = 'set-track'
  const two = twoClips()
  const hide = ops(F, 'setTrack hides a caption track; its inverse shows it again', two, [{ op: 'setTrack', sequence: SEQ, track: CC, patch: { muted: true } }])
  ops(F, 'the inverse of setTrack puts the old value back', after(hide), inverseOf(hide))
  ops(F, 'setTrack mutes an audio track, twice in one batch', two, [
    { op: 'setTrack', sequence: SEQ, track: A1, patch: { muted: true } },
    { op: 'setTrack', sequence: SEQ, track: A1, patch: { muted: false } },
    { op: 'setTrack', sequence: SEQ, track: A1, patch: { muted: true } },
  ])
  ops(F, 'setTrack to the value it has is allowed', two, [{ op: 'setTrack', sequence: SEQ, track: V1, patch: { muted: false } }])
  ops(F, 'setTrack on an unknown track is NotFound', two, [{ op: 'setTrack', sequence: SEQ, track: 'ghost', patch: { muted: true } }], { want: 'NotFound' })
  ops(F, 'setTrack in an unknown sequence is NotFound', two, [{ op: 'setTrack', sequence: 'q-ghost', track: V1, patch: { muted: true } }], { want: 'NotFound' })
  ops(F, 'setTrack without a patch is Invalid', two, [{ op: 'setTrack', sequence: SEQ, track: V1 } as unknown as Op], { want: 'Invalid' })
  ops(F, 'setTrack with a muted that is not a boolean is Invalid', two, [{ op: 'setTrack', sequence: SEQ, track: V1, patch: { muted: 1 } } as unknown as Op], { want: 'Invalid' })
  ops(F, 'setTrack with another key is Invalid', two, [{ op: 'setTrack', sequence: SEQ, track: V1, patch: { muted: true, kind: 'audio' } } as unknown as Op], { want: 'Invalid' })
  ops(F, 'a failing op after setTrack leaves the track as it was', two, [{ op: 'setTrack', sequence: SEQ, track: CC, patch: { muted: true } }, mv('ghost', 1)], { want: 'NotFound' })
}

// ops, history and resolve: the mixer (spec 2026-12-22-pro-editor-design, stage 4)
function sound() {
  const F = 'sound'
  const two = twoClips()
  const st = (track: string, patch: Record<string, unknown>): Op => ({ op: 'setTrack', sequence: SEQ, track, patch }) as Op
  const master = (volumeDb: unknown, sequence = SEQ): Op => ({ op: 'setMaster', sequence, volumeDb }) as Op
  const set = ops(F, 'setTrack sets a level and a pan', two, [st(A1, { volumeDb: -7.5, pan: -0.25 })])
  ops(F, 'its inverse takes them off', after(set), inverseOf(set))
  ops(F, 'a level of 0 and a pan of null are stored as absent', after(set), [st(A1, { volumeDb: 0, pan: null })])
  ops(F, 'setTrack takes the ends of both ranges', two, [st(A1, { volumeDb: -60, pan: 1 }), st(V1, { volumeDb: 12, pan: -1 })])
  for (const [name, patch] of [
    ['a level under -60', { volumeDb: -60.5 }],
    ['a level over 12', { volumeDb: 12.1 }],
    ['a level that is not a number', { volumeDb: '3' }],
    ['a pan past the right', { pan: 1.01 }],
    ['a pan that is keyed', { pan: { keys: [{ f: 0, v: 0 }] } }],
  ] as const) ops(F, `setTrack with ${name} is Invalid`, two, [st(A1, patch)], { want: 'Invalid' })
  const gone = ops(F, 'removeTrack of a track with a level', after(set), [{ op: 'removeTrack', sequence: SEQ, track: A1 }])
  ops(F, 'its inverse brings the level back', after(gone), inverseOf(gone))
  const loud = ops(F, 'setMaster sets the master', two, [master(-3)])
  ops(F, 'the inverse of setMaster', after(loud), inverseOf(loud))
  ops(F, 'the inverse of a second setMaster is the first', after(loud), [master(4)])
  ops(F, 'setMaster twice in one batch', two, [master(-3), master(null), master(2)])
  ops(F, 'setMaster to 0 takes it off', after(loud), [master(0)])
  ops(F, 'setMaster to null takes it off', after(loud), [master(null)])
  ops(F, 'a failing op after setMaster leaves the master as it was', after(loud), [master(1), mv('ghost', 1)], { want: 'NotFound' })
  for (const [name, v] of [['a level over 12', 13], ['no level', undefined], ['text', '1']] as const) ops(F, `setMaster with ${name} is Invalid`, two, [master(v)], { want: 'Invalid' })
  const loudness = (lufs: unknown): Op => ({ op: 'setLoudness', lufs }) as Op
  const tv = ops(F, "setLoudness sets the export's loudness", two, [loudness(-23)])
  ops(F, 'its inverse is the first loudness', after(tv), inverseOf(tv))
  const asIs = ops(F, 'setLoudness null leaves the mix as loud as it is', after(tv), [loudness(null)])
  ops(F, 'the inverse of that is the loudness again', after(asIs), inverseOf(asIs))
  ops(F, 'setLoudness after null takes a number again', after(asIs), [loudness(-14)])
  ops(F, 'a failing op after setLoudness leaves the loudness', after(tv), [loudness(null), mv('ghost', 1)], { want: 'NotFound' })
  for (const [name, v] of [['too loud', -8], ['too quiet', -40], ['text', '-14'], ['nothing', undefined]] as const) ops(F, `setLoudness with ${name} is Invalid`, two, [loudness(v)], { want: 'Invalid' })
  // Ducking: the whole block at once.
  const duck = ops(F, 'setTrack lets a track step back under speech', two, [st(A1, { duck: { by: 9.5, fade: 0.25, under: [V1] } })])
  ops(F, 'its inverse lets it be', after(duck), inverseOf(duck))
  const other = ops(F, 'another ducking replaces the whole of it', after(duck), [st(A1, { duck: { by: 40, fade: 3 } })])
  ops(F, 'the inverse of that brings the first back', after(other), inverseOf(other))
  ops(F, 'ducking null takes it off', after(duck), [st(A1, { duck: null })])
  for (const [name, v] of [
    ['under 1 dB', { by: 0.5, fade: 0.5 }],
    ['over 40 dB', { by: 41, fade: 0.5 }],
    ['too quick', { by: 12, fade: 0.01 }],
    ['too slow', { by: 12, fade: 3.5 }],
    ['without how fast', { by: 12 }],
    ['for no track', { by: 12, fade: 0.5, under: [] }],
    ['that is a number', 12],
  ] as const) ops(F, `a ducking ${name} is Invalid`, two, [st(A1, { duck: v })], { want: 'Invalid' })
  ops(F, 'setMaster in an unknown sequence is NotFound', two, [master(1, 'q-ghost')], { want: 'NotFound' })
}

// ops: a clip's own sound settings
function clipSound() {
  const F = 'sound'
  const two = twoClips()
  const snd = (sound: unknown, item = 'c1'): Op => ({ op: 'setItem', sequence: SEQ, item, patch: { sound } }) as Op
  const set = ops(F, "setItem sets a clip's sound settings", two, [snd({ pan: -0.25, low: 3, mid: -1.5, high: 12, even: 0.5, clarity: 1, denoise: 0.75 })])
  ops(F, 'its inverse takes them off again', after(set), inverseOf(set))
  const some = ops(F, 'a sound patch merges, and 0 or null takes a setting off', after(set), [snd({ pan: 0.5, low: 0, mid: null, even: 0 })])
  ops(F, 'its inverse brings them back', after(some), inverseOf(some))
  ops(F, 'the last setting taken off leaves no block', build(two, [snd({ low: 3 })]), [snd({ low: 0 })])
  ops(F, 'a sound patch of zeros on a clip without settings leaves none', two, [snd({ low: 0, pan: 0 })])
  ops(F, 'sound null takes the whole block off', after(set), [snd(null)])
  const clean = ops(F, "setItem takes a model's cleaned sound, of the main voice alone", two, [snd({ clean: 0.8, oneVoice: true })])
  ops(F, 'of everyone again: false takes it off', after(clean), [snd({ oneVoice: false })])
  ops(F, 'both halves of a split keep the settings', after(set), [{ op: 'splitItem', sequence: SEQ, item: 'c1', at: 10, rightId: 'r' }])
  const beat = (beats: unknown): Op => ({ op: 'setItem', sequence: SEQ, item: 'c1', patch: { beats } }) as Op
  const marked = ops(F, "setItem marks a clip's beats", two, [beat(true)])
  ops(F, 'its inverse takes the marks off', after(marked), inverseOf(marked))
  ops(F, 'beats false takes them off', after(marked), [beat(false)])
  ops(F, 'beats null takes them off', after(marked), [beat(null)])
  ops(F, 'beats as a number is Invalid', two, [beat(120)], { want: 'Invalid' })
  for (const [name, v] of [['a pan past the left', { pan: -1.5 }], ['a band over 12 dB', { high: 12.5 }], ['an amount over 1', { even: 1.5 }], ['an amount under 0', { denoise: -0.5 }], ['a cleaned amount over 1', { clean: 1.5 }], ['a number for one voice', { oneVoice: 1 }], ['text', { mid: '1' }], ['a number for the block', 1], ['a list for the block', []]] as const)
    ops(F, `a clip's sound with ${name} is Invalid`, two, [snd(v)], { want: 'Invalid' })
}

// ops: track fields, moving and removing tracks, locked tracks, links and marker colours (spec
// 2026-12-22-pro-editor-design, stage 1)
function trackFields() {
  const F = 'track-fields'
  const two = twoClips()
  const st = (track: string, patch: Record<string, unknown>): Op => ({ op: 'setTrack', sequence: SEQ, track, patch }) as Op
  const all = { name: 'Host', muted: true, solo: true, ripple: false, height: 60, color: '#12abEF', group: 'Talk 1' }
  const set = ops(F, 'setTrack sets every field at once', two, [st(V1, { ...all, locked: true })])
  ops(F, 'the inverse of setTrack puts back exactly the fields it set', after(set), inverseOf(set))
  ops(F, 'setTrack stores what every track has at first as absent', after(set), [st(V1, { locked: false, solo: false, ripple: true, height: null, color: null, group: null })])
  ops(F, 'setTrack leaves the fields it does not name', after(set), [st(V1, { height: 24 })])
  for (const [name, patch] of [
    ['an empty patch', {}],
    ['locked null', { locked: null }],
    ['a solo that is not a boolean', { solo: 1 }],
    ['ripple null', { ripple: null }],
    ['a name that is not text', { name: null }],
    ['a height under 24', { height: 23 }],
    ['a height over 200', { height: 201 }],
    ['a height that is not whole', { height: 40.5 }],
    ['a colour that is not #rrggbb', { color: 'red' }],
    ['a short colour', { color: '#fff' }],
    ['an empty group', { group: '' }],
    ['a group of 61 characters', { group: 'x'.repeat(61) }],
    ['a group of 31 characters that count double', { group: '😀'.repeat(31) }],
    ['the items', { items: [] }],
  ] as const) ops(F, `setTrack with ${name} is Invalid`, two, [st(V1, patch)], { want: 'Invalid' })

  // Caption looks: a track's and a line's own.
  const L = 'caption-looks'
  const look = { font: 'Malgun Gothic', size: 64, weight: 700, color: '#FFCC00', outline: 6, outlineColor: '#000000', background: '#101010', backgroundOpacity: 60, shadow: true, place: 'top', dx: -20, dy: 12, width: 80, align: 'left' }
  const lined = after(ops(L, 'addItem takes a caption with a look', two, [{ op: 'addItem', sequence: SEQ, track: CC, item: { type: 'caption', id: 'line', start: 0, duration: 30, text: 'Hello', style: 'default', look: { size: 40 } } } as Op]))
  const li = (patch: Record<string, unknown>, item = 'line'): Op => ({ op: 'setItem', sequence: SEQ, item, patch }) as Op
  const looked = ops(L, 'a look with every field, on the track and on the line', lined, [st(CC, { look }), li({ look })])
  ops(L, 'the inverse puts back the looks that were', after(looked), inverseOf(looked))
  ops(L, 'null takes a look off, an empty one stays', after(looked), [st(CC, { look: {} }), li({ look: null })])
  ops(L, 'a line cut in two keeps its look on both halves', after(looked), [{ op: 'splitItem', sequence: SEQ, item: 'line', at: 10, rightId: 'half' }])
  const lost = ops(L, 'a removed track takes its look along', after(looked), [{ op: 'removeTrack', sequence: SEQ, track: CC }])
  ops(L, 'and comes back with it', after(lost), inverseOf(lost))
  for (const [name, bad] of [
    ['a size under 8', { size: 7 }], ['a size over 400', { size: 401 }], ['a size that is not whole', { size: 40.5 }],
    ['a weight over 900', { weight: 901 }], ['a colour that is not #rrggbb', { color: 'red' }], ['an outline under 0', { outline: -1 }],
    ['a solidity over 100', { backgroundOpacity: 101 }], ['a place there is not', { place: 'left' }], ['an align there is not', { align: 'middle' }],
    ['a width under 10', { width: 9 }], ['no font name', { font: '' }], ['a font with a quote', { font: 'a"b' }], ['a font of 81 characters', { font: 'x'.repeat(81) }],
    ['a shadow that is not true or false', { shadow: 1 }], ['a move too far', { dx: 8001 }], ['a null in it', { size: null }], ['what is no object', 'big'],
  ] as const) ops(L, `a look with ${name} is Invalid`, lined, [li({ look: bad })], { want: 'Invalid' })
  ops(L, 'a look on a video track is Invalid', two, [st(V1, { look: { size: 40 } })], { want: 'Invalid' })
  ops(L, 'a look on a clip is Invalid', two, [li({ look: { size: 40 } }, 'c1')], { want: 'Invalid' })

  // The words of a caption with their times.
  const W = 'caption-words'
  const words = [{ text: 'One', start: 0, end: 8 }, { text: ' two', start: 8, end: 14 }, { text: ' three', start: 16, end: 28 }]
  const said = after(ops(W, 'addItem takes a caption with its words', two, [{ op: 'addItem', sequence: SEQ, track: CC, item: { type: 'caption', id: 'line', start: 40, duration: 30, text: 'One two three', style: 'default', words } } as Op]))
  const onLine = (op: Record<string, unknown>): Op => ({ sequence: SEQ, item: 'line', ...op }) as unknown as Op
  const edited = ops(W, 'a new text keeps the times of the words that stay', said, [li({ text: 'One, three!' })])
  ops(W, 'and its inverse brings the text and the words back', after(edited), inverseOf(edited))
  ops(W, 'a text of nothing but spaces has no words', said, [li({ text: ' ' })])
  ops(W, 'words given with a text are taken as they are', said, [li({ text: 'Hi', words: [{ text: 'Hi', start: 3, end: 5 }] })])
  ops(W, 'null takes the words off', said, [li({ words: null })])
  ops(W, 'a move leaves the words as they are', said, [onLine({ op: 'moveItem', start: 100 })])
  const began = ops(W, 'a later start brings the words that much nearer', said, [onLine({ op: 'trimItem', edge: 'start', to: 50 })])
  ops(W, 'and nothing of them is lost on the way back', after(began), inverseOf(began))
  ops(W, 'an earlier end leaves them', said, [onLine({ op: 'trimItem', edge: 'end', to: 50 })])
  const halved = ops(W, 'a caption cut in two gives each half its own words and text', said, [onLine({ op: 'splitItem', at: 53, rightId: 'half' })])
  ops(W, 'the inverse of that', after(halved), inverseOf(halved))
  ops(W, 'cut before its first word is over, both halves keep it all', said, [onLine({ op: 'splitItem', at: 41, rightId: 'half' })])
  for (const [name, bad] of [
    ['that are not the text', [{ text: 'One', start: 0, end: 8 }]], ['none at all', []], ['out of order', [words[0], words[2], words[1]]],
    ['that go back', [{ text: 'One two three', start: 9, end: 3 }]], ['with a time that is not whole', [{ text: 'One two three', start: 0.5, end: 3 }]],
    ['an empty one', [{ text: '', start: 0, end: 0 }, ...words]], ['without a time', [{ text: 'One two three', start: 0 }]],
  ] as const) ops(W, `words ${name} are Invalid`, said, [li({ words: bad })], { want: 'Invalid' })
  const lit = { spoken: 'box', spokenColor: '#112233', reveal: true }
  ops(W, 'a look that shows the word being said, on the track and on the line', said, [st(CC, { look: lit }), li({ look: { spoken: 'size', reveal: false } })])
  for (const [name, bad] of [['there is not', { spoken: 'glow' }], ['in no colour', { spokenColor: 'red' }], ['neither true nor false', { reveal: 1 }]] as const) ops(W, `such a look ${name} is Invalid`, said, [li({ look: bad })], { want: 'Invalid' })
  ops(W, 'words on a clip are Invalid', two, [li({ words }, 'c1')], { want: 'Invalid' })

  // A line a speech model wrote (`heard`), until somebody changes it.
  const H = 'caption-heard'
  const wrote = (id: string, start: number) => ({ op: 'addItem', sequence: SEQ, track: CC, item: { type: 'caption', id, start, duration: 30, text: 'One two three', style: 'default', words, heard: 'a1' } }) as Op
  const heard = after(ops(H, 'addItem takes captions with the file they were heard in', two, [wrote('line', 0), wrote('next', 100)]))
  const own = ops(H, 'a new text makes the line somebody\'s own', heard, [li({ text: 'One, three!' })])
  ops(H, 'and its inverse makes it the model\'s again', after(own), inverseOf(own))
  ops(H, 'so does a look', heard, [li({ look: { size: 40 } })])
  ops(H, 'the times of its words do not', heard, [li({ words: null })])
  ops(H, 'a caption moved alone is somebody\'s own', heard, [onLine({ op: 'moveItem', start: 40 })])
  const cutEnd = ops(H, 'and one trimmed alone', heard, [onLine({ op: 'trimItem', edge: 'end', to: 20 })])
  ops(H, 'the inverse gives that one back to the model', after(cutEnd), inverseOf(cutEnd))
  ops(H, 'and both halves of one split alone', heard, [onLine({ op: 'splitItem', at: 13, rightId: 'half' })])
  ops(H, 'captions that move along with a clip stay the model\'s', heard, [mv('c2', 200), onLine({ op: 'moveItem', start: 40 })])
  ops(H, 'and those split along with one', heard, [{ op: 'splitItem', sequence: SEQ, item: 'c1', at: 13, rightId: 'c1b' }, onLine({ op: 'splitItem', at: 13, rightId: 'half' })])
  ops(H, 'a line taken out leaves the others the model\'s', heard, [onLine({ op: 'deleteItem' })])
  ops(H, 'a file that is not text is Invalid', heard, [li({ heard: 3 })], { want: 'Invalid' })

  const move = (track: string, index: number, extra: Record<string, unknown> = {}): Op => ({ op: 'moveTrack', sequence: SEQ, track, index, ...extra }) as Op
  const down = ops(F, 'moveTrack puts a track at its index after the move', two, [move(V1, 1)])
  ops(F, 'the inverse of moveTrack', after(down), inverseOf(down))
  ops(F, 'moveTrack past the end goes to the end', two, [move(V1, 9)])
  ops(F, 'moveTrack to where it is', two, [move(A1, 1)])
  ops(F, 'moveTrack goes behind the track named by after, whatever the index', two, [move(V1, 0, { after: CC })])
  ops(F, 'moveTrack goes in front of the track named by before when after is gone', two, [move(CC, 2, { after: 'gone', before: A1 })])
  ops(F, 'moveTrack uses the index when neither neighbour is there', two, [move(CC, 1, { after: 'gone', before: 'gone2' })])
  ops(F, 'moveTrack with a negative index is Invalid', two, [move(V1, -1)], { want: 'Invalid' })
  ops(F, 'moveTrack without an index is Invalid', two, [{ op: 'moveTrack', sequence: SEQ, track: V1 } as unknown as Op], { want: 'Invalid' })
  ops(F, 'moveTrack of a missing track is NotFound', two, [move('ghost', 0)], { want: 'NotFound' })
  ops(F, 'items are found after their track moved in the same batch', two, [move(V1, 2), mv('c1', 100), mv('c2', 0, { track: A1 })])

  const dressed = build(two, [st(V1, { ...all, name: 'V1' })])
  const gone = ops(F, 'removeTrack removes a track with its items', dressed, [{ op: 'removeTrack', sequence: SEQ, track: V1 }])
  const back = ops(F, 'the inverse of removeTrack brings back every field and item at its place', after(gone), inverseOf(gone))
  ops(F, 'and its own inverse removes the track again', after(back), inverseOf(back))
  ops(F, 'removeTrack after its items were edited in the batch restores them as they were', two, [mv('c1', 100), mv('c2', 0, { track: A1 }), { op: 'addItem', sequence: SEQ, track: V1, item: clip('n', 200, 0, 10) }, { op: 'removeTrack', sequence: SEQ, track: V1 }])
  ops(F, 'removeTrack with an item someone else holds is Locked', two, [{ op: 'removeTrack', sequence: SEQ, track: V1 }], { locks: { c2: agent }, want: 'Locked' })
  // `items`: only what the caller saw goes with the track.
  ops(F, 'removeTrack with the items it holds, at their versions', two, [{ op: 'removeTrack', sequence: SEQ, track: V1, items: { c1: 1, c2: 1 } }])
  ops(F, 'removeTrack with an item the caller did not see is StaleVersion', two, [{ op: 'removeTrack', sequence: SEQ, track: V1, items: { c1: 1 } }], { want: 'StaleVersion' })
  ops(F, 'removeTrack with an item changed since is StaleVersion', two, [mv('c2', 100), { op: 'removeTrack', sequence: SEQ, track: V1, items: { c1: 1, c2: 1 } }], { want: 'StaleVersion' })
  ops(F, 'removeTrack with an item that left the track before', two, [{ op: 'deleteItem', sequence: SEQ, item: 'c2' }, { op: 'removeTrack', sequence: SEQ, track: V1, items: { c1: 1, c2: 1 } }])
  ops(F, 'removeTrack with items that are no versions is Invalid', two, [{ op: 'removeTrack', sequence: SEQ, track: CC, items: ['c1'] } as never], { want: 'Invalid' })
  ops(F, 'a failing op after removeTrack leaves the track as it was', two, [{ op: 'removeTrack', sequence: SEQ, track: V1 }, mv('c1', 1)], { want: 'NotFound' })
  ops(F, 'a removed track id cannot be used again in the batch', two, [{ op: 'removeTrack', sequence: SEQ, track: CC }, { op: 'addTrack', sequence: SEQ, kind: 'caption', name: 'CC', id: CC }], { want: 'Invalid' })
  const three = ops(F, 'removing three tracks in one batch', two, [{ op: 'removeTrack', sequence: SEQ, track: A1 }, { op: 'removeTrack', sequence: SEQ, track: V1 }, { op: 'removeTrack', sequence: SEQ, track: CC }])
  ops(F, 'undo of removing three tracks', after(three), inverseOf(three))
  const addLocked = ops(F, 'addTrack takes more fields in patch', two, [{ op: 'addTrack', sequence: SEQ, kind: 'audio', name: 'A2', id: 'tA2', patch: { locked: true, ripple: false, color: '#010203', group: '효과음' } }])
  ops(F, 'undo of adding a locked track', after(addLocked), inverseOf(addLocked))
  ops(F, 'addTrack with a bad patch is Invalid', two, [{ op: 'addTrack', sequence: SEQ, kind: 'audio', name: 'A2', id: 'tA2', patch: { height: 1 } }], { want: 'Invalid' })

  // A locked track.
  const locked = build(two, [{ op: 'addTrack', sequence: SEQ, kind: 'video', name: 'V2', id: 'v2' }, { op: 'addItem', sequence: SEQ, track: 'v2', item: clip('c3', 100, 0, 30) }, st(V1, { locked: true })])
  const refused: Array<[string, Op]> = [
    ['addItem', { op: 'addItem', sequence: SEQ, track: V1, item: clip('n', 200, 0, 10) }],
    ['moveItem', mv('c1', 200)],
    ['moveItem away from it', mv('c1', 0, { track: 'v2' })],
    ['moveItem onto it', mv('c3', 100, { track: V1 })],
    ['trimItem', { op: 'trimItem', sequence: SEQ, item: 'c1', edge: 'end', to: 10 }],
    ['splitItem', { op: 'splitItem', sequence: SEQ, item: 'c1', at: 10, rightId: 'r' }],
    ['deleteItem', { op: 'deleteItem', sequence: SEQ, item: 'c1' }],
    ['setItem', { op: 'setItem', sequence: SEQ, item: 'c1', patch: { volumeDb: -3 } }],
    ['removeTrack', { op: 'removeTrack', sequence: SEQ, track: V1 }],
  ]
  for (const [name, op] of refused) ops(F, `a locked track refuses ${name}`, locked, [op], { want: 'Locked' })
  ops(F, 'the track lock is told before a stale version', locked, [mv('c1', 200, { expect: 9 })], { want: 'Locked' })
  ops(F, 'a locked track moves and is set', locked, [move(V1, 1), st(V1, { name: 'Base' })])
  ops(F, 'unlocked in the batch it takes edits', locked, [st(V1, { locked: false }), mv('c1', 200), st(V1, { locked: true })])
  const moved = ops(F, 'a clip moves, then its track is locked', two, [mv('c1', 200)])
  ops(F, 'undo reaches a locked track', build(after(moved), [st(V1, { locked: true })]), inverseOf(moved))
  const copy = build(two, [{ op: 'addTrack', sequence: SEQ, kind: 'video', name: 'Top', id: 'top' }, { op: 'addItem', sequence: SEQ, track: 'top', item: { ...clip('k1', 0, 0, 30), linkedTo: 'c1', audio: false } }, st('top', { locked: true })])
  ops(F, 'a look edit whose copy is on a locked track is Locked', copy, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { transform: { x: 5 } } }], { want: 'Locked' })
  ops(F, 'a split whose copy is on a locked track is Locked', copy, [{ op: 'splitItem', sequence: SEQ, item: 'c1', at: 10, rightId: 'r' }], { want: 'Locked' })
  ops(F, 'an edit that does not reach the copy is not refused', copy, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { volumeDb: -3 } }])

  // The copy's id grows with each cut (`<right id>-<copy id>`) until it would pass 64 characters.
  const top = build(two, [{ op: 'addTrack', sequence: SEQ, kind: 'video', name: 'Top', id: 'top' }, { op: 'addItem', sequence: SEQ, track: 'top', item: { ...clip('i_copy00', 0, 0, 30), linkedTo: 'c1', audio: false } }])
  const cuts = [1, 2, 3, 4, 5, 6, 7, 8].map((n) => ({ op: 'splitItem', sequence: SEQ, item: n === 1 ? 'c1' : `i_right${n - 1}`, at: 3 * n, rightId: `i_right${n}` }) as Op)
  ops('split', 'a clip with a Subject on top copy is cut eight times, left to right', top, cuts)
  ops('split', 'a right half with the longest id there is keeps its copy', top, [{ op: 'splitItem', sequence: SEQ, item: 'c1', at: 10, rightId: 'r'.repeat(64) }])

  // Links.
  const pair = build(two, [
    { op: 'addItem', sequence: SEQ, track: A1, item: { ...clip('s1', 0, 0, 30), link: 'L' } },
    { op: 'setItem', sequence: SEQ, item: 'c1', patch: { link: 'L', audio: false } },
  ])
  const cut = ops(F, 'splitting both halves of a linked pair at one frame makes two pairs', pair, [{ op: 'splitItem', sequence: SEQ, item: 'c1', at: 10, rightId: 'r1' }, { op: 'splitItem', sequence: SEQ, item: 's1', at: 10, rightId: 'r2' }])
  ops(F, 'undo of splitting a linked pair', after(cut), inverseOf(cut))
  ops(F, 'a linked clip with speed splits its link too', build(pair, [{ op: 'setItem', sequence: SEQ, item: 's1', patch: { speed: 2, speedFrom: 0, duration: 15 } }]), [{ op: 'splitItem', sequence: SEQ, item: 's1', at: 10, rightId: 'r2' }])
  // The left halves come to frame 10 again, once the right ones have moved on: their second cut there makes a pair of its own.
  const both = (at: number, ...ids: string[]) => ['c1', 's1'].map((item, i): Op => ({ op: 'splitItem', sequence: SEQ, item, at, rightId: ids[i]! }))
  const on = build(after(cut), ['r1', 'r2', 'c1', 's1'].map((item) => mv(item, item[0] === 'r' ? 100 : 5)))
  const again = ops(F, 'a second cut at the frame of an earlier one makes a pair of its own', on, both(10, 'r3', 'r4'))
  ops(F, 'undo of a second cut at one frame', after(again), inverseOf(again))
  ops(F, 'a third one too', build(after(again), ['r3', 'r4', 'c1', 's1'].map((item) => mv(item, item[0] === 'r' ? 60 : 8))), both(10, 'r5', 'r6'))
  ops(F, 'link null removes the link', pair, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { link: null } }])
  ops(F, 'an empty link is Invalid', pair, [{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { link: '' } }], { want: 'Invalid' })

  // Markers.
  const mk = build(two, [{ op: 'addMarker', sequence: SEQ, marker: { id: 'm1', at: 5, label: 'intro', kind: 'marker', color: '#00ff00' } }])
  const sm = (marker: string, patch: Record<string, unknown>): Op => ({ op: 'setMarker', sequence: SEQ, marker, patch }) as Op
  const ms = ops(F, 'setMarker sets every field; a null colour removes it', mk, [sm('m1', { at: 9, label: '챕터', kind: 'chapter', color: null })])
  ops(F, 'the inverse of setMarker', after(ms), inverseOf(ms))
  const mr = ops(F, 'removeMarker of a coloured marker', mk, [{ op: 'removeMarker', sequence: SEQ, marker: 'm1' }])
  ops(F, 'the inverse of removeMarker keeps the colour', after(mr), inverseOf(mr))
  for (const [name, patch] of [['an empty patch', {}], ['another key', { id: 'x' }], ['a negative frame', { at: -1 }], ['a frame that is not whole', { at: 1.5 }], ['a bad colour', { color: 'red' }], ['a label null', { label: null }], ['an unknown kind', { kind: 'x' }]] as const)
    ops(F, `setMarker with ${name} is Invalid`, mk, [sm('m1', patch)], { want: 'Invalid' })
  ops(F, 'setMarker of a missing marker is NotFound', mk, [sm('zz', { at: 1 })], { want: 'NotFound' })
  ops(F, 'addMarker with a colour that is not #rrggbb is Invalid', two, [{ op: 'addMarker', sequence: SEQ, marker: { id: 'm1', at: 5, label: 'x', kind: 'marker', color: 'red' } }], { want: 'Invalid' })
}

// history: tracks and markers changed, moved and removed with other edits in between
function soundHistory() {
  const G = 'sound'
  const none = { check: (e: Record<string, Json>) => assertEq(e.conflicts, []) }
  const master = (volumeDb: number): Op => ({ op: 'setMaster', sequence: SEQ, volumeDb })
  const w = new World()
  const e = w.apply([master(-3), { op: 'setTrack', sequence: SEQ, track: A1, patch: { volumeDb: -6 } }], agent, 'quieter', null)
  hist(G, 'undo of the master and a level', w, { entryId: e.id }, none)
  w.apply([{ op: 'setTrack', sequence: SEQ, track: A1, patch: { pan: 0.5 } }], human, 'pan', null)
  hist(G, 'a pan set since is no conflict of a level', w, { entryId: e.id }, none)
  w.apply([master(2)], human, 'master', null)
  hist(G, 'a master set since is a conflict', w, { entryId: e.id }, { check: (x: Record<string, Json>) => assertEq(x.conflicts, [`master:${SEQ}`]) })
}

function trackHistory() {
  const G = 'tracks'
  const conflict = (...ids: string[]) => ({ check: (e: Record<string, Json>) => assertEq(e.conflicts, ids) })
  const st = (track: string, patch: Record<string, unknown>): Op => ({ op: 'setTrack', sequence: SEQ, track, patch }) as Op
  const rmTrack = (track: string): Op => ({ op: 'removeTrack', sequence: SEQ, track })
  const move = (track: string, index: number): Op => ({ op: 'moveTrack', sequence: SEQ, track, index })
  const add = (id: string): Op => ({ op: 'addTrack', sequence: SEQ, kind: 'video', name: id, id })
  const none = { check: (e: Record<string, Json>) => assertEq(e.conflicts, []) }
  {
    const w = new World()
    w.apply([add('x'), add('y')], human, 'two tracks', null)
    const e = w.apply([rmTrack(V1)], agent, 'remove V1', null)
    hist(G, 'undo of a removed track brings back its items', w, { entryId: e.id }, none)
    w.apply([rmTrack('x'), move('y', 0)], human, 'reorder', null)
    hist(G, 'undo of a removed track finds its place in front of the track that followed it', w, { entryId: e.id }, none)
    w.apply([rmTrack(A1)], human, 'remove A1', null)
    hist(G, 'undo of a removed track whose neighbours are gone uses its index', w, { entryId: e.id }, none)
  }
  {
    const w = new World()
    w.apply([add('x'), add('y')], human, 'two tracks', null)
    const e = w.apply([move('x', 0)], agent, 'x to the back', null)
    w.apply([move('y', 0)], human, 'y to the back', null)
    hist(G, 'undo of a moved track goes back beside its neighbours after another moved', w, { entryId: e.id }, none)
    w.apply([move('x', 2)], human, 'x again', null)
    hist(G, 'undo of a moved track someone moved since is a conflict', w, { entryId: e.id }, conflict('track:x'))
  }
  {
    const w = new World()
    const add1 = w.apply([add('n')], agent, 'add n', null)
    w.apply([mv('c1', 0, { track: 'n' })], human, 'use n', null)
    hist(G, 'undo never removes an added track with items someone put on it', w, { entryId: add1.id }, conflict('track:n'))
    hist(G, 'nor with force', w, { entryId: add1.id }, { force: true })
  }
  {
    const w = new World()
    const add1 = w.apply([add('n')], agent, 'add n', null)
    w.apply([st('n', { height: 90 })], human, 'height', null)
    hist(G, 'a height set since does not keep an added track', w, { entryId: add1.id }, none)
    w.apply([st('n', { name: 'Mine' })], human, 'name', null)
    hist(G, 'undo of adding a track someone named is a conflict', w, { entryId: add1.id }, conflict('track:n'))
    w.undo({ entryId: 'h4' })
    hist(G, 'and not once that name was undone', w, { entryId: add1.id }, none)
    w.undo({ entryId: 'h5' })
    hist(G, 'and again once the undo of the name was undone', w, { entryId: add1.id }, conflict('track:n'))
  }
  {
    const w = new World()
    const colour = w.apply([st(V1, { color: '#000000' })], agent, 'colour', null)
    w.apply([st(V1, { height: 90 })], human, 'height', null)
    hist(G, 'undo of one field with another set since', w, { entryId: colour.id }, none)
    w.apply([st(V1, { color: '#ffffff' })], human, 'colour', null)
    hist(G, 'undo of a field someone set since is a conflict', w, { entryId: colour.id }, conflict(`track:${V1}`))
  }
  {
    // Ctrl+Z again and again: a move of a clip, a name, a place, the track removed.
    const w = new World()
    w.apply([mv('c1', 200)], human, 'move c1', null)
    w.apply([st(V1, { name: 'One' })], human, 'name', null)
    w.apply([st(V1, { name: 'Two', locked: true })], human, 'name and lock', null)
    w.apply([st(V1, { locked: false }), move(V1, 2), rmTrack(V1)], human, 'remove', null)
    w.undo({ entryId: 'h5' })
    w.undo({ entryId: 'h4' })
    w.undo({ entryId: 'h3' })
    hist(G, 'undo of a clip edit after its track was removed and brought back', w, { entryId: 'h2' }, none)
  }
  {
    const w = new World()
    w.beginRun('r1', agent, 'tidy')
    w.apply([{ op: 'deleteItem', sequence: SEQ, item: 'c1' }, mv('c3', 0, { track: A1 })], agent, 'tidy', 'r1')
    w.apply([rmTrack(V1)], human, 'remove V1', null)
    hist(G, 'items whose track is gone are conflicts', w, { runId: 'r1' }, conflict('c1', 'c3'))
    hist(G, 'with force the rest is undone though a track is gone', w, { runId: 'r1' }, { force: true })
  }
  {
    const w = new World()
    const marker = (id: string, at: number): Op => ({ op: 'addMarker', sequence: SEQ, marker: { id, at, label: id, kind: 'marker' } })
    w.apply([marker('a', 1), marker('b', 2), marker('c', 3)], human, 'markers', null)
    const rm = w.apply([{ op: 'removeMarker', sequence: SEQ, marker: 'c' }], agent, 'remove c', null)
    const set = w.apply([{ op: 'setMarker', sequence: SEQ, marker: 'b', patch: { color: '#ff0000' } }], agent, 'colour b', null)
    w.apply([{ op: 'removeMarker', sequence: SEQ, marker: 'a' }], human, 'remove a', null)
    hist(G, 'undo of a removed marker after another was removed', w, { entryId: rm.id }, none)
    w.apply([{ op: 'setMarker', sequence: SEQ, marker: 'b', patch: { at: 20 } }], human, 'move b', null)
    hist(G, 'undo of a marker colour after the marker moved', w, { entryId: set.id }, none)
    w.apply([{ op: 'setMarker', sequence: SEQ, marker: 'b', patch: { color: null } }], human, 'no colour', null)
    hist(G, 'undo of a marker field someone set since is a conflict', w, { entryId: set.id }, conflict('marker:b'))
    hist(G, 'undo of adding markers someone changed or removed names each', w, { entryId: 'h2' }, conflict('marker:c', 'marker:b', 'marker:a'))
  }
}

function blurs() {
  const F = 'blur'
  const withTrack = build(twoClips(), [{ op: 'addTrack', sequence: SEQ, kind: 'video', name: 'Blur', id: 't-b', index: 1 }])
  const add = ops(F, 'a blur item goes on a video track', withTrack, [{ op: 'addItem', sequence: SEQ, track: 't-b', item: blur('b1', 10, 60) }])
  ops(F, 'undo of adding a blur item deletes it', after(add), inverseOf(add))
  ops(F, 'a pixelate item with a region partly off the frame', withTrack, [{ op: 'addItem', sequence: SEQ, track: 't-b', item: blur('b1', 0, 30, { region: { x: -40, y: 1050, w: 300.5, h: 90 }, kind: 'pixelate', strength: 100 }) }])
  ops(F, 'a blur item on an audio track is Invalid (R16)', withTrack, [{ op: 'addItem', sequence: SEQ, track: A1, item: blur('b1', 10, 60) }], { want: 'Invalid' })
  ops(F, 'a blur item on a caption track is Invalid (R16)', withTrack, [{ op: 'addItem', sequence: SEQ, track: CC, item: blur('b1', 10, 60) }], { want: 'Invalid' })
  ops(F, 'a blur item with a zero-wide region is Invalid', withTrack, [{ op: 'addItem', sequence: SEQ, track: 't-b', item: blur('b1', 10, 60, { region: { x: 0, y: 0, w: 0, h: 10 } }) }], { want: 'Invalid' })
  ops(F, 'a blur item of an unknown kind is Invalid', withTrack, [{ op: 'addItem', sequence: SEQ, track: 't-b', item: blur('b1', 10, 60, { kind: 'smear' }) as unknown as Item }], { want: 'Invalid' })
  ops(F, 'a blur item with strength 0 is Invalid', withTrack, [{ op: 'addItem', sequence: SEQ, track: 't-b', item: blur('b1', 10, 60, { strength: 0 }) }], { want: 'Invalid' })
  ops(F, 'a blur item with strength over 100 is Invalid', withTrack, [{ op: 'addItem', sequence: SEQ, track: 't-b', item: blur('b1', 10, 60, { strength: 101 }) }], { want: 'Invalid' })
  ops(F, 'a blur item without a duration is Invalid', withTrack, [{ op: 'addItem', sequence: SEQ, track: 't-b', item: blur('b1', 10, 0) }], { want: 'Invalid' })
  const one = after(add)
  ops(F, 'trimming a blur item moves its start and keeps its end', one, [{ op: 'trimItem', sequence: SEQ, item: 'b1', edge: 'start', to: 20, expect: 1 }])
  ops(F, 'trimming the end of a blur item', one, [{ op: 'trimItem', sequence: SEQ, item: 'b1', edge: 'end', to: 30 }])
  const sp = ops(F, 'splitting a blur item gives two with the same region', one, [{ op: 'splitItem', sequence: SEQ, item: 'b1', at: 40, rightId: 'b2' }])
  ops(F, 'undo of a blur split', after(sp), inverseOf(sp))
  const set = ops(F, 'setItem changes a blur item region, kind and strength', one, [{ op: 'setItem', sequence: SEQ, item: 'b1', patch: { region: { x: 1, y: 2, w: 3, h: 4 }, kind: 'pixelate', strength: 8 }, expect: 1 }])
  ops(F, 'undo of a blur setItem', after(set), inverseOf(set))
  ops(F, 'setItem of volumeDb on a blur item is Invalid', one, [{ op: 'setItem', sequence: SEQ, item: 'b1', patch: { volumeDb: -3 } }], { want: 'Invalid' })
  ops(F, 'setItem of a bad region on a blur item is Invalid', one, [{ op: 'setItem', sequence: SEQ, item: 'b1', patch: { region: { x: 0, y: 0, w: 10, h: -1 } } }], { want: 'Invalid' })
  ops(F, 'moving a blur item onto a video track', one, [mv('b1', 100, { track: V1 })])
  ops(F, 'moving a blur item onto an audio track is Invalid', one, [mv('b1', 100, { track: A1 })], { want: 'Invalid' })
  ops(F, 'deleting a blur item', one, [{ op: 'deleteItem', sequence: SEQ, item: 'b1' }])
}

// ops: adjustment clips (pro editor, stage 5)
const adjustment = (id: string, start: number, duration: number, over: Record<string, unknown> = {}) => ({ id, type: 'adjustment' as const, start, duration, ...over })

function adjustments() {
  const F = 'adjustment'
  const withTrack = build(twoClips(), [{ op: 'addTrack', sequence: SEQ, kind: 'video', name: 'Adjustment', id: 't-j', index: 1 }])
  const put = (item: unknown, track = 't-j'): Op => ({ op: 'addItem', sequence: SEQ, track, item }) as Op
  const flash = { id: 'fx1', effect: 'flash', on: true, settings: { at: 4, length: 6, strength: 0.8 }, channels: { wash: [{ f: 4, v: 0.8 }, { f: 10, v: 0 }] } }
  const color = { exposure: { keys: [{ f: 5, v: 0 }, { f: 25, v: 1, ease: 'inOut' }, { f: 55, v: -0.5 }] }, contrast: 0.2 }
  const add = ops(F, 'an adjustment clip with a colour and a look goes on a video track', withTrack, [put(adjustment('j1', 10, 60, { color, effects: [flash] }))])
  ops(F, 'undo of adding an adjustment clip deletes it', after(add), inverseOf(add))
  ops(F, 'an adjustment clip on an audio track is Invalid', withTrack, [put(adjustment('j1', 10, 60), A1)], { want: 'Invalid' })
  ops(F, 'an adjustment clip on a caption track is Invalid', withTrack, [put(adjustment('j1', 10, 60), CC)], { want: 'Invalid' })
  ops(F, 'an adjustment clip without a duration is Invalid', withTrack, [put(adjustment('j1', 10, 0))], { want: 'Invalid' })
  ops(F, 'an effect page on an adjustment clip is Invalid', withTrack, [put(adjustment('j1', 10, 60, { effects: [{ id: 'fx1', effect: 'effects/glitch.html', on: true, settings: {} }] }))], { want: 'Invalid' })
  const one = after(add)
  const start = ops(F, 'trimming the start of an adjustment clip keeps its keys on their frames', one, [{ op: 'trimItem', sequence: SEQ, item: 'j1', edge: 'start', to: 20, expect: 1 }])
  ops(F, 'undo of the trim', after(start), inverseOf(start))
  ops(F, 'pulling the start back past the first frame', one, [{ op: 'trimItem', sequence: SEQ, item: 'j1', edge: 'start', to: 2 }])
  ops(F, 'trimming the end of an adjustment clip', one, [{ op: 'trimItem', sequence: SEQ, item: 'j1', edge: 'end', to: 30 }])
  const sp = ops(F, 'splitting an adjustment clip keeps every key on its frame', one, [{ op: 'splitItem', sequence: SEQ, item: 'j1', at: 40, rightId: 'j2' }])
  ops(F, 'undo of the split', after(sp), inverseOf(sp))
  const set = ops(F, 'setItem changes the colour field by field', one, [{ op: 'setItem', sequence: SEQ, item: 'j1', patch: { color: { saturation: -0.4 } }, expect: 1 }])
  ops(F, 'undo of the colour', after(set), inverseOf(set))
  ops(F, 'setItem takes the looks off', one, [{ op: 'setItem', sequence: SEQ, item: 'j1', patch: { effects: [] } }])
  ops(F, 'setItem of volumeDb on an adjustment clip is Invalid', one, [{ op: 'setItem', sequence: SEQ, item: 'j1', patch: { volumeDb: -3 } }], { want: 'Invalid' })
}

/** Cutting out (pro editor, stage 5): a clip's chroma key, and drawn masks. */
function cutting() {
  const F = 'cutting'
  const withTrack = build(twoClips(), [{ op: 'addTrack', sequence: SEQ, kind: 'video', name: 'Adjustment', id: 't-j', index: 1 }, { op: 'addItem', sequence: SEQ, track: 't-j', item: adjustment('j1', 10, 60) } as Op])
  const set = (item: string, patch: Record<string, unknown>): Op => ({ op: 'setItem', sequence: SEQ, item, patch }) as Op
  const chroma = { color: '#00ff00', range: 0.4, edge: 0.2, spill: 0.5 }
  const c1 = withTrack.sequences.find((q) => q.id === SEQ)!.tracks.flatMap((t) => t.items).find((i) => i.type === 'clip')!.id
  const key = ops(F, 'a chroma key on a clip', withTrack, [set(c1, { chroma })])
  ops(F, 'undo of the chroma key', after(key), inverseOf(key))
  const none = ops(F, 'null takes the chroma key off', after(key), [set(c1, { chroma: null })])
  ops(F, 'undo of taking it off', after(none), inverseOf(none))
  ops(F, 'a chroma key without all its numbers is Invalid', withTrack, [set(c1, { chroma: { color: '#00ff00', range: 0.4 } })], { want: 'Invalid' })
  ops(F, 'a chroma key with a colour by name is Invalid', withTrack, [set(c1, { chroma: { ...chroma, color: 'green' } })], { want: 'Invalid' })
  ops(F, 'a chroma key over 1 is Invalid', withTrack, [set(c1, { chroma: { ...chroma, spill: 1.5 } })], { want: 'Invalid' })
  ops(F, 'a chroma key on an adjustment clip is Invalid', withTrack, [set('j1', { chroma })], { want: 'Invalid' })
  const box = { id: 's1', kind: 'rect', x: 0, y: 10, w: 400, h: 300 }
  const pen = { id: 's2', kind: 'pen', x: { keys: [{ f: 0, v: 0 }, { f: 20, v: 100, ease: 'bezier', out: { x: 0.3, v: 10 } }] }, y: 0, w: 200, h: 200, rotation: 15, feather: 12, invert: true, points: [{ x: -0.5, y: -0.5 }, { x: 0.5, y: -0.5, out: { x: 0.1, y: 0.1 } }, { x: 0, y: 0.5, in: { x: 0.2, y: 0 } }] }
  const two = ops(F, 'two drawn masks on a clip', withTrack, [set(c1, { shapes: [box, pen] })])
  ops(F, 'undo of the drawn masks', after(two), inverseOf(two))
  ops(F, 'an empty list takes the drawn masks off', after(two), [set(c1, { shapes: [] })])
  ops(F, 'null takes the drawn masks off', after(two), [set(c1, { shapes: null })])
  ops(F, 'a drawn mask on an adjustment clip', withTrack, [set('j1', { shapes: [{ ...box, kind: 'ellipse' }] })])
  ops(F, 'splitting a clip with keyed masks', after(two), [{ op: 'splitItem', sequence: SEQ, item: c1, at: 15, rightId: 'c1b' }])
  ops(F, 'two masks with one id are Invalid', withTrack, [set(c1, { shapes: [box, box] })], { want: 'Invalid' })
  ops(F, 'a rectangle with points is Invalid', withTrack, [set(c1, { shapes: [{ ...box, points: pen.points }] })], { want: 'Invalid' })
  ops(F, 'a pen shape without points is Invalid', withTrack, [set(c1, { shapes: [{ ...box, kind: 'pen' }] })], { want: 'Invalid' })
  ops(F, 'a pen shape with two points is Invalid', withTrack, [set(c1, { shapes: [{ ...pen, points: pen.points.slice(0, 2) }] })], { want: 'Invalid' })
  ops(F, 'a mask with a negative side is Invalid', withTrack, [set(c1, { shapes: [{ ...box, w: -1 }] })], { want: 'Invalid' })
  ops(F, 'nine masks are Invalid', withTrack, [set(c1, { shapes: Array.from({ length: 9 }, (_, i) => ({ ...box, id: `s${i}` })) })], { want: 'Invalid' })
}

/** A steadied clip: on it, off it, kept by a split, and which layers carry it. */
function steadying() {
  const F = 'steady'
  const base = twoClips()
  const c1 = base.sequences.find((q) => q.id === SEQ)!.tracks.flatMap((t) => t.items).find((i) => i.type === 'clip')!.id
  const set = (patch: Record<string, unknown>): Op => ({ op: 'setItem', sequence: SEQ, item: c1, patch }) as Op
  const steady = { amount: 0.75, zoom: 1.062 }
  const on = ops(F, 'a clip is steadied', base, [set({ steady })])
  ops(F, 'undo of steadying', after(on), inverseOf(on))
  const off = ops(F, 'null takes the steadying off', after(on), [set({ steady: null })])
  ops(F, 'undo of taking the steadying off', after(off), inverseOf(off))
  ops(F, 'both halves of a split clip stay steadied', after(on), [{ op: 'splitItem', sequence: SEQ, item: c1, at: 15, rightId: 'c1b' }])
  ops(F, 'an amount over 1 is Invalid', base, [set({ steady: { amount: 1.5, zoom: 1 } })], { want: 'Invalid' })
  ops(F, 'a zoom under 1 is Invalid', base, [set({ steady: { amount: 1, zoom: 0.9 } })], { want: 'Invalid' })
  ops(F, 'steadying without its zoom is Invalid', base, [set({ steady: { amount: 1 } })], { want: 'Invalid' })

  const { project, seq } = resolveFixture()
  const mk = (id: string, items: Item[]): Sequence => ({ ...seq, tracks: [{ id, kind: 'video', name: id, muted: false, items }] })
  res(F, 'a steadied clip with sound: only its picture carries it', project, [mk('v', [vitem('c', 0, 30, { asset: 'v2', steady })])], { start: 0, end: 30 })
  res(F, 'a still image has nothing to steady', project, [mk('v', [vitem('i', 0, 30, { asset: 'i1', steady })])], { start: 0, end: 30 })
}

// ---------------------------------------------------------------------------------------------------------------
// ops: setProject (project-settings)

function projectSettings() {
  const F = 'project-settings'
  const size = (width: number, height: number, more: Record<string, unknown> = {}): Op => ({ op: 'setProject', patch: { width, height }, ...more }) as Op
  const put = (id: string, start: number, over: Record<string, unknown>, assetId = 'a1', track = V1): Op =>
    ({ op: 'addItem', sequence: SEQ, track, item: { ...clip(id, start, 0, 30, assetId), ...over } }) as Op
  const tr = (o: Record<string, unknown>) => ({ transform: { ...TR, ...o } })
  const V2 = 't-v2'
  const shake = { id: 'fx', effect: 'shake', on: true, settings: { at: 0, length: 9, strength: 12, speed: 8, seed: 3 }, channels: { x: [{ f: 0, v: 0 }, { f: 4, v: -11.5 }, { f: 9, v: 0 }], y: [{ f: 0, v: 0 }, { f: 9, v: 6 }] } }
  const media: Op[] = [
    { op: 'addAsset', asset: asset('tall', 300, { width: 1080, height: 1920 }) },
    { op: 'addAsset', asset: asset('odd', 300, { width: 1366, height: 768 }) },
    { op: 'addAsset', asset: asset('made', 300, { width: 832, height: 480 }) },
    { op: 'addAsset', asset: asset('sound', 300, { kind: 'audio', width: null, height: null }) },
    { op: 'addTrack', sequence: SEQ, kind: 'video', name: 'V2', id: V2 },
  ]
  const pictures = build(emptyState(), [
    ...media,
    put('full', 0, {}),
    put('almost', 30, {}, 'odd'),
    put('nearly', 700, {}, 'made'),
    put('tall-whole', 60, {}, 'tall'),
    put('tall-filling', 90, tr({ scale: 3.2, y: 300 }), 'tall'),
    put('zoomed-off-centre', 120, tr({ scale: 1.5, x: -400, y: 120.5 })),
    put('pushed-in', 150, tr({ scale: { keys: [{ f: 0, v: 1 }, { f: 29, v: 1.25, ease: 'inOut' }] }, x: { keys: [{ f: 0, v: 0 }, { f: 29, v: 200 }] } })),
    put('full-to-corner', 180, tr({ scale: { keys: [{ f: 0, v: 1, ease: 'bezier', out: { x: 0.4, v: -0.1 } }, { f: 20, v: 0.3, in: { x: 0.3, v: 0.02 } }] }, x: { keys: [{ f: 0, v: 0 }, { f: 20, v: 640 }] }, y: { keys: [{ f: 0, v: 0 }, { f: 20, v: -340 }] } })),
    put('turned', 210, tr({ rotation: 90 })),
    put('slanted', 240, tr({ rotation: 12, scale: 1.4, anchorX: 100, anchorY: -50 })),
    put('cropped', 270, tr({ cropLeft: 0.2, cropBottom: 0.1, scaleX: 1.2 })),
    put('corner', 0, tr({ scale: 0.25, x: 680, y: 370 }), 'a1', V2),
    put('outside', 30, tr({ scale: 0.25, x: 1300 }), 'a1', V2),
    put('at-the-edge', 60, tr({ scale: 0.25, x: 720, anchorX: 40 }), 'a1', V2),
    put('no-picture', 90, tr({ scale: 0 }), 'a1', V2),
  ])
  const upright = ops(F, 'a wide project made upright: pictures that filled the frame still fill it', pictures, [size(1080, 1920)])
  ops(F, 'its inverse puts back the size and every item', after(upright), inverseOf(upright))
  ops(F, 'a wide project made wider', pictures, [size(2560, 1080)])
  ops(F, 'the same shape, smaller: only distances change', pictures, [size(1280, 720)])
  ops(F, 'one side alone', pictures, [{ op: 'setProject', patch: { height: 1350 } }])
  const page = { id: 'pg', effect: 'effects/glow.html', on: true, settings: {} }
  const rest = build(pictures, ([
    { op: 'addSequence', sequence: { id: 'q-child', name: 'Child', tracks: [{ id: 'ct1', kind: 'video', name: 'V1', muted: false, items: [{ ...clip('inner', 0, 0, 60), ...tr({ x: 100, scale: 1.2 }), version: 1 }] }], markers: [], comments: [] } } as Op,
    { op: 'addItem', sequence: SEQ, track: V1, item: { ...scene('s1', 300, 40), transform: { ...TR, x: 96, y: { keys: [{ f: 0, v: 108 }, { f: 10, v: 0 }] }, scale: 1.1 } } },
    { op: 'addItem', sequence: SEQ, track: V1, item: { id: 'n1', type: 'sequence', start: 340, sequence: 'q-child', in: 10, out: 50 } },
    put('shaken', 380, { effects: [shake, page] }),
    { op: 'addItem', sequence: SEQ, track: V2, item: { id: 'adj', type: 'adjustment', start: 120, duration: 30, effects: [shake] } } as Op,
    ...[[0, 'b-full'], [150, 'b-moving'], [180, 'b-corner'], [305, 'b-scene'], [345, 'b-nested'], [500, 'b-nothing']].map(
      ([start, id], i): Op => ({ op: 'addItem', sequence: SEQ, track: 't-v3', item: { id: id as string, type: 'blur', start: start as number, duration: 10, region: { x: 860 + i, y: 440, w: 200.5, h: 100 }, kind: 'blur', strength: 40 } }) as Op,
    ),
    { op: 'addItem', sequence: SEQ, track: CC, item: caption('k', 0, 30) },
    { op: 'addItem', sequence: SEQ, track: A1, item: clip('heard', 0, 0, 30, 'sound') },
  ] as unknown as Op[]).flatMap((o, i): Op[] => (i === 0 ? [{ op: 'addTrack', sequence: SEQ, kind: 'video', name: 'V3', id: 't-v3' }, o] : [o])))
  const all = ops(F, 'scenes, blurs, nested sequences and effects follow', rest, [size(1080, 1350)])
  ops(F, 'and come back', after(all), inverseOf(all))
  const box = { id: 'm1', kind: 'ellipse', x: { keys: [{ f: 0, v: 0 }, { f: 20, v: 100, ease: 'bezier', out: { x: 0.3, v: 10 } }] }, y: -60, w: 400, h: 300, rotation: 15, feather: 12 }
  const soft = { id: 'm2', kind: 'rect', x: 10, y: 20.5, w: 1920, h: 1080, feather: 900 }
  const captions = { font: 'Pretendard', size: 72, outline: 4, place: 'bottom', dx: -30, dy: 45, width: 80 }
  const drawn = build(rest, ([
    { op: 'setItem', sequence: SEQ, item: 'full', patch: { shapes: [box] } },
    { op: 'setItem', sequence: SEQ, item: 'tall-whole', patch: { shapes: [box, soft] } },
    { op: 'setItem', sequence: SEQ, item: 's1', patch: { shapes: [box] } },
    { op: 'setItem', sequence: SEQ, item: 'adj', patch: { shapes: [soft] } },
    { op: 'setTrack', sequence: SEQ, track: CC, patch: { look: captions } },
    { op: 'setItem', sequence: SEQ, item: 'k', patch: { look: { size: 391, outline: 39, dx: 7999, color: '#ffcc00' } } },
  ]) as unknown as Op[])
  const redrawn = ops(F, 'drawn masks and the looks of captions follow', drawn, [size(2560, 1440)])
  ops(F, 'and come back, the track\'s look too', after(redrawn), inverseOf(redrawn))
  ops(F, 'drawn masks and looks in a smaller frame of another shape', drawn, [size(320, 568)])
  const own = (sequence: string, width: number, height: number, more: Record<string, unknown> = {}): Op => ({ op: 'setSequence', sequence, patch: { size: { width, height } }, ...more }) as Op
  const Q = 'q-short'
  const alone: Op = { op: 'addSequence', sequence: { id: Q, name: 'Short', tracks: [{ id: 'st1', kind: 'video', name: 'V1', muted: false, items: [{ ...clip('short', 0, 0, 60), ...tr({ x: 100, scale: 1.2 }), version: 1 }] }, { id: 'st2', kind: 'caption', name: 'CC', muted: false, look: captions, items: [] }], markers: [], comments: [] } } as Op
  const two = build(drawn, [alone])
  const short = ops(F, 'a sequence with a size of its own leaves the others alone', two, [own(Q, 1080, 1920)])
  ops(F, 'and comes back', after(short), inverseOf(short))
  const film = ops(F, 'a size goes to every sequence nested with it', two, [own(SEQ, 1080, 1920)])
  ops(F, 'and they come back', after(film), inverseOf(film))
  const words = (look: object): WireState => build(two, [{ op: 'setTrack', sequence: Q, track: 'st2', patch: { look } } as Op])
  const low = ops(F, 'words that stand where new ones do stand above the buttons of a tall frame', words({ size: 80 }), [own(Q, 1080, 1920)])
  ops(F, 'and low again in a wide one', after(low), [own(Q, 1920, 1080)])
  ops(F, 'words at the top stay there', words({ place: 'top' }), [own(Q, 1080, 1920)])
  ops(F, 'a size and a name in one', two, [{ op: 'setSequence', sequence: Q, patch: { name: 'Vertical', size: { width: 720, height: 1280 } } } as Op])
  ops(F, 'the size it has changes nothing', two, [own(Q, 1920, 1080)])
  const has = after(short)
  ops(F, 'back to the size of the project', has, [{ op: 'setSequence', sequence: Q, patch: { size: null } } as Op])
  ops(F, 'the size of the project given in numbers is none of its own', has, [own(Q, 1920, 1080)])
  const wide = ops(F, 'the size of the project leaves a sequence with its own alone', has, [size(2560, 1440)])
  ops(F, 'and the project comes back', after(wide), inverseOf(wide))
  const met = ops(F, 'a project that gets the size a sequence has: it is none of its own any more', has, [size(1080, 1920)])
  ops(F, 'and it has its own again', after(met), inverseOf(met))
  ops(F, 'a sequence of another size cannot be nested', has, [{ op: 'addItem', sequence: SEQ, track: V1, item: { id: 'n2', type: 'sequence', start: 900, sequence: Q, in: 0, out: 30 } }], { want: 'Invalid' })
  ops(F, 'addSequence with a size, and one of the same size nested in it', has, [
    { op: 'addSequence', sequence: { id: 'q-outer', name: 'Outer', size: { width: 1080, height: 1920 }, tracks: [{ id: 'ot1', kind: 'video', name: 'V1', muted: false, items: [{ id: 'n3', type: 'sequence', start: 0, sequence: Q, in: 0, out: 30, version: 1 }] }], markers: [], comments: [] } } as Op,
  ])
  ops(F, 'addSequence with the size of the project has none of its own', two, [{ op: 'addSequence', sequence: { id: 'q-same', name: 'Same', size: { width: 1920, height: 1080 }, tracks: [], markers: [], comments: [] } } as Op])
  ops(F, 'a sequence size with only one side is Invalid', two, [{ op: 'setSequence', sequence: Q, patch: { size: { width: 1080 } } } as unknown as Op], { want: 'Invalid' })
  ops(F, 'a sequence size with something else in it is Invalid', two, [{ op: 'setSequence', sequence: Q, patch: { size: { width: 1080, height: 1920, fps: 24 } } } as unknown as Op], { want: 'Invalid' })
  ops(F, 'a sequence side above 8192 is Invalid', two, [own(Q, 1080, 8193)], { want: 'Invalid' })
  ops(F, 'a clip someone else holds refuses the size of its sequence', two, [own(Q, 1080, 1920)], { actor: agent, locks: { short: human }, want: 'Locked' })
  ops(F, 'a video stored on its side goes by the size it is shown at', pictures, [size(1080, 1920, { pictures: { tall: [1920, 1080] } })])
  ops(F, 'a size and an edit of an item in one batch', pictures, [size(1080, 1080), { op: 'setItem', sequence: SEQ, item: 'corner', patch: { transform: { x: 0 } } }])
  ops(F, 'clips on a locked track follow too', build(pictures, [{ op: 'setTrack', sequence: SEQ, track: V2, patch: { locked: true } }]), [size(1080, 1920)])
  ops(F, 'a clip someone else holds refuses the size', pictures, [size(1080, 1920)], { actor: agent, locks: { corner: human }, want: 'Locked' })
  ops(F, 'the size a project has changes nothing', pictures, [size(1920, 1080)])
  ops(F, 'a side below 16 is Invalid', pictures, [size(15, 1080)], { want: 'Invalid' })
  ops(F, 'a side above 8192 is Invalid', pictures, [size(1920, 8193)], { want: 'Invalid' })
  ops(F, 'half a pixel is Invalid', pictures, [size(1920.5, 1080)], { want: 'Invalid' })
  ops(F, 'setProject without a field is Invalid', pictures, [{ op: 'setProject', patch: {} }], { want: 'Invalid' })
  ops(F, 'setProject without a patch is Invalid', pictures, [{ op: 'setProject' } as unknown as Op], { want: 'Invalid' })
  ops(F, 'setProject of another field is Invalid', pictures, [{ op: 'setProject', patch: { name: 'x' } } as unknown as Op], { want: 'Invalid' })
  ops(F, 'a picture without a height is Invalid', pictures, [size(1080, 1920, { pictures: { tall: [1920] } })], { want: 'Invalid' })

  const empty = build(emptyState(), [
    { op: 'addAsset', asset: asset('one', 1) },
    { op: 'addAsset', asset: asset('still', 0, { kind: 'image' }) },
    { op: 'addAsset', asset: asset('long', 100_001) },
  ])
  const slower = ops(F, 'the frame rate of an empty timeline: lengths are counted again', empty, [{ op: 'setProject', patch: { fps: 24 } }])
  ops(F, 'its inverse gives every length back', after(slower), inverseOf(slower))
  const faster = ops(F, 'a higher rate never counts past the end of a file', empty, [{ op: 'setProject', patch: { fps: 60 } }])
  ops(F, 'and back from the higher rate', after(faster), inverseOf(faster))
  ops(F, 'a rate with a fraction', empty, [{ op: 'setProject', patch: { fps: 23.976, width: 1080, height: 1920 } }])
  ops(F, 'the frame rate with a clip on the timeline is Invalid', twoClips(), [{ op: 'setProject', patch: { fps: 24 } }], { want: 'Invalid' })
  ops(F, 'the frame rate with only a marker is Invalid', build(emptyState(), [{ op: 'addMarker', sequence: SEQ, marker: { id: 'm', at: 5, label: 'a', kind: 'marker' } }]), [{ op: 'setProject', patch: { fps: 24 } }], { want: 'Invalid' })
  ops(F, 'the frame rate it has, with clips, changes nothing', twoClips(), [{ op: 'setProject', patch: { fps: 30 } }])
  ops(F, 'no frames a second is Invalid', empty, [{ op: 'setProject', patch: { fps: 0 } }], { want: 'Invalid' })
  ops(F, 'more than 240 frames a second is Invalid', empty, [{ op: 'setProject', patch: { fps: 300 } }], { want: 'Invalid' })
}

/** Undo of a project's size: item by item as any other edit, and a conflict when the size was set again since. */
function projectSettingsHistory() {
  const F = 'project-settings'
  const size = (width: number, height: number): Op => ({ op: 'setProject', patch: { width, height } })
  const corner: Op = { op: 'setItem', sequence: SEQ, item: 'c2', patch: { transform: { scale: 0.25, x: 680, y: 370 } } }
  const start = (then: (w: World) => void) => {
    const w = new World()
    w.apply([corner], human, 'corner', null)
    w.apply([size(1080, 1920)], human, 'upright', null)
    then(w)
    return w
  }
  hist(F, 'undo of a size puts back the size and the clips', start(() => {}), { entryId: 'h3' })
  hist(F, 'undo of a size after a clip was moved since names the clip', start((w) => w.apply([mv('c2', 200)], agent, 'move', null)), { entryId: 'h3' })
  hist(F, 'undo of a size set again since is a conflict', start((w) => w.apply([size(1080, 1080)], agent, 'square', null)), { entryId: 'h3' })
  hist(F, 'undo of a size after another project field changed is not', start((w) => w.apply([{ op: 'setProject', patch: { width: 1000 } }], agent, 'narrower', null)), { entryId: 'h3' }, { force: true })
  const looks = new World()
  looks.apply([{ op: 'setTrack', sequence: SEQ, track: CC, patch: { look: { size: 80 } } }], human, 'look', null)
  looks.apply([size(960, 540)], human, 'half', null)
  hist(F, 'undo of a size gives a caption track its look back', looks, { entryId: 'h2' })
  looks.apply([size(480, 270)], agent, 'quarter', null)
  hist(F, 'a caption track whose look went with a later size is a conflict', looks, { entryId: 'h2' }, { force: true })
  const own = (width: number, height: number): Op => ({ op: 'setSequence', sequence: SEQ, patch: { size: { width, height } } })
  const seq = new World()
  seq.apply([corner], human, 'corner', null)
  seq.apply([own(1080, 1920)], human, 'upright', null)
  hist(F, 'undo of a sequence size puts back the size and the clips', seq, { entryId: 'h3' })
  seq.apply([{ op: 'setSequence', sequence: SEQ, patch: { name: 'Vertical' } }], agent, 'name', null)
  hist(F, 'undo of a sequence size after it was named since is not a conflict', seq, { entryId: 'h3' })
  seq.apply([own(1080, 1080)], agent, 'square', null)
  hist(F, 'undo of a sequence size set again since is a conflict', seq, { entryId: 'h3' })
  const empty = new World(false)
  empty.apply([{ op: 'setProject', patch: { fps: 24 } }], human, 'rate', null)
  hist(F, 'undo of a frame rate', empty, { entryId: 'h1' })
  empty.apply([{ op: 'addItem', sequence: SEQ, track: V1, item: clip('c1', 0, 0, 30) }], human, 'add', null)
  hist(F, 'undo of a frame rate once something is placed is a conflict', empty, { entryId: 'h1' })
}

function assertEq(got: unknown, want: unknown) {
  const a = JSON.stringify(got)
  const b = JSON.stringify(want)
  if (a !== b) throw new Error(`expected ${b}, got ${a}`)
}

// ---------------------------------------------------------------------------------------------------------------
// resolve

function resolveFixture(): { project: Project; seq: Sequence } {
  const { project, sequences } = emptyState()
  project.assets = {
    a1: asset('a1', 300, { path: 'media/a.mp4', hasAudio: false, proxy: 'proxy/a.mp4' }),
    v2: asset('v2', 300, { path: 'media/with sound.mp4', hasAudio: true }),
    m1: asset('m1', 300, { path: 'C:/abs/m.wav', kind: 'audio', srcFps: null, width: null, height: null }),
    i1: asset('i1', 0, { path: 'media/still.png', kind: 'image', srcFps: null, hasAudio: false }),
    w1: asset('w1', 300, { path: '\\\\server\\share\\w.mp4', hasAudio: false }),
  }
  return { project, seq: sequences[0]! }
}

const vitem = (id: string, start: number, len: number, over: Record<string, unknown> = {}): Item => ({ ...clip(id, start, 0, len), version: 1, ...over }) as Item

function res(file: string, name: string, project: Project, sequences: Sequence[], range: { start: number; end: number }, o: { sequence?: string; projectDir?: string; want?: 'ok' | 'Invalid' } = {}) {
  uniq('resolve', name)
  const input = { name, project: structuredClone(project), sequences: structuredClone(sequences), sequence: o.sequence ?? sequences[0]!.id, range, projectDir: o.projectDir ?? '' }
  const expect = runResolveCase(input)
  const got = 'error' in expect ? 'Invalid' : 'ok'
  if (got !== (o.want ?? 'ok')) throw new Error(`resolve case "${name}": wanted ${o.want ?? 'ok'}, got ${JSON.stringify(expect)}`)
  const arr = resFiles.get(file) ?? []
  arr.push({ ...input, expect })
  resFiles.set(file, arr)
}

function resolves() {
  const { project, seq } = resolveFixture()
  const mk = (tracks: Sequence['tracks'], id = SEQ): Sequence => ({ ...seq, id, tracks })
  const T = (id: string, kind: 'video' | 'audio' | 'caption', items: Item[], muted = false) => ({ id, kind, name: id, muted, items })
  const F = 'resolve'

  res(F, 'an audio asset on a video track emits an audio layer', project, [mk([T('v', 'video', [vitem('wav', 0, 60, { asset: 'm1' })])])], { start: 0, end: 60 })
  res(F, 'a video asset with sound emits a video layer and an audio layer', project, [mk([T('v', 'video', [vitem('c', 0, 30, { asset: 'v2' })])])], { start: 0, end: 30 })
  res(F, 'a video asset without sound emits only a video layer', project, [mk([T('v', 'video', [vitem('c', 0, 30)])])], { start: 0, end: 30 })
  res(F, 'a video asset on an audio track emits only audio', project, [mk([T('a', 'audio', [vitem('c', 0, 30, { asset: 'v2' })])])], { start: 0, end: 30 })
  // VFX spec: a mask rides on the video layer; a silent clip gives no audio layer.
  const masks = structuredClone(project)
  masks.assets.k1 = asset('k1', 300, { path: 'generated/j/mask.mkv', hasAudio: false, role: 'mask', of: 'v2', maskFromSec: 0.5, maskToSec: 2 })
  res(F, 'a masked clip carries its mask on the video layer only', masks, [mk([T('v', 'video', [vitem('c', 10, 30, { asset: 'v2', mask: { asset: 'k1', invert: true, feather: 3, grow: 1 } })])])], { start: 0, end: 60 }, { projectDir: 'C:\\proj dir' })
  res(F, 'a silent clip emits no audio layer', project, [mk([T('v', 'video', [vitem('c', 0, 30, { asset: 'v2', audio: false })]), T('a', 'audio', [vitem('w', 0, 30, { asset: 'm1', audio: false })])])], { start: 0, end: 30 })
  res(F, 'a mask asset that is missing is Invalid', project, [mk([T('v', 'video', [vitem('c', 0, 30, { asset: 'v2', mask: { asset: 'gone', invert: false, feather: 2, grow: 0 } })])])], { start: 0, end: 30 }, { want: 'Invalid' })
  res(F, 'a still image on a video track', project, [mk([T('v', 'video', [vitem('img', 10, 30, { asset: 'i1' })])])], { start: 0, end: 100 })
  // Spec 2026-12-12: blur items become blur layers in the stack; a hidden track's blur does nothing.
  {
    const b = (id: string, start: number, duration: number, over: Record<string, unknown> = {}) => ({ ...blur(id, start, duration, over), version: 1 }) as Item
    const tracks = [T('v', 'video', [vitem('c', 0, 90, { asset: 'v2' })]), T('tb', 'video', [b('b1', 10, 30), b('b2', 50, 30, { kind: 'pixelate', strength: 7 })]), T('cc', 'caption', [{ ...caption('k', 0, 90), version: 1 } as Item])]
    res(F, 'blur items resolve to blur layers between the picture and the captions', project, [mk(tracks)], { start: 20, end: 70 })
    res(F, 'a blur item on a hidden track is left out', project, [mk([tracks[0]!, { ...tracks[1]!, muted: true }, tracks[2]!])], { start: 0, end: 90 })
    res(F, 'a blur item inside a nested sequence is shifted onto the root timeline', project, [
      mk([T('v', 'video', [vitem('c', 0, 90)]), T('vn', 'video', [{ id: 'n', type: 'sequence', start: 30, version: 1, sequence: 'inner', in: 5, out: 40 } as Item])]),
      mk([T('ti', 'video', [b('bi', 0, 20)])], 'inner'),
    ], { start: 0, end: 90 })
  }

  {
    const v2 = T('tv2', 'video', [vitem('c2', 30, 60)])
    const v1 = T('v', 'video', [vitem('c1', 0, 90)])
    const a1 = T('a', 'audio', [vitem('m', 0, 90, { asset: 'm1' })])
    const hidden = T('tm', 'video', [vitem('hidden', 0, 30)], true)
    res(F, 'paths, z order, muting and range clipping with a project dir containing a space', project, [mk([v1, v2, a1, hidden])], { start: 45, end: 75 }, { projectDir: 'C:\\proj dir' })
    res(F, 'the same timeline with an empty project dir keeps relative paths', project, [mk([v1, v2, a1, hidden])], { start: 0, end: 90 })
    res(F, 'a posix project dir and a trailing slash', project, [mk([v1, v2, a1, hidden])], { start: 0, end: 90 }, { projectDir: '/home/user/내 영상 프로젝트/' })
    res(F, 'absolute, drive-letter and UNC asset paths are not joined to the project dir', project, [mk([T('v', 'video', [vitem('u', 0, 30, { asset: 'w1' })]), T('a', 'audio', [vitem('m', 0, 30, { asset: 'm1' })])])], { start: 0, end: 30 }, { projectDir: '/proj' })
  }
  res(F, 'a range that contains nothing yields no layers', project, [mk([T('v', 'video', [vitem('c', 100, 30)])])], { start: 0, end: 50 })
  res(F, 'an empty range yields no layers', project, [mk([T('v', 'video', [vitem('c', 0, 30)])])], { start: 10, end: 10 })
  res(F, 'a clip cut at the range start advances inSec by the cut', project, [mk([T('v', 'video', [{ ...vitem('c', 0, 90), in: 30, out: 120 } as Item])])], { start: 15, end: 45 })
  res(F, 'a scene layer carries src, props, inSec and the full duration', project, [mk([T('v', 'video', [{ ...scene('s', 30, 60), version: 1 } as Item])])], { start: 45, end: 200 })
  res(F, 'a scene with an in point starts that far in and is that much longer', project, [mk([T('v', 'video', [{ ...scene('s', 30, 60), in: 25, version: 1 } as Item])])], { start: 45, end: 200 })
  res(F, 'a caption layer carries its look: the line over its track', project, [mk([{ ...T('cc', 'caption', [{ ...caption('k', 0, 30), version: 1, look: { color: '#ffcc00', place: 'top' } } as Item, { ...caption('n', 30, 30), version: 1 } as Item]), look: { color: '#ffffff', size: 64, shadow: false } }, T('cd', 'caption', [{ ...caption('o', 0, 30), version: 1, look: {} } as Item, { ...caption('p', 30, 30), version: 1 } as Item])])], { start: 0, end: 60 })
  const saidLine = (id: string, start: number, look?: object) => ({ ...caption(id, start, 30, 'One two'), version: 1, words: [{ text: 'One', start: 2, end: 10 }, { text: ' two', start: 12, end: 28 }], ...(look ? { look } : {}) }) as Item
  res('caption-words', 'a look that shows the word being said gets the words and their frames, any other none', project, [mk([{ ...T('cc', 'caption', [saidLine('k', 0), saidLine('n', 30, { spoken: 'none' }), saidLine('o', 60, { reveal: true })]), look: { spoken: 'color' } }, T('cd', 'caption', [saidLine('p', 0), saidLine('q', 30, { size: 40, spoken: 'size' })])])], { start: 0, end: 100 })
  res('caption-words', 'the frames are the timeline\'s, in a sequence in it and from any frame on', project, [mk([T('v', 'video', [{ id: 's', type: 'sequence', version: 1, sequence: 'in', start: 100, in: 10, out: 60 } as Item])]), mk([T('cc', 'caption', [saidLine('k', 0, { spoken: 'box' })])], 'in')], { start: 105, end: 140 })
  res(F, 'a caption layer carries text and style and an identity transform', project, [mk([T('cc', 'caption', [{ ...caption('k', 0, 60, 'a:b "c"'), version: 1 } as Item])])], { start: 0, end: 30 })
  res(F, 'transform and volume pass through to the layer', project, [mk([T('v', 'video', [vitem('c', 0, 30, { volumeDb: -6, transform: { x: 10, y: -5, scale: 0.5, rotation: 90, opacity: 0.5 } })])])], { start: 0, end: 30 })
  res(F, 'z order follows track order then item order across kinds', project, [mk([
    T('v1', 'video', [vitem('a', 0, 30), vitem('b', 30, 30)]),
    T('cc', 'caption', [{ ...caption('k', 0, 60), version: 1 } as Item]),
    T('v2', 'video', [vitem('c', 10, 40, { asset: 'v2' })]),
    T('a', 'audio', [vitem('m', 0, 60, { asset: 'm1' })]),
  ])], { start: 0, end: 60 })

  {
    const child = mk([T('ct', 'video', [vitem('inner', 10, 100)])], 'child')
    const parent = mk([T('v', 'video', [{ id: 'nest', type: 'sequence', start: 100, version: 1, sequence: 'child', in: 20, out: 80 } as Item])])
    res(F, 'nested sequences resolve with offset and trim', project, [parent, child], { start: 0, end: 1000 })
    res(F, 'a nested sequence is clipped to the parent range', project, [parent, child], { start: 120, end: 140 })
    const mutedChild = mk([T('ct', 'video', [vitem('inner', 10, 100)], true), T('ct2', 'video', [vitem('inner2', 0, 100)])], 'child')
    res(F, 'a muted track inside a nested sequence is dropped', project, [parent, mutedChild], { start: 0, end: 1000 })
    const mutedParent = mk([T('v', 'video', [{ id: 'nest', type: 'sequence', start: 100, version: 1, sequence: 'child', in: 20, out: 80 } as Item], true)])
    res(F, 'a muted track holding a nested sequence drops all of it', project, [mutedParent, child], { start: 0, end: 1000 })
    // Solo: only the sound of a sequence's solo tracks is heard; pictures stay.
    const snd = (tracks: Sequence['tracks'], ...solo: string[]) => tracks.map((t) => (solo.includes(t.id) ? { ...t, solo: true as const } : t))
    const mix = [T('v', 'video', [vitem('c', 0, 30, { asset: 'v2' })]), T('v2', 'video', [vitem('d', 0, 30, { asset: 'v2' })]), T('a', 'audio', [vitem('m', 0, 30, { asset: 'm1' })]), T('cc', 'caption', [{ ...caption('k', 0, 30), version: 1 } as Item])]
    res(F, 'a solo sound track silences the others and hides no picture', project, [mk(snd(mix, 'a'))], { start: 0, end: 30 })
    res(F, 'a solo video track is heard from its clips', project, [mk(snd(mix, 'v2'))], { start: 0, end: 30 })
    res(F, 'two solo tracks, one of them muted', project, [mk(snd(mix, 'v', 'a').map((t) => (t.id === 'a' ? { ...t, muted: true } : t)))], { start: 0, end: 30 })
    res(F, 'a solo caption track leaves no sound', project, [mk(snd(mix, 'cc'))], { start: 0, end: 30 })
    const inner = [T('iv', 'video', [vitem('n1', 0, 100, { asset: 'v2' })]), T('ia', 'audio', [vitem('n2', 0, 100, { asset: 'm1' })])]
    const outer = [T('v', 'video', [{ id: 'nest', type: 'sequence', start: 0, version: 1, sequence: 'child', in: 0, out: 30 } as Item]), T('a', 'audio', [vitem('m', 0, 30, { asset: 'm1' })])]
    res(F, 'a nested sequence follows its own solo', project, [mk(outer), mk(snd(inner, 'ia'), 'child')], { start: 0, end: 30 })
    res(F, 'a nested sequence on a track that is not solo is silent', project, [mk(snd(outer, 'a')), mk(inner, 'child')], { start: 0, end: 30 })
    res(F, 'a nested sequence on a solo track is heard by its own rule', project, [mk(snd(outer, 'v')), mk(snd(inner, 'iv'), 'child')], { start: 0, end: 30 })
    // The mixer: the strips a sound passes, from its own track out.
    const strip = (tracks: Sequence['tracks'], levels: Record<string, object>) => tracks.map((t) => ({ ...t, ...levels[t.id] }))
    const led = (s: Sequence, masterDb: number): Sequence => ({ ...s, masterDb })
    res('sound', 'a level and a pan reach the sound layers of the track', project, [mk(strip(mix, { v2: { volumeDb: -6 }, a: { pan: 0.5, volumeDb: 3 } }))], { start: 0, end: 30 })
    res('sound', 'the master is the last strip of every sound', project, [led(mk(strip(mix, { a: { volumeDb: 3 } })), -2)], { start: 0, end: 30 })
    res('sound', 'a nested sound passes its own strips, then those it is nested in', project, [led(mk(strip(outer, { v: { pan: -1 } })), 1), led(mk(strip(inner, { ia: { volumeDb: -4 } }), 'child'), -5)], { start: 0, end: 30 })
    const duck = { by: 12, fade: 0.5 }
    res('sound', 'a sound knows the ducked track it is on, and its pictures do not', project, [mk(strip(mix, { v2: { duck }, a: { duck: { ...duck, under: ['v'] } } }))], { start: 0, end: 30 })
    res('sound', 'a nested sound knows every ducked track it passes, each in its own time', project, [mk(strip([T('v', 'video', [{ id: 'nest', type: 'sequence', start: 12, version: 1, sequence: 'child', in: 5, out: 30 } as Item])], { v: { duck } })), mk(strip(inner, { ia: { duck } }), 'child')], { start: 0, end: 60 })
    const own = (sound: object) => mk([T('v', 'video', [vitem('c', 0, 30, { asset: 'v2', sound })]), { ...T('a', 'audio', [vitem('m', 0, 30, { asset: 'm1', sound })]), volumeDb: -2 }])
    res('sound', "a clip's pan is the first strip of its sound", project, [own({ pan: 0.25 })], { start: 0, end: 30 })
    res('sound', "a clip's bands and voice tools reach its sound layer as its tone", project, [own({ pan: -1, low: 3, high: -2, even: 0.5, clarity: 0.25, denoise: 1 })], { start: 0, end: 30 })
    res('sound', "a model's cleaned sound is of its tone, and whose voice it keeps only with an amount", project, [mk([T('v', 'video', [vitem('c', 0, 30, { asset: 'v2', sound: { clean: 0.8, oneVoice: true } }), vitem('d', 30, 30, { asset: 'v2', sound: { oneVoice: true } })])])], { start: 0, end: 60 })
    const deep = mk([T('ct', 'video', [{ id: 'nest2', type: 'sequence', start: 0, version: 1, sequence: 'grand', in: 0, out: 100 } as Item])], 'child')
    const grand = mk([T('gt', 'video', [vitem('deepclip', 5, 50)])], 'grand')
    res(F, 'two levels of nesting accumulate offsets', project, [parent, deep, grand], { start: 0, end: 1000 })
  }
  {
    // depth: 8 nested levels resolve, 9 do not
    const chain = (n: number): Sequence[] => {
      const out: Sequence[] = []
      for (let i = 0; i <= n; i++) {
        const items: Item[] = i < n ? [{ id: `n${i}`, type: 'sequence', start: 0, version: 1, sequence: `s${i + 1}`, in: 0, out: 30 } as Item] : [vitem('leaf', 0, 30)]
        out.push(mk([T(`t${i}`, 'video', items)], i === 0 ? SEQ : `s${i}`))
      }
      return out
    }
    res(F, 'nesting 8 levels deep is allowed', project, chain(8), { start: 0, end: 100 })
    res(F, 'nesting deeper than 8 is Invalid', project, chain(10), { start: 0, end: 100 }, { want: 'Invalid' })
  }
  res(F, 'a self-referencing sequence is Invalid', project, [mk([T('v', 'video', [{ id: 'self', type: 'sequence', start: 0, version: 1, sequence: SEQ, in: 0, out: 30 } as Item])])], { start: 0, end: 100 }, { want: 'Invalid' })
  res(F, 'a two-sequence cycle is Invalid', project, [
    mk([T('v', 'video', [{ id: 'x', type: 'sequence', start: 0, version: 1, sequence: 'b', in: 0, out: 30 } as Item])]),
    mk([T('v', 'video', [{ id: 'y', type: 'sequence', start: 0, version: 1, sequence: SEQ, in: 0, out: 30 } as Item])], 'b'),
  ], { start: 0, end: 100 }, { want: 'Invalid' })
  res(F, 'the same sequence nested twice side by side is not a cycle', project, [
    mk([T('v', 'video', [{ id: 'x', type: 'sequence', start: 0, version: 1, sequence: 'b', in: 0, out: 30 } as Item, { id: 'y', type: 'sequence', start: 40, version: 1, sequence: 'b', in: 0, out: 30 } as Item])]),
    mk([T('v', 'video', [vitem('leaf', 0, 30)])], 'b'),
  ], { start: 0, end: 100 })
  res(F, 'a clip with a missing asset is Invalid', project, [mk([T('v', 'video', [vitem('c', 0, 30, { asset: 'ghost' })])])], { start: 0, end: 30 }, { want: 'Invalid' })
  res(F, 'a nested sequence that does not exist is Invalid', project, [mk([T('v', 'video', [{ id: 'x', type: 'sequence', start: 0, version: 1, sequence: 'ghost', in: 0, out: 30 } as Item])])], { start: 0, end: 30 }, { want: 'Invalid' })
  res(F, 'resolving a sequence id that does not exist is Invalid', project, [mk([])], { start: 0, end: 30 }, { sequence: 'ghost', want: 'Invalid' })
  res(F, 'a missing asset in an item outside the range is not an error', project, [mk([T('v', 'video', [vitem('c', 100, 30, { asset: 'ghost' })])])], { start: 0, end: 30 })

  // Clip speed (stage 2): a clip with speed gives layers its map (cut = speedCut + the window's cut) and starts their
  // source at the frame the map shows at the layer's first frame. Plan: Open-VFX-Studio-dev plans/2026-12-17-clip-speed.
  {
    const base = vitem('c', 10, 30, { asset: 'v2', in: 20, out: 50 })
    const cases: Array<[string, Parameters<typeof withSpeed>[1]]> = [
      ['a 0.5x clip', 0.5],
      ['a 2x clip', 2],
      ['a reversed clip', -1],
      ['a reversed 0.5x clip', -0.5],
      ['a ramped clip', { keys: [{ f: 0, v: 0.5 }, { f: 20, v: 2, ease: 'inOut' }] }],
      ['a reversed ramped clip', { keys: [{ f: 5, v: -3 }, { f: 25, v: -0.25 }] }],
    ]
    for (const [name, speed] of cases) {
      const c = speedClip(base, speed)
      res(F, `${name} resolves with its map over its duration`, project, [mk([T('v', 'video', [c])])], { start: 0, end: 300 })
      res(F, `${name} cut by the range starts at the frame shown there`, project, [mk([T('v', 'video', [c])])], { start: 17, end: 33 })
    }
    // A clip trimmed at its start carries speedCut; the window's cut adds to it.
    const trimmed = speedClip(base, 0.5, 7)
    res(F, 'a 0.5x clip trimmed at its start adds its speedCut', project, [mk([T('v', 'video', [trimmed])])], { start: 0, end: 300 })
    res(F, 'a 0.5x clip trimmed at its start and cut by the range', project, [mk([T('v', 'video', [trimmed])])], { start: 20, end: 40 })
    // Start trimmed back out past the map's start: a negative speedCut.
    res(F, 'a 0.5x clip with a negative speedCut', project, [mk([T('v', 'video', [speedClip(base, 0.5, -6)])])], { start: 0, end: 300 })
    res(F, 'a 0.5x clip with a negative speedCut cut by the range', project, [mk([T('v', 'video', [speedClip(base, 0.5, -6)])])], { start: 9, end: 40 })
    // An audio asset: on a video track and on an audio track; a silent sped clip gives no audio layer.
    const wav = vitem('w', 10, 30, { asset: 'm1', in: 20, out: 50 })
    res(F, 'a 0.5x audio asset on a video track', project, [mk([T('v', 'video', [speedClip(wav, 0.5)])])], { start: 0, end: 300 })
    res(F, 'a reversed audio asset on an audio track cut by the range', project, [mk([T('a', 'audio', [speedClip(wav, -2)])])], { start: 12, end: 300 })
    res(F, 'a silent 0.5x clip has only its video layer', project, [mk([T('v', 'video', [{ ...speedClip(base, 0.5), audio: false } as Item])])], { start: 0, end: 300 })
    // A mask rides next to the map (its seconds are the mask's own; the map reads it, also reversed).
    const masked = { ...base, mask: { asset: 'k1', invert: false, feather: 2, grow: 0 } } as Item
    res(F, 'a masked 0.5x clip carries its mask and its map', masks, [mk([T('v', 'video', [speedClip(masked, 0.5)])])], { start: 0, end: 300 })
    res(F, 'a masked reversed clip cut by the range carries its mask and its map', masks, [mk([T('v', 'video', [speedClip(masked, -1)])])], { start: 15, end: 300 })
    res(F, 'a 0.5x clip inside a nested sequence', project, [
      mk([T('v', 'video', [{ id: 'nest', type: 'sequence', start: 100, version: 1, sequence: 'child', in: 15, out: 60 } as Item])]),
      mk([T('ct', 'video', [speedClip(base, 0.5)])], 'child'),
    ], { start: 0, end: 300 })
  }

  // Keyframes stage 1: layers carry keyFrom (the item's key frame at the layer's start), colour and the effects that are on.
  for (const sc of keyScenarios()) res(F, sc.name, sc.project, sc.sequences, sc.range)
}

/** `item` (a clip) at `speed` (withSpeed, no room), then trimmed `trim` frames at its start (its speedCut). */
function speedClip(item: Item, speed: Parameters<typeof withSpeed>[1], trim = 0): Item {
  const c = withSpeed(item as Parameters<typeof withSpeed>[0], speed, null)
  if (trim === 0) return c as Item
  const t = { ...c, start: c.start + trim, duration: c.duration! - trim, speedCut: (c.speedCut ?? 0) + trim }
  const r = shownRange({ speed: t.speed!, from: t.speedFrom!, cut: t.speedCut }, t.duration)
  return { ...t, in: r.in, out: r.out } as Item
}

type KeyScenario = { name: string; project: Project; sequences: Sequence[]; range: { start: number; end: number }; pick: (layers: Layer[]) => Layer; frames: number[] }

const preset = (id: string, effect: string, over: Record<string, unknown> = {}) => ({ id, effect, on: true, settings: { at: 0, length: 10, strength: 1 }, channels: {}, ...over })

function keyScenarios(): KeyScenario[] {
  const { project, seq } = resolveFixture()
  const mk = (tracks: Sequence['tracks'], id = SEQ): Sequence => ({ ...seq, id, tracks })
  const T = (id: string, kind: 'video' | 'audio' | 'caption', items: Item[]) => ({ id, kind, name: id, muted: false, items })
  const xKeys = { keys: [{ f: 30, v: 0 }, { f: 40, v: 100, ease: 'inOut' as const }, { f: 50, v: -20 }] }
  const keyedClip = (start: number, inF: number, out: number): Item => vitem('c', start, out - inF, { in: inF, out, transform: { ...TR, x: xKeys, opacity: { keys: [{ f: 30, v: 0 }, { f: 45, v: 1 }] } } })
  const lastLayer = (l: Layer[]) => l[l.length - 1]!
  const out: KeyScenario[] = []

  out.push({ name: 'a keyed clip carries keyFrom', project, sequences: [mk([T('v', 'video', [keyedClip(100, 30, 90)])])], range: { start: 0, end: 300 }, pick: (l) => l[0]!, frames: [90, 100, 105, 110, 115, 120, 125, 130, 160] })
  out.push({ name: 'a keyed clip trimmed at its start keeps its key frame', project, sequences: [mk([T('v', 'video', [keyedClip(105, 35, 90)])])], range: { start: 0, end: 300 }, pick: (l) => l[0]!, frames: [105, 110, 112.5, 120, 140] })
  out.push({ name: 'a keyed clip cut by the range advances keyFrom', project, sequences: [mk([T('v', 'video', [keyedClip(100, 30, 90)])])], range: { start: 112, end: 125 }, pick: (l) => l[0]!, frames: [112, 118, 124] })
  out.push({ name: 'a keyed scene with an in point counts in scene frames', project, sequences: [mk([T('v', 'video', [{ ...scene('s', 30, 60), in: 25, version: 1, transform: { ...TR, opacity: { keys: [{ f: 25, v: 0 }, { f: 55, v: 1 }] }, x: xKeys } } as Item])])], range: { start: 40, end: 200 }, pick: (l) => l[0]!, frames: [30, 40, 55, 70, 85, 95] })
  out.push({
    name: 'a clip with colour and effects keeps those that are on',
    project,
    sequences: [mk([T('v', 'video', [vitem('c', 10, 60, {
      in: 20,
      out: 80,
      color: { exposure: { keys: [{ f: 20, v: 0 }, { f: 50, v: 1.5 }] }, saturation: -0.25, temperature: 0.5 },
      effects: [
        preset('e1', 'shake', { channels: { x: [{ f: 20, v: 4 }, { f: 30, v: -4 }], y: [{ f: 20, v: -2 }, { f: 30, v: 2 }] } }),
        preset('e2', 'zoomPunch', { on: false, channels: { scale: [{ f: 20, v: 1.5 }] } }),
        preset('e3', 'flash', { settings: { at: 0, length: 5, strength: 1, color: '#ff8800' }, channels: { wash: [{ f: 20, v: 1, ease: 'out' }, { f: 35, v: 0 }] } }),
        preset('e4', 'pushIn', { channels: { scale: [{ f: 20, v: 1 }, { f: 80, v: 1.3 }] } }),
      ],
    })])])],
    range: { start: 0, end: 100 },
    pick: (l) => l[0]!,
    frames: [5, 10, 15, 20, 25, 30, 40, 50, 69, 80],
  })
  out.push({
    name: 'an adjustment clip with a key time of its own, a keyed colour and a look',
    project,
    sequences: [mk([T('v', 'video', [{
      id: 'j', type: 'adjustment', start: 100, version: 1, duration: 40, in: -10,
      color: { exposure: { keys: [{ f: -5, v: 0, ease: 'inOut' }, { f: 20, v: 1 }] }, saturation: -0.5 },
      effects: [{ id: 'fx', effect: 'pushIn', on: true, settings: { at: 0, length: 20, strength: 1 }, channels: { scale: [{ f: 0, v: 1, ease: 'out' }, { f: 20, v: 1.2 }] } }],
    } as unknown as Item])])],
    range: { start: 105, end: 300 },
    pick: (l) => l[0]!,
    frames: [105, 106, 110, 117.5, 120, 130, 139],
  })
  out.push({
    name: 'a clip with a chroma key and drawn masks, one of them moving',
    project,
    sequences: [mk([T('v', 'video', [vitem('c', 100, 40, {
      in: 30,
      out: 70,
      chroma: { color: '#12c43a', range: 0.35, edge: 0.1, spill: 0.6 },
      shapes: [
        { id: 'a', kind: 'ellipse', x: 0, y: -20.5, w: 640, h: 360, invert: true },
        { id: 'b', kind: 'pen', x: { keys: [{ f: 30, v: 0 }, { f: 50, v: 300, ease: 'inOut' }, { f: 60, v: 0 }] }, y: 0, w: { keys: [{ f: 30, v: 100, ease: 'bezier', out: { x: 0.2, v: 0 } }, { f: 60, v: 200 }] }, h: 100, rotation: { keys: [{ f: 30, v: -45 }, { f: 60, v: 45 }] }, feather: 8, points: [{ x: -0.5, y: 0.5 }, { x: 0, y: -0.5, in: { x: -0.2, y: 0 }, out: { x: 0.2, y: 0 } }, { x: 0.5, y: 0.5 }] },
      ],
    })])])],
    range: { start: 0, end: 300 },
    pick: (l) => l[0]!,
    frames: [100, 107, 110.5, 120, 126, 139],
  })
  out.push({
    name: 'a clip with bezier keys on its transform, colour and volume',
    project,
    sequences: [mk([T('v', 'video', [vitem('c', 100, 40, {
      in: 30,
      out: 70,
      transform: { ...TR, scale: { keys: [{ f: 30, v: 0, ease: 'bezier', out: { x: 0.3, v: 0 } }, { f: 50, v: 1, in: { x: 0.6, v: 0.5 } }] }, opacity: { keys: [{ f: 30, v: 0, ease: 'bezier' }, { f: 40, v: 1 }] } },
      color: { exposure: { keys: [{ f: 35, v: 0, ease: 'bezier', out: { x: 1, v: 1 } }, { f: 60, v: 0, in: { x: 0.1, v: -1 } }] } },
      volumeDb: { keys: [{ f: 30, v: -60, ease: 'bezier', out: { x: 0.1, v: 0 } }, { f: 60, v: 0, in: { x: 0.9, v: 0 } }] },
    })])])],
    range: { start: 0, end: 300 },
    pick: (l) => l[0]!,
    frames: [100, 101, 104, 106.5, 110, 115, 120, 125, 139],
  })
  out.push({
    name: 'an empty preset channel list contributes nothing',
    project,
    sequences: [mk([T('v', 'video', [vitem('c', 0, 60, {
      in: 0,
      out: 60,
      transform: { ...TR, x: 5, scale: 2 },
      effects: [
        preset('e1', 'shake', { channels: { x: [], y: [], scale: [] } }),
        preset('e2', 'flash', { settings: { at: 0, length: 5, strength: 1 }, channels: { wash: [] } }),
        preset('e3', 'pushIn', { channels: { scale: [{ f: 0, v: 1 }, { f: 40, v: 1.5 }] } }),
      ],
    })])])],
    range: { start: 0, end: 100 },
    pick: (l) => l[0]!,
    frames: [0, 20, 40],
  })
  out.push({
    name: 'a keyed clip inside a nested sequence',
    project,
    sequences: [
      mk([T('v', 'video', [{ id: 'nest', type: 'sequence', start: 100, version: 1, sequence: 'child', in: 20, out: 80 } as Item])]),
      mk([T('ct', 'video', [keyedClip(10, 30, 90)])], 'child'),
    ],
    range: { start: 0, end: 1000 },
    pick: lastLayer,
    frames: [100, 110, 120, 125, 135, 150],
  })
  out.push({
    name: 'a keyed clip with sound has a keyed audio layer',
    project,
    sequences: [mk([T('v', 'video', [vitem('c', 0, 60, { asset: 'v2', in: 10, out: 70, volumeDb: { keys: [{ f: 10, v: 0 }, { f: 40, v: -60, ease: 'in' }] } })])])],
    range: { start: 0, end: 100 },
    pick: lastLayer,
    frames: [0, 7.5, 15.25, 20.5, 29.75, 30, 45, 60],
  })
  // Clip speed (stage 2): keys stay in source time and are read through the clip's map (fractional frames too).
  const slowed = speedClip(keyedClip(100, 30, 50), 0.5)
  out.push({ name: 'keys on a 0.5x clip', project, sequences: [mk([T('v', 'video', [slowed])])], range: { start: 0, end: 300 }, pick: (l) => l[0]!, frames: [100, 101, 105, 110.5, 120, 125, 139, 140] })
  out.push({ name: 'keys on a 0.5x clip cut by the range', project, sequences: [mk([T('v', 'video', [slowed])])], range: { start: 107, end: 131 }, pick: (l) => l[0]!, frames: [107, 108.25, 115, 130] })
  out.push({ name: 'keys on a 0.5x clip trimmed at its start', project, sequences: [mk([T('v', 'video', [speedClip(keyedClip(100, 30, 50), 0.5, 5)])])], range: { start: 0, end: 300 }, pick: (l) => l[0]!, frames: [105, 106, 110, 120.75, 139] })
  out.push({ name: 'keys on a reversed clip', project, sequences: [mk([T('v', 'video', [speedClip(keyedClip(100, 30, 52), -1)])])], range: { start: 0, end: 300 }, pick: (l) => l[0]!, frames: [100, 102, 106.5, 111, 121, 122] })
  out.push({ name: 'keys on a ramped clip', project, sequences: [mk([T('v', 'video', [speedClip(keyedClip(100, 30, 50), { keys: [{ f: 0, v: 0.25 }, { f: 16, v: 3, ease: 'in' }] })])])], range: { start: 0, end: 300 }, pick: (l) => l[0]!, frames: [100, 103.5, 108, 112.25, 116, 117, 120] })
  out.push({
    name: 'volume keys on a reversed ramped clip with sound, fractional frames',
    project,
    sequences: [mk([T('v', 'video', [speedClip(vitem('c', 0, 60, { asset: 'v2', in: 10, out: 70, volumeDb: { keys: [{ f: 10, v: 0 }, { f: 40, v: -60, ease: 'in' }] } }), { keys: [{ f: 0, v: -2 }, { f: 30, v: -0.5 }] })])])],
    range: { start: 0, end: 300 },
    pick: lastLayer,
    frames: [0, 3.5, 10.25, 20.5, 29.75, 40],
  })
  // Effect pages (stage 3): page effects that are on ride in `pages` (presets stay in `effects`); their number
  // settings are read at the layer's key time, text and flags pass as they are, a setting the clip leaves out is absent.
  // Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages (Task 2).
  const page = (id: string, effect: string, settings: Record<string, unknown>, on = true) => ({ id, effect, on, settings })
  const glowKeys = { keys: [{ f: 20, v: 0 }, { f: 40, v: 1, ease: 'inOut' as const }, { f: 60, v: 0.25 }] }
  out.push({
    name: 'a clip with a page effect on and one off',
    project,
    sequences: [mk([T('v', 'video', [vitem('c', 10, 60, {
      in: 20,
      out: 80,
      effects: [
        preset('e1', 'shake', { channels: { x: [{ f: 20, v: 4 }, { f: 30, v: -4 }] } }),
        page('e2', 'effects/glow.html', { strength: glowKeys, tint: '#ff0000', soft: true, amount: 3 }),
        page('e3', 'effects/grain', { size: 2 }, false),
      ],
    })])])],
    range: { start: 0, end: 100 },
    pick: (l) => l[0]!,
    frames: [10, 15, 20, 25.5, 30, 40, 50, 69],
  })
  out.push({
    name: 'page effects alone carry keyFrom and leave settings the clip omits absent',
    project,
    sequences: [mk([T('v', 'video', [vitem('c', 30, 40, {
      in: 5,
      out: 45,
      effects: [page('e1', 'effects/vignette.html', {}), page('e2', 'effects/글리치 효과', { amount: 0.5, mode: 'rgb' })],
    })])])],
    range: { start: 35, end: 100 },
    pick: (l) => l[0]!,
    frames: [35, 50, 69],
  })
  out.push({
    name: 'a still image with a page effect',
    project,
    sequences: [mk([T('v', 'video', [vitem('img', 0, 30, { asset: 'i1', effects: [page('e1', 'effects/glow.html', { strength: { keys: [{ f: 0, v: 1 }, { f: 30, v: 0 }] } })] })])])],
    range: { start: 0, end: 30 },
    pick: (l) => l[0]!,
    frames: [0, 7.5, 15, 29],
  })
  const glowClip = (start: number, inF: number, out: number): Item => vitem('c', start, out - inF, { asset: 'v2', in: inF, out, effects: [page('e1', 'effects/glow.html', { strength: glowKeys, soft: false })] })
  out.push({ name: 'page effect keys on a 0.5x clip', project, sequences: [mk([T('v', 'video', [speedClip(glowClip(100, 20, 50), 0.5)])])], range: { start: 0, end: 300 }, pick: (l) => l[0]!, frames: [100, 105, 110.5, 120, 139, 159] })
  const inked = vitem('c', 100, 40, { asset: 'v2', in: 20, out: 60, transition: { to: 'd', kind: 'effects/ink.html', length: 11, settings: { tint: '#ff0000', side: 'x' } }, effects: [page('e1', 'effects/glow.html', { strength: glowKeys })] })
  const under = speedClip(vitem('d', 140, 40, { asset: 'v2', in: 80, out: 120 }) as ClipItem, 2)
  for (const side of ['from', 'to'] as const) out.push({ name: `what a transition page is told of the picture it goes ${side}`, project, sequences: [mk([T('v', 'video', [inked, under])])], range: { start: 0, end: 300 }, pick: (l) => l.find((x) => x.cut?.side === side)!, frames: [135, 140, 145] })
  out.push({ name: 'page effect keys on a reversed ramped clip cut by the range', project, sequences: [mk([T('v', 'video', [speedClip(glowClip(100, 20, 60), { keys: [{ f: 0, v: -0.5 }, { f: 20, v: -2, ease: 'in' }] })])])], range: { start: 104, end: 300 }, pick: (l) => l[0]!, frames: [104, 108.25, 115, 125] })
  return out
}

function values() {
  for (const sc of keyScenarios()) {
    uniq('values', sc.name)
    const layers = resolveTimeline(structuredClone(sc.project), new Map(sc.sequences.map((q) => [q.id, structuredClone(q)])), sc.sequences[0]!.id, sc.range)
    const input = { name: sc.name, layer: sc.pick(layers), frames: sc.frames }
    const arr = scalarFiles.get('values') ?? []
    arr.push({ ...input, expect: runValuesCase(structuredClone(input)) })
    scalarFiles.set('values', arr)
  }
}

// ---------------------------------------------------------------------------------------------------------------
// keys (scalar)

type KeyedIn = ScalarCase['keyed']
function scalar(name: string, keyed: KeyedIn, frames: number[]) {
  uniq('scalar', name)
  const input = { name, keyed, frames }
  const arr = scalarFiles.get('scalar') ?? []
  arr.push({ ...input, expect: runScalarCase(structuredClone(input)) })
  scalarFiles.set('scalar', arr)
}

function scalars() {
  const F7 = [-5, 0, 2, 5, 8, 10, 15]
  const two = (ease?: 'linear' | 'hold' | 'in' | 'out' | 'inOut'): KeyedIn => ({ keys: [{ f: 0, v: 0, ...(ease ? { ease } : {}) }, { f: 10, v: 100 }] })
  scalar('a plain number is its value at every frame', 7, [-3, 0, 1, 100.5])
  scalar('one key holds its value everywhere', { keys: [{ f: 4, v: 2.5 }] }, [-10, 4, 5, 1000])
  scalar('two keys, no ease', two(), F7)
  for (const e of ['linear', 'hold', 'in', 'out', 'inOut'] as const) scalar(`two keys, ease ${e}`, two(e), F7)
  // `bezier` (pro editor, stage 5): the segment's curve from the key's `out` handle and the next key's `in` handle.
  const curve = (out?: Handle, into?: Handle): KeyedIn => ({ keys: [{ f: 0, v: 0, ease: 'bezier', ...(out ? { out } : {}) }, { f: 10, v: 100, ...(into ? { in: into } : {}) }] })
  const FB = [-5, 0, 0.25, 1, 2, 3.5, 5, 7, 9, 9.99, 10, 15]
  scalar('bezier without handles is a gentle ease', curve(), FB)
  scalar('bezier with flat handles', curve({ x: 0.42, v: 0 }, { x: 0.42, v: 0 }), FB)
  scalar('bezier on a straight line is linear', curve({ x: 0.25, v: 25 }, { x: 0.5, v: -50 }), FB)
  scalar('bezier that overshoots', curve({ x: 0.3, v: 0 }, { x: 0.6, v: 50 }), FB)
  scalar('bezier with handles over the whole segment', curve({ x: 1, v: 0 }, { x: 1, v: 0 }), FB)
  scalar('bezier with no reach at one end', curve({ x: 0, v: 0 }, { x: 0.9, v: -13.7 }), FB)
  scalar('bezier between equal keys', { keys: [{ f: 0, v: 5, ease: 'bezier', out: { x: 0.5, v: 40 } }, { f: 24, v: 5, in: { x: 0.25, v: 7.5 } }] }, [0, 3, 6.5, 12, 23, 24])
  scalar('a handle is read only by a bezier segment', { keys: [{ f: 0, v: 0, ease: 'inOut', out: { x: 0.5, v: 40 } }, { f: 10, v: 10, in: { x: 0.5, v: 9 }, ease: 'bezier', out: { x: 0.1, v: 3 } }, { f: 20, v: 0, in: { x: 0.9, v: 2 }, out: { x: 1, v: 1 } }] }, [0, 2, 5, 8, 10, 12, 15, 19, 20, 30])
  scalar('three keys with mixed eases', { keys: [{ f: 0, v: 10, ease: 'in' }, { f: 6, v: -20, ease: 'inOut' }, { f: 12, v: 30, ease: 'out' }, { f: 20, v: 0 }] }, [-1, 0, 1, 3, 6, 7, 9, 12, 14, 18, 20, 25])
  scalar('three keys, hold then linear', { keys: [{ f: 0, v: 0, ease: 'hold' }, { f: 5, v: 50 }, { f: 10, v: 0 }] }, [0, 4, 5, 7, 10, 11])
  scalar('non-integer values over three frames, every frame', { keys: [{ f: 0, v: 0.1 }, { f: 3, v: 0.7 }] }, [0, 1, 2, 3])
  scalar('non-integer values with ease in, every frame', { keys: [{ f: 0, v: 0.1, ease: 'in' }, { f: 3, v: 0.7 }] }, [0, 1, 2, 3])
  scalar('non-integer values with ease inOut, every frame', { keys: [{ f: 0, v: 0.1, ease: 'inOut' }, { f: 3, v: 0.7 }] }, [0, 1, 2, 3])
  scalar('negative key frames', { keys: [{ f: -20, v: -1, ease: 'out' }, { f: -10, v: 1 }, { f: 0, v: 0.5 }] }, [-30, -20, -15, -10, -5, 0, 5])
  scalar('frames near one million', { keys: [{ f: 999990, v: 0, ease: 'inOut' }, { f: 1000000, v: 1 }] }, [999989, 999990, 999992, 999995, 999998, 1000000, 1000001])
  scalar('fractional query frames, linear', two(), [2.5, 7.25, 9.999, 0.001])
  scalar('fractional query frames, eased', two('inOut'), [2.5, 7.25, 4.9999, 5.0001])
  scalar('fractional query frames on a hold key', two('hold'), [2.5, 9.999, 10])
  scalar('a decreasing value with ease out', { keys: [{ f: 0, v: 1, ease: 'out' }, { f: 4, v: 0 }] }, [0, 1, 2, 3, 4])
}

// ---------------------------------------------------------------------------------------------------------------
// keys (timemap)

type MapIn = TimeMapCase['map']
function timemap(name: string, map: MapIn, o: { frames?: number[]; source?: number } = {}) {
  uniq('timemap', name)
  const source = o.source ?? 24
  const frames = o.frames ?? [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 15, 20, 33]
  const len = speedLength(map, source)
  // Source keys aimed at what the clip shows: a few outside each end, the ends, and points inside (both directions).
  const r = shownRange(map, len)
  const keys = [...new Set([r.in - 2, r.in - 1, r.in, r.in + 1, r.in + 2, ...[1, 2, 3, 4, 5, 6, 7].map((i) => r.in + Math.floor(((r.out - r.in) * i) / 8)), r.out - 2, r.out - 1, r.out, r.out + 1])].sort((a, b) => a - b)
  const input = { name, map, frames, len, source, keys }
  const arr = scalarFiles.get('timemap') ?? []
  arr.push({ ...input, expect: runTimeMapCase(structuredClone(input)) })
  scalarFiles.set('timemap', arr)
}

/** A clip put at a new speed (`withSpeed` / Rust `try_with_speed`): what the studio and the tools each use. */
function speedCase(name: string, c: ClipItem, speed: Keyed, room: number | null, want: 'ok' | 'error' = 'ok') {
  uniq('timemap', name)
  const input = { name, clip: c, speed, room }
  const expect = runWithSpeedCase(structuredClone(input))
  if (('error' in expect ? 'error' : 'ok') !== want) throw new Error(`withSpeed case "${name}": wanted ${want}`)
  const arr = scalarFiles.get('timemap') ?? []
  arr.push({ ...input, expect })
  scalarFiles.set('timemap', arr)
}

function withSpeedCases() {
  // A plain clip [0,30) showing source 10..40.
  const plain = { ...clip('c1', 0, 10, 40), version: 1 } as ClipItem
  speedCase('withSpeed: 0.5x doubles the length', plain, 0.5, null)
  speedCase('withSpeed: 2x halves it', plain, 2, null)
  speedCase('withSpeed: 0.5x cut to the room before the next item', plain, 0.5, 45)
  speedCase('withSpeed: 16x of a short range is at least one frame', { ...plain, out: 14 }, 16, null)
  speedCase('withSpeed: reverse starts the map at out', plain, -1, null)
  speedCase('withSpeed: a ramp on a plain clip', plain, { keys: [{ f: 0, v: 1, ease: 'inOut' }, { f: 20, v: 0.25 }] }, null)
  const slow = withSpeed(plain, 0.5, null)
  speedCase('withSpeed: 1 takes the speed off', slow, 1, null)
  speedCase('withSpeed: 1 takes the speed off and ends at the room', { ...plain, out: 70, ...{ speed: 0.5, speedFrom: 10, duration: 120 } } as ClipItem, 1, 40)
  const ramp = withSpeed(plain, { keys: [{ f: 0, v: 1 }, { f: 20, v: 0.5 }] }, null)
  const cutRamp = { ...ramp, start: 5, speedCut: 5, duration: (ramp.duration ?? 0) - 5 } as ClipItem
  speedCase('withSpeed: a ramp edited into a ramp keeps the map start', withShownRange(cutRamp), { keys: [{ f: 0, v: 1 }, { f: 20, v: 0.25, ease: 'out' }] }, null)
  speedCase('withSpeed: a constant after a cut ramp restarts the map', withShownRange(cutRamp), 0.5, null)
  speedCase('withSpeed: a ramp after a cut constant moves its keys by the cut', withShownRange({ ...slow, speedCut: 6, start: 6, duration: (slow.duration ?? 0) - 6 } as ClipItem), { keys: [{ f: 10, v: 0.5 }, { f: 30, v: 2 }] }, null)
  speedCase('withSpeed: a reversed ramp after a forward ramp restarts the map', withShownRange(cutRamp), { keys: [{ f: 0, v: -1 }, { f: 10, v: -0.5 }] }, null)
  speedCase('withSpeed: 0 is refused', plain, 0, null, 'error')
  speedCase('withSpeed: past 16 is refused', plain, 20, null, 'error')
  speedCase('withSpeed: a ramp with no keys is refused', plain, { keys: [] }, null, 'error')
  speedCase('withSpeed: a ramp crossing 0 is refused', plain, { keys: [{ f: 0, v: 1 }, { f: 10, v: -1 }] }, null, 'error')
}

function timemaps() {
  for (const s of [0.1, 0.25, 0.5, 1.5, 2, 3, 16]) timemap(`plain ${s}x forward`, { speed: s, from: 10, cut: 0 })
  for (const s of [-1, -0.5, -4]) timemap(`plain ${s}x reverse`, { speed: s, from: 30, cut: 0 })
  for (const cut of [5, -3]) {
    timemap(`0.25x cut at ${cut}`, { speed: 0.25, from: 10, cut })
    timemap(`reverse 0.5x cut at ${cut}`, { speed: -0.5, from: 30, cut })
    timemap(`3x cut at ${cut}`, { speed: 3, from: 10, cut })
  }
  timemap('ramp 1 to 0.25 inOut', { speed: { keys: [{ f: 0, v: 1, ease: 'inOut' }, { f: 20, v: 0.25 }] }, from: 4, cut: 0 }, { frames: [0, 1, 2, 5, 10, 15, 19, 20, 21, 30, 45], source: 18 })
  timemap('ramp 0.25 to 4 with three keys', { speed: { keys: [{ f: 0, v: 0.25 }, { f: 12, v: 1, ease: 'in' }, { f: 24, v: 4, ease: 'out' }] }, from: 0, cut: 0 }, { frames: [0, 1, 6, 11, 12, 13, 18, 23, 24, 25, 40], source: 40 })
  timemap('reversed ramp -2 to -0.5', { speed: { keys: [{ f: 0, v: -2 }, { f: 16, v: -0.5, ease: 'out' }] }, from: 60, cut: 0 }, { frames: [0, 1, 4, 8, 15, 16, 17, 30], source: 40 })
  timemap('ramp whose first key is after frame 0', { speed: { keys: [{ f: 8, v: 2 }, { f: 16, v: 0.5 }] }, from: 3, cut: 0 }, { frames: [0, 1, 7, 8, 9, 12, 16, 17, 25], source: 30 })
  timemap('ramp with a cut inside it', { speed: { keys: [{ f: 0, v: 1 }, { f: 20, v: 0.25, ease: 'inOut' }] }, from: 4, cut: 7 }, { frames: [0, 1, 2, 5, 10, 13, 14, 25], source: 12 })
  timemap('a bezier ramp', { speed: { keys: [{ f: 0, v: 1, ease: 'bezier', out: { x: 0.42, v: 0 } }, { f: 20, v: 0.25, in: { x: 0.42, v: 0 } }] }, from: 4, cut: 3 }, { frames: [0, 1, 2.5, 10, 16, 17, 30], source: 18 })
  timemap('a bezier ramp that would cross 0 is held to the slowest speed', { speed: { keys: [{ f: 0, v: 1, ease: 'bezier', out: { x: 0.5, v: -6 } }, { f: 20, v: 0.5, in: { x: 0.2, v: 0 } }] }, from: 0, cut: 0 }, { frames: [0, 1, 5, 7.5, 12, 20, 25], source: 9 })
  timemap('a reversed bezier ramp held to the fastest speed', { speed: { keys: [{ f: 0, v: -14, ease: 'bezier', out: { x: 0.5, v: -40 } }, { f: 10, v: -2, in: { x: 0.2, v: 0 } }] }, from: 400, cut: 0 }, { frames: [0, 1, 3, 5, 9, 10, 12], source: 100 })
  timemap('ten tenths', { speed: { keys: [{ f: 0, v: 0.1 }, { f: 40, v: 0.1 }] }, from: 0, cut: 0 }, { frames: [0, 1, 5, 9, 10, 11, 20, 30, 40, 50], source: 6 })
  timemap('fractional frames, 0.5x', { speed: 0.5, from: 10, cut: 0 }, { frames: [0.5, 1.5, 2.5, 7.25, 9.75] })
  timemap('fractional frames, reverse 0.25x with a cut', { speed: -0.25, from: 30, cut: 3 }, { frames: [0.5, 1.5, 2.5, 7.25, 9.75] })
  timemap('fractional frames in a reverse ramp', { speed: { keys: [{ f: 0, v: -2, ease: 'in' }, { f: 12, v: -0.5 }] }, from: 50, cut: 0 }, { frames: [0.5, 3.25, 7.75, 11.5, 12.5, 20.25], source: 30 })
  timemap('fractional frames in a ramp with a cut', { speed: { keys: [{ f: 0, v: 0.5 }, { f: 16, v: 3, ease: 'inOut' }] }, from: 6, cut: 5 }, { frames: [0.5, 3.25, 7.75, 11.5, 12.5, 20.25], source: 30 })
  timemap('fractional frames in a ramp', { speed: { keys: [{ f: 0, v: 1, ease: 'inOut' }, { f: 10, v: 3 }] }, from: 2, cut: 0 }, { frames: [2.5, 7.25, 9.5, 10.5, 12.75] })
  timemap('fractional frames before a late first key', { speed: { keys: [{ f: 6, v: 2 }, { f: 12, v: 1 }] }, from: 2, cut: 0 }, { frames: [0.5, 5.5, 6.5, 11.75, 13.5] })
  timemap('frames near one hundred thousand, 0.1x', { speed: 0.1, from: 100000, cut: 99990 }, { frames: [0, 1, 9, 10, 99999, 100000, 100001], source: 20 })
  timemap('frames near one hundred thousand, reverse ramp', { speed: { keys: [{ f: 99990, v: -4 }, { f: 100010, v: -0.5, ease: 'inOut' }] }, from: 400000, cut: 99985 }, { frames: [0, 1, 5, 6, 20, 25, 26, 100000], source: 40 })
}

// ---------------------------------------------------------------------------------------------------------------
// sound/levels.json: what the preview plays, for the render to be measured against

const levelCases: LevelsCase[] = []

function levels() {
  const a = (id: string, kind: 'video' | 'audio' = 'audio') => asset(id, 300, { path: `media/${id}.${kind === 'audio' ? 'wav' : 'mov'}`, kind, ...(kind === 'audio' ? { srcFps: null, width: null, height: null } : { width: 320, height: 180 }) })
  const project = { ...emptyState().project, width: 320, height: 180, assets: { st: a('st'), mo: a('mo'), pic: a('pic', 'video') } }
  // Every tone its own pitch, so each side of each source is measured by itself.
  const all = { st: [{ hz: 1000, amp: 0.2 }, { hz: 1500, amp: 0.1 }], mo: [{ hz: 700, amp: 0.2 }], pic: [{ hz: 2100, amp: 0.15 }, { hz: 2600, amp: 0.15 }] }
  const c = (id: string, start: number, len: number, assetId: string, over: Record<string, unknown> = {}) => ({ ...clip(id, start, 0, len, assetId), version: 1, ...over }) as Item
  const t = (id: string, kind: 'video' | 'audio', items: Item[], over: Record<string, unknown> = {}) => ({ id, kind, name: id, muted: false, ...over, items }) as Sequence['tracks'][number]
  const q = (tracks: Sequence['tracks'], over: Record<string, unknown> = {}, id = 'q1') => ({ id, name: id, tracks, markers: [], comments: [], ...over }) as Sequence
  const lev = (name: string, sequences: Sequence[], frames: number[], o: { chunkSec?: number; tolerance?: number; ducking?: LevelsCase['ducking'] } = {}) => {
    if (levelCases.some((x) => x.name === name)) throw new Error(`levels case twice: ${name}`)
    const input = { name, project: structuredClone(project), sequences: structuredClone(sequences), sequence: 'q1', sources: all, chunkSec: o.chunkSec ?? 1, tolerance: o.tolerance ?? 0.05, ...(o.ducking ? { ducking: o.ducking } : {}), frames }
    const expect = runLevelsCase(input)
    if (!expect.levels.some((l) => l.left > 0 || l.right > 0)) throw new Error(`levels case is silent: ${name}`)
    levelCases.push({ ...input, expect })
  }
  // 30 frames are one chunk: 29 and 30 are the last and the first of two.
  const plain = [t('v', 'video', [c('p', 0, 70, 'pic')]), t('a', 'audio', [c('s', 0, 70, 'st')]), t('b', 'audio', [c('m', 10, 60, 'mo', { volumeDb: -4 })])]
  const at = [0, 12, 29, 30, 59, 60]
  const dress = (over: Record<string, object>) => plain.map((x) => ({ ...x, ...over[x.id] }))
  lev('nothing set: stereo as it is, one channel spread at -3 dB', [q(plain)], at)
  lev('a level on each track', [q(dress({ v: { volumeDb: -12 }, a: { volumeDb: 4.5 }, b: { volumeDb: -60 } }))], at)
  lev('pans to both sides', [q(dress({ v: { pan: 0.3 }, a: { pan: -0.6 }, b: { pan: 1 } }))], at)
  lev('level, pan and master together', [q(dress({ v: { pan: -1, volumeDb: 2 }, a: { pan: 0.45, volumeDb: -7 }, b: { pan: -0.2 } }), { masterDb: -5 })], at)
  lev('a muted track and a solo one', [q(dress({ v: { solo: true, volumeDb: -3 }, a: { muted: true }, b: { pan: 1 } }), { masterDb: 3 })], at)
  lev("a clip's own pan comes before its track's", [q([t('a', 'audio', [c('s', 0, 70, 'st', { sound: { pan: 0.4 } })], { pan: -0.7, volumeDb: 2 }), t('b', 'audio', [c('m', 10, 60, 'mo', { sound: { pan: -1 } })])])], at)
  const keyed = { keys: [{ f: 0, v: -30 }, { f: 60, v: 0 }] }
  lev('a fade under a level and a pan', [q([t('a', 'audio', [c('s', 0, 70, 'st', { volumeDb: keyed })], { volumeDb: -6, pan: 0.5 })], { masterDb: 6 })], at, { tolerance: 0.1 })
  const fast = (id: string, start: number, assetId: string, speed: Keyed, range: [number, number]) => withSpeed({ ...clip(id, start, range[0], range[1], assetId), version: 1 } as ClipItem, speed, null) as Item
  lev('sped up, slowed and reversed clips pass the same strips', [q([t('a', 'audio', [fast('s', 0, 'st', 2, [0, 140])], { volumeDb: -6, pan: -0.5 }), t('b', 'audio', [fast('m', 0, 'mo', -1, [20, 90])], { pan: 0.7 }), t('v', 'video', [fast('p', 0, 'pic', 0.5, [30, 65])], { volumeDb: 3 })], { masterDb: -2 })], [6, 29, 30, 59, 60], { tolerance: 0.6 })
  const nest = { id: 'n', type: 'sequence', start: 0, version: 1, sequence: 'q2', in: 5, out: 70 } as Item
  // Ducking. `ducking`: the line the core must find in the files; a word is there from 0.05 s before its clip to 0.05 s
  // after it (in steps of 10 ms), and the way down and up lies outside.
  const duck = { by: 12, fade: 0.5 }
  const down = [[23.4, 0], [38.4, -12], [81.6, -12], [96.6, 0]] as [number, number][]
  const slopes = [10, 27, 30, 36, 45, 59, 60, 80, 84, 89, 90, 100]
  lev('music steps back under a voice, across chunks', [q([t('a', 'audio', [c('s', 0, 120, 'st')], { duck, volumeDb: -3, pan: 0.2 }), t('b', 'audio', [c('m', 40, 40, 'mo')])])], slopes, { tolerance: 0.3, ducking: { q1: { a: down } } })
  lev('keyed, sped up and reversed music steps back the same', [
    q([
      t('a', 'audio', [c('s', 0, 120, 'st', { volumeDb: { keys: [{ f: 0, v: -12 }, { f: 100, v: 0 }] } })], { duck }),
      t('v', 'video', [fast('p', 0, 'pic', -1.5, [0, 180])], { duck: { ...duck, under: ['b'] } }),
      t('b', 'audio', [fast('m', 40, 'mo', 2, [0, 80])]),
    ]),
  ], slopes, { tolerance: 0.6, ducking: { q1: { a: down, v: down } } })
  lev('a nested sequence steps back as a whole, and inside by itself', [
    q([t('v', 'video', [{ id: 'n', type: 'sequence', start: 6, version: 1, sequence: 'q2', in: 0, out: 110 } as Item], { duck: { ...duck, by: 6 } }), t('a', 'audio', [c('s', 40, 40, 'st')])]),
    q([t('ia', 'audio', [c('m', 0, 110, 'mo')], { duck }), t('iv', 'video', [c('p', 40, 40, 'pic')])], {}, 'q2'),
  ], [12, 30, 38, 44, 59, 60, 84, 88, 90, 97, 104], { tolerance: 0.3, ducking: { q1: { v: down.map(([f, v]) => [f, v / 2] as [number, number]) }, q2: { ia: down } } })
  lev('a voice that is turned off or down to nothing pushes nothing away', [q([t('a', 'audio', [c('s', 0, 70, 'st')], { duck }), t('b', 'audio', [c('m', 0, 70, 'mo', { volumeDb: -50 })]), t('v', 'video', [c('p', 0, 70, 'pic')], { muted: true })])], at, { ducking: { q1: { a: [] } } })
  lev('a nested sequence passes its own mixer, then the one it is in', [
    q([t('v', 'video', [nest], { volumeDb: -3, pan: 0.5 }), t('a', 'audio', [c('s', 0, 65, 'st')])], { masterDb: 1 }),
    q([t('ia', 'audio', [c('m', 0, 70, 'mo')], { pan: -1 }), t('iv', 'video', [c('p', 0, 70, 'pic')], { volumeDb: -9 })], { masterDb: 4 }, 'q2'),
  ], at)
}

// ---------------------------------------------------------------------------------------------------------------
// transitions and fades (cuts.ts)

type CutsIn = CutsCase extends infer C ? (C extends unknown ? Omit<C, 'expect'> : never) : never
function cutsCase(input: CutsIn) {
  uniq('cuts', input.name)
  const arr = scalarFiles.get('cuts') ?? []
  arr.push({ ...input, expect: runCutsCase(input) } as CutsCase)
  scalarFiles.set('cuts', arr)
}

function cuts() {
  const F = 'cuts'
  const t = (to: string, over: Record<string, unknown> = {}) => ({ to, kind: 'dissolve', length: 20, ...over })
  const set = (item: string, patch: Record<string, unknown>): Op => ({ op: 'setItem', sequence: SEQ, item, patch }) as Op

  // ops: c1 [0,30), c2 [30,60) on V1.
  const put = ops(F, 'setItem puts a transition on a cut', twoClips(), [set('c1', { transition: t('c2', { align: 'start', sound: false, kind: 'wipe', settings: { direction: 'up-left', softness: 12.5 } }) })])
  ops(F, 'undo of a new transition takes it off', after(put), inverseOf(put))
  ops(F, 'a second one replaces the first as a whole', after(put), [set('c1', { transition: t('c2') })])
  const off = ops(F, 'null takes a transition off', after(put), [set('c1', { transition: null })])
  ops(F, 'undo of taking it off brings it back', after(off), inverseOf(off))
  ops(F, 'a transition page is a kind', twoClips(), [set('c1', { transition: t('c2', { kind: 'effects/swirl.html', settings: { turns: 2, tint: '#ff0000', hard: true } }) })])
  for (const [name, bad] of [
    ['an unknown kind', { kind: 'swirl' }],
    ['no length', { length: 0 }],
    ['an endless length', { length: 100001 }],
    ['part of a frame', { length: 2.5 }],
    ['an unknown align', { align: 'middle' }],
    ['sound true', { sound: true }],
    ['a setting its kind has not', { settings: { color: '#000000' } }],
    ['a setting out of range', { kind: 'zoom', settings: { amount: 5 } }],
    ['a direction there is none of', { kind: 'push', settings: { direction: 'up-left' } }],
    ['keys for a setting', { kind: 'zoom', settings: { amount: { keys: [{ f: 0, v: 50 }] } } }],
    ['no item to lead to', { to: '' }],
    ['itself to lead to', { to: 'c1' }],
  ] as const) ops(F, `a transition with ${name} is Invalid`, twoClips(), [set('c1', { transition: t('c2', bad) })], { want: 'Invalid' })
  const both = ops(F, 'fades on a clip', twoClips(), [set('c1', { fadeIn: 5, fadeOut: 8, transition: t('c2') })])
  ops(F, 'null takes one fade off', after(both), [set('c1', { fadeIn: null })])
  const quiet = ops(F, 'fades of the sound alone', twoClips(), [set('c1', { soundFadeIn: 2, soundFadeOut: 1 })])
  ops(F, 'a split leaves them with the piece whose end they are on', after(quiet), [{ op: 'splitItem', sequence: SEQ, item: 'c1', at: 12, rightId: 'r1' }])
  ops(F, 'null takes one of them off', after(quiet), [set('c1', { soundFadeIn: null })])
  ops(F, 'a scene has no sound to fade alone', mixed(), [set('s1', { soundFadeIn: 1 })], { want: 'Invalid' })
  ops(F, 'a fade of 0 is Invalid', twoClips(), [set('c1', { fadeIn: 0 })], { want: 'Invalid' })
  ops(F, 'a transition on a caption is Invalid', mixed(), [set('k1', { transition: t('c2') })], { want: 'Invalid' })
  ops(F, 'a fade on a nested sequence is Invalid', mixed(), [set('n1', { fadeIn: 5 })], { want: 'Invalid' })
  ops(F, 'a transition and fades on a scene', mixed(), [set('s1', { transition: t('n1'), fadeOut: 4 })])
  ops(F, 'a locked clip keeps its cut as it is', twoClips(), [set('c1', { transition: t('c2') })], { locks: { c1: other }, want: 'Locked' })
  const cutLeft = ops(F, 'a split leaves the fade in left, the fade out and the transition right', after(both), [{ op: 'splitItem', sequence: SEQ, item: 'c1', at: 10, rightId: 'c1b' }])
  ops(F, 'undo of a split puts them back together', after(cutLeft), inverseOf(cutLeft))
  ops(F, 'splitting the clip after the cut keeps the transition', after(both), [{ op: 'splitItem', sequence: SEQ, item: 'c2', at: 40, rightId: 'c2b' }])
  const scenes = build(mixed(), [set('s1', { fadeIn: 3, fadeOut: 4 })])
  ops(F, 'a split scene shares its fades out the same way', scenes, [{ op: 'splitItem', sequence: SEQ, item: 's1', at: 120, rightId: 's2' }])
  ops(F, 'moving the clip after the cut away leaves the transition written', after(both), [mv('c2', 80)])

  // resolve
  const { project, seq } = resolveFixture()
  project.assets.k1 = asset('k1', 100, { path: 'masks/k.mp4', hasAudio: false, maskFromSec: 1, maskToSec: 2 })
  const mk = (tracks: Sequence['tracks'], id = SEQ): Sequence => ({ ...seq, id, tracks })
  const T = (id: string, kind: 'video' | 'audio' | 'caption', items: Item[]) => ({ id, kind, name: id, muted: false, items })
  const v = (id: string, start: number, inF: number, len: number, over: Record<string, unknown> = {}): Item => vitem(id, start, len, { asset: 'v2', in: inF, out: inF + len, ...over })
  const all = { start: 0, end: 1000 }
  const three = (over: Record<string, unknown> = {}) => [v('a', 0, 40, 60, { transition: t('b', over), fadeIn: 10 }), v('b', 60, 100, 30, { transition: t('c', { length: 31, align: 'end' }) }), v('c', 90, 20, 60, { fadeOut: 12, fadeIn: 5 })]
  res(F, 'three clips with a transition on each cut', project, [mk([T('v', 'video', three())])], all)
  res(F, 'the sound cut hard', project, [mk([T('v', 'video', three({ sound: false }))])], all)
  res(F, 'fades of the sound alone leave the picture, and wait where the clip has a fade or a transition', project, [mk([T('v', 'video', [v('a', 0, 40, 60, { soundFadeIn: 1, soundFadeOut: 1 }), v('b', 60, 100, 30, { soundFadeIn: 1, soundFadeOut: 1, fadeIn: 9, transition: t('c') }), v('c', 90, 20, 60, { soundFadeIn: 1 })])])], all)
  res(F, 'a range that starts and ends inside transitions', project, [mk([T('v', 'video', three())])], { start: 55, end: 82 })
  res(F, 'no footage past either edge', project, [mk([T('v', 'video', [v('a', 0, 200, 100, { transition: t('b') }), v('b', 100, 0, 100)])])], all)
  res(F, 'a transition that waits resolves as none', project, [mk([T('v', 'video', [v('a', 0, 40, 60, { transition: t('b') }), v('b', 70, 100, 30)])])], all)
  res(F, 'a still picture and a scene', project, [mk([T('v', 'video', [vitem('i', 0, 50, { asset: 'i1', transition: t('s') }), { ...scene('s', 50, 40), in: 4, version: 1, transition: t('j', { align: 'start' }) } as Item, vitem('j', 90, 30, { asset: 'i1' })])])], all)
  res(F, 'a transition between two sounds on an audio track', project, [mk([T('a', 'audio', [v('x', 0, 0, 60, { transition: t('y') }), v('y', 60, 5, 60)])])], all)
  res(F, 'sped, reversed and ramped clips run past their edges as they play', project, [mk([T('v', 'video', [
    speedClip(v('a', 0, 50, 60, { transition: t('b') }), 2),
    { ...speedClip(v('b', 30, 100, 60, { transition: t('c') }), -1), start: 30 } as Item,
    { ...speedClip(v('c', 90, 3, 40), { keys: [{ f: 0, v: 0.5 }, { f: 20, v: 2, ease: 'in' }] }), start: 90 } as Item,
  ])])], all)
  res(F, 'a masked clip holds the last picture its mask covers', project, [mk([T('v', 'video', [v('a', 0, 30, 30, { mask: { asset: 'k1', invert: false, feather: 0, grow: 0 }, transition: t('b') }), v('b', 30, 100, 60)])])], all)
  res(F, 'a Subject on top copy goes with its original', project, [mk([T('v', 'video', three()), T('w', 'video', [v('k', 0, 40, 60, { linkedTo: 'a', audio: false })])])], all)
  res(F, 'inside a nested sequence', project, [mk([T('v', 'video', [{ id: 'n', type: 'sequence', start: 100, version: 1, sequence: 'q2', in: 50, out: 85 } as Item])]), mk([T('v', 'video', three())], 'q2')], all)
  res(F, 'a transition page is the last page of both clips, and a scene comes in under it', project, [mk([T('v', 'video', [
    v('a', 0, 40, 60, { transition: t('b', { kind: 'effects/ink.html', settings: { tint: '#ff0000', hard: true } }) }),
    v('b', 60, 100, 60, { transition: t('s', { kind: 'effects/ink.html' }), effects: [{ id: 'e1', effect: 'effects/glow.html', on: true, settings: { amount: 2 } }] }),
    { ...scene('s', 120, 40), version: 1, transition: t('i', { kind: 'effects/ink.html' }) } as Item,
    vitem('i', 160, 30, { asset: 'i1' }),
  ])])], all)
  res(F, 'keys, colour and effects go on through a transition', project, [mk([T('v', 'video', [v('a', 0, 40, 60, { transition: t('b', { kind: 'zoom' }), transform: { ...TR, x: { keys: [{ f: 40, v: 0 }, { f: 110, v: 70 }] } }, color: { saturation: -1 } }), v('b', 60, 100, 60)])])], all)

  // looks, gains, values, windows
  const at = [0, 0.025, 0.1, 0.25, 0.3, 0.45, 0.5, 0.55, 0.7, 0.875, 0.975, 1]
  cutsCase({ name: 'dissolve', kind: 'dissolve', at })
  cutsCase({ name: 'dip', kind: 'dip', at })
  cutsCase({ name: 'dip to a colour', kind: 'dip', settings: { color: '#ffeedd' }, at })
  cutsCase({ name: 'push', kind: 'push', settings: { direction: 'down' }, at })
  cutsCase({ name: 'wipe', kind: 'wipe', at })
  cutsCase({ name: 'soft wipe to a corner', kind: 'wipe', settings: { direction: 'down-left', softness: 35 }, at })
  cutsCase({ name: 'zoom', kind: 'zoom', at })
  cutsCase({ name: 'a big zoom', kind: 'zoom', settings: { amount: 270.5 }, at })
  cutsCase({ name: 'whip', kind: 'whip', at })
  cutsCase({ name: 'whip up with all its blur', kind: 'whip', settings: { direction: 'up', blur: 100 }, at })
  cutsCase({ name: 'settings no kind takes fall back', kind: 'whip', settings: { direction: 'north', blur: 900 }, at: [0.4] })
  cutsCase({ name: 'a page draws both of its pictures', kind: 'effects/swirl.html', settings: { turns: 2 }, at: [0.2] })
  // Motion blur, in a window of 20 frames.
  const mid = [0.025, 0.125, 0.325, 0.475, 0.525, 0.725, 0.975]
  for (const [kind, settings] of [['push', { motionBlur: 50 }], ['wipe', { motionBlur: 100 }], ['wipe', { softness: 30, motionBlur: 100 }], ['zoom', { amount: 200, motionBlur: 75 }], ['whip', { motionBlur: 50 }], ['whip', { blur: 0, motionBlur: 100 }], ['dissolve', { motionBlur: 100 }]] as const)
    cutsCase({ name: `motion blur: ${kind} ${JSON.stringify(settings)}`, kind, settings, at: mid, frame: 0.05 })
  const frames = [-5, 0, 0.25, 1, 4.5, 9, 9.99, 10, 25, 30, 34.5, 39, 40, 50]
  cutsCase({ name: 'a fade in and out', ramps: [{ start: 0, end: 10, dir: 'in' }, { start: 30, end: 40, dir: 'out' }], frames })
  cutsCase({ name: 'a crossfade in and out', ramps: [{ start: 0, end: 10, dir: 'in', cross: true }, { start: 30, end: 40, dir: 'out', cross: true }], frames })
  cutsCase({ name: 'fades that meet', ramps: [{ start: 0, end: 30, dir: 'in' }, { start: 9, end: 40, dir: 'out' }], frames })
  const zoomed = [v('a', 0, 40, 60, { transition: t('b', { kind: 'zoom', settings: { amount: 130 } }), fadeIn: 7, transform: { ...TR, x: 120, y: -30, anchorX: 15, scale: 0.5, opacity: 0.8 } }), v('b', 60, 100, 60, { transform: { ...TR, rotation: 30, anchorY: -8 } })]
  const ls = resolveTimeline(structuredClone(project), new Map([[SEQ, mk([T('v', 'video', zoomed)])]]), SEQ, all)
  cutsCase({ name: 'a fading layer', layer: ls[0]!, frames: [0, 1, 3, 7, 20] })
  cutsCase({ name: 'the first picture of a zoom', layer: ls.find((l) => l.cut?.side === 'from')!, frames: [50, 55, 60, 69] })
  cutsCase({ name: 'the second picture of a zoom', layer: ls.find((l) => l.cut?.side === 'to')!, frames: [50, 55, 60, 69] })
  const blurred = resolveTimeline(structuredClone(project), new Map([[SEQ, mk([T('v', 'video', [{ ...zoomed[0]!, transition: t('b', { kind: 'zoom', settings: { amount: 130, motionBlur: 100 } }) } as Item, zoomed[1]!])])]]), SEQ, all)
  for (const side of ['from', 'to'] as const) cutsCase({ name: `the ${side} picture of a zoom with motion blur`, layer: blurred.find((l) => l.cut?.side === side)!, frames: [50, 55, 60, 69] })
  cutsCase({ name: 'windows of three clips', project, sequence: mk([T('v', 'video', three())]) })
  cutsCase({ name: 'windows held for want of footage', project, sequence: mk([T('v', 'video', [v('a', 0, 200, 95, { transition: t('b') }), v('b', 95, 3, 100)])]) })
  cutsCase({ name: 'clips of a frame or two have none or little', project, sequence: mk([T('v', 'video', [v('a', 0, 40, 60, { transition: t('b') }), v('b', 60, 100, 1, { transition: t('c') }), v('c', 61, 100, 3, { transition: t('d') }), v('d', 64, 10, 3)])]) })
}

// ---------------------------------------------------------------------------------------------------------------
// write

function sorted<T>(m: Map<string, T[]>): Array<[string, T[]]> {
  return [...m.entries()].sort((a, b) => a[0].localeCompare(b[0]))
}

// ---------------------------------------------------------------------------------------------------------------
// the grade (pro editor, stage 4): colour patches with its fields, and the tables the wheels and curves make

function gradeOps() {
  const F = 'grade'
  const two = twoClips()
  const set = (item: string, color: unknown): Op => ({ op: 'setItem', sequence: SEQ, item, patch: { color } }) as Op
  const S = [[0, 0], [0.25, 0.15], [0.75, 0.85], [1, 1]]
  const look = { liftB: 0.1, gammaR: { keys: [{ f: 0, v: 0 }, { f: 20, v: 0.4 }] }, gainG: -0.2, curve: S, lut: 'luts/필름.cube', lutStrength: 0.5 }
  const on = ops(F, 'setItem sets wheels, a curve and a LUT', two, [set('c1', { exposure: 0.5, ...look })])
  ops(F, 'undo of the grade', after(on), inverseOf(on))
  const off = ops(F, 'a null in a colour patch takes that field away', after(on), [set('c1', { curve: null, lut: null, lutStrength: null, liftB: 0.2 })])
  ops(F, 'undo of the fields taken away', after(off), inverseOf(off))
  ops(F, 'a null for a field that is not there changes nothing else', after(on), [set('c1', { curveR: null })])
  ops(F, 'a colour block goes with its last field', build(two, [set('c1', { exposure: 1 })]), [set('c1', { exposure: null })])
  ops(F, 'linked copy follows a grade and what it takes away', build(two, [{ op: 'setItem', sequence: SEQ, item: 'c2', patch: { linkedTo: 'c1' } } as Op, set('c1', look)]), [set('c1', { lut: null, gainR: 1 })])
  const bad = (name: string, color: unknown) => ops(F, name, two, [set('c1', color)], { want: 'Invalid' })
  bad('a wheel out of range is Invalid', { liftR: 1.5 })
  bad('a curve of one point is Invalid', { curve: [[0, 0]] })
  bad('a curve of 17 points is Invalid', { curve: Array.from({ length: 17 }, (_, i) => [i / 16, i / 16]) })
  bad('a curve that goes back is Invalid', { curveG: [[0, 0], [0.5, 0.5], [0.5, 0.6], [1, 1]] })
  bad('a curve point outside 0..1 is Invalid', { curveB: [[0, 0], [1, 1.2]] })
  bad('a LUT outside luts/ is Invalid', { lut: 'media/film.cube' })
  bad('a LUT path with .. is Invalid', { lut: 'luts/../film.cube' })
  bad('a LUT strength over 1 is Invalid', { lut: 'luts/film.cube', lutStrength: 1.5 })
  const picked = ops(F, 'a grade kept to one colour', after(on), [set('c1', { pick: '#C81E1e', pickRange: { keys: [{ f: 0, v: 0.1 }, { f: 9, v: 0.4 }] }, pickEdge: 0, pickInvert: true })])
  ops(F, 'undo of the one colour', after(picked), inverseOf(picked))
  ops(F, 'a null takes the one colour away', after(picked), [set('c1', { pick: null, pickRange: null, pickEdge: null, pickInvert: null })])
  bad('a picked colour that is none is Invalid', { pick: 'red' })
  bad('a range over 1 is Invalid', { pick: '#ff0000', pickRange: 1.1 })
}

/** The one colour a grade is kept to: its values, its table (a check sum of all, and each 4096th) and its levels. */
function picks(): unknown[] {
  const cases: [string, PickFields, number][] = [
    ['a red coat', { pick: '#c81e1e' }, 0],
    ['skin, keyed', { pick: '#dcaa8c', pickRange: { keys: [{ f: 0, v: 0 }, { f: 10, v: 0.3 }] }, pickEdge: 0.05 }, 5],
    ['a grey, all but it', { pick: '#808080', pickRange: 0.1, pickEdge: 0.3, pickInvert: true }, 0],
    ['black, without an edge', { pick: '#000000', pickRange: 0.25, pickEdge: 0 }, 0],
    ['a pale blue', { pick: '#a0c8f0', pickRange: 1, pickEdge: 1 }, 0],
    ['a dull green', { pick: '#26382a' }, 0],
    ['hardly a colour', { pick: '#7c8080' }, 0],
  ]
  return cases.map(([name, color, frame]) => {
    const v = pickAt(color, frame)!
    const t = pickTable(v.color)
    let sum = 0x811c9dc5
    for (const n of t) sum = Math.imul(sum ^ n, 0x01000193) >>> 0
    const some = [...t].filter((_, i) => i % 4096 === 0)
    return { name, color, frame, expect: { pick: v, axes: pickAxes(v.color), sum, some, levels: Array.from({ length: 256 }, (_, d) => pickLevel(d, v)) } }
  })
}

function gradeTables(): unknown[] {
  const cases: [string, GradeFields, number][] = [
    ['lift', { liftR: 0.4, liftG: -0.4, liftB: 1 }, 0],
    ['gamma', { gammaR: 0.5, gammaG: -0.5, gammaB: -1 }, 0],
    ['gain', { gainR: 0.3, gainG: -0.3, gainB: 1 }, 0],
    ['all three wheels', { liftR: 0.1, liftG: -0.05, gammaR: -0.2, gammaB: 0.35, gainG: 0.15, gainB: -0.4 }, 0],
    ['keyed wheels between two keys', { liftR: { keys: [{ f: 0, v: 0 }, { f: 10, v: 1, ease: 'inOut' }] }, gainB: { keys: [{ f: 0, v: -1 }, { f: 20, v: 1 }] } }, 7.5],
    ['an S curve for all channels', { curve: [[0, 0], [0.25, 0.12], [0.75, 0.9], [1, 1]] }, 0],
    ['a curve per channel under the one for all', { curveR: [[0, 0.2], [1, 0.8]], curveG: [[0.1, 0], [0.4, 0.7], [0.6, 0.7], [0.9, 1]], curveB: [[0, 1], [1, 0]], curve: [[0, 0], [0.5, 0.6], [1, 1]] }, 0],
    ['wheels under a curve of 16 points', { gammaR: 0.3, liftG: 0.2, curve: Array.from({ length: 16 }, (_, i) => [i / 15, Math.round(((i / 15) ** 2 * 0.7 + (i % 3) * 0.1) * 1000) / 1000] as [number, number]) }, 0],
    ['a LUT alone', { lut: 'luts/a.cube', lutStrength: { keys: [{ f: 0, v: 0 }, { f: 4, v: 1 }] } }, 1],
  ]
  return cases.map(([name, color, frame]) => {
    const grade = gradeAt(color, frame)!
    const t = [...gradeTable(grade)]
    return { name, color, frame, expect: { grade, table: [t.slice(0, 256), t.slice(256, 512), t.slice(512)] } }
  })
}

/** One case per block, one top-level key per line, values compact: keeps the 5,000-item case small and diffs line-based. */
function render(cases: unknown[]): string {
  const block = (c: unknown) => `  {\n${Object.entries(c as Record<string, unknown>).map(([k, v]) => `    ${JSON.stringify(k)}: ${JSON.stringify(v)}`).join(',\n')}\n  }`
  return `[\n${cases.map(block).join(',\n')}\n]\n`
}

function write(dir: string, files: Map<string, unknown[]>) {
  const d = join(OUT, dir)
  mkdirSync(d, { recursive: true })
  for (const f of readdirSync(d)) if (f.endsWith('.json')) rmSync(join(d, f))
  for (const [file, cases] of sorted(files)) writeFileSync(join(d, `${file}.json`), render(cases))
}

function main() {
  const realRandom = Math.random
  const realNow = Date.now
  Math.random = () => {
    throw new Error('Math.random during corpus generation: give every id explicitly')
  }
  Date.now = () => {
    throw new Error('Date.now during corpus generation: give every timestamp explicitly')
  }
  try {
    versions()
    locks()
    overlap()
    split()
    trim()
    itemRules()
    errors()
    context()
    inverses()
    keyOps()
    speedOps()
    gradeOps()
    scale()
    trackSwitch()
    trackFields()
    sound()
    clipSound()
    blurs()
    adjustments()
    cutting()
    steadying()
    projectSettings()
    history()
    trackHistory()
    soundHistory()
    projectSettingsHistory()
    resolves()
    scalars()
    timemaps()
    withSpeedCases()
    values()
    levels()
    cuts()
  } finally {
    Math.random = realRandom
    Date.now = realNow
  }
  write('ops', opsFiles as Map<string, unknown[]>)
  write('history', histFiles as Map<string, unknown[]>)
  write('resolve', resFiles as Map<string, unknown[]>)
  write('keys', scalarFiles as Map<string, unknown[]>)
  write('sound', new Map([['levels', levelCases]]))
  write('grade', new Map([['tables', gradeTables()], ['pick', picks()]]))
  const n = (m: Map<string, unknown[]>) => [...m.values()].reduce((s, a) => s + a.length, 0)
  console.log(`conformance: ${n(opsFiles)} ops cases in ${opsFiles.size} files, ${n(histFiles)} history cases in ${histFiles.size} files, ${n(resFiles)} resolve cases in ${resFiles.size} files`)
}

void jsonify
main()
