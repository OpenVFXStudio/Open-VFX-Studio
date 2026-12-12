import { describe, expect, it } from 'vitest'
import {
  applyOps,
  createProject,
  DEFAULT_TRANSFORM,
  History,
  type Actor,
  type Asset,
  type Item,
  type Locks,
  type Op,
  type OpState,
} from '../src/index.js'

const human: Actor = { kind: 'human', name: 'josh' }
const agent: Actor = { kind: 'agent', name: 'claude' }
const noLocks: Locks = new Map()

function asset(id: string, durationFrames: number): Asset {
  return {
    id,
    path: `media/${id}.mp4`,
    kind: 'video',
    durationFrames,
    srcFps: 30,
    width: 1920,
    height: 1080,
    hasAudio: true,
    vfr: false,
    proxy: null,
    meta: {},
  }
}

function clip(id: string, start: number, inF: number, out: number) {
  return { id, type: 'clip' as const, asset: 'a1', start, in: inF, out, volumeDb: 0, transform: DEFAULT_TRANSFORM }
}

function find(state: OpState, seq: string, id: string): Item | undefined {
  for (const t of state.sequences.get(seq)!.tracks) {
    const it = t.items.find((i) => i.id === id)
    if (it) return it
  }
  return undefined
}

function withoutVersions(s: OpState) {
  const copy = structuredClone(s)
  for (const q of copy.sequences.values()) for (const t of q.tracks) for (const it of t.items) delete (it as Partial<Item>).version
  return copy
}

/** A live editing session: state + history, with every applied batch recorded. */
function session() {
  const { project, sequence } = createProject('Demo')
  project.assets.a1 = asset('a1', 300)
  let state: OpState = { project, sequences: new Map([[sequence.id, sequence]]) }
  const seq = sequence.id
  const v1 = sequence.tracks[0]!.id
  const cc = sequence.tracks[2]!.id
  const history = new History()

  function edit(actor: Actor, description: string, ops: Op[], runId: string | null = null) {
    const r = applyOps(state, ops, actor, noLocks)
    if (!r.ok) throw new Error(`${r.error.code}: ${r.error.message}`)
    state = r.state
    return history.record({ actor, runId, description, ops, inverse: r.inverse, touched: r.touched })
  }

  const current = (id: string) => find(state, seq, id)?.version

  // c1 [0,30), c2 [30,60), c3 [60,90) on V1 (all version 1), made by the human
  edit(human, 'add clips', [
    { op: 'addItem', sequence: seq, track: v1, item: clip('c1', 0, 0, 30) },
    { op: 'addItem', sequence: seq, track: v1, item: clip('c2', 30, 30, 60) },
    { op: 'addItem', sequence: seq, track: v1, item: clip('c3', 60, 60, 90) },
  ])

  return {
    seq,
    v1,
    cc,
    history,
    edit,
    current,
    get state() {
      return state
    },
    set state(s: OpState) {
      state = s
    },
  }
}

/** The agent run used by several tests: 3 entries touching c1, c2 and c3. */
function agentRun(s: ReturnType<typeof session>) {
  const run = s.history.beginRun(agent, 'tighten the intro')
  s.edit(agent, 'move c1', [{ op: 'moveItem', sequence: s.seq, item: 'c1', start: 100 }], run.id)
  s.edit(agent, 'trim c2', [{ op: 'trimItem', sequence: s.seq, item: 'c2', edge: 'end', to: 50 }], run.id)
  s.edit(
    agent,
    'move c3 and c1 again',
    [
      { op: 'moveItem', sequence: s.seq, item: 'c3', start: 200 },
      { op: 'setItem', sequence: s.seq, item: 'c1', patch: { volumeDb: -6 } },
    ],
    run.id,
  )
  s.history.endRun(run.id)
  return run
}

function applyPlan(s: ReturnType<typeof session>, ops: Op[], actor: Actor = human) {
  const r = applyOps(s.state, ops, actor, noLocks)
  if (!r.ok) throw new Error(`${r.error.code}: ${r.error.message}`)
  s.state = r.state
  return r
}

describe('runs', () => {
  it('beginRun/endRun record the run and its timing', () => {
    const h = new History()
    const run = h.beginRun(agent, 'make a rough cut')
    expect(run).toMatchObject({ actor: agent, description: 'make a rough cut', endedAt: null })
    expect(typeof run.id).toBe('string')
    expect(Number.isNaN(Date.parse(run.startedAt))).toBe(false)
    h.endRun(run.id)
    expect(h.runs()[0]!.endedAt).not.toBeNull()
    expect(() => h.endRun('nope')).toThrow()
    expect(() => h.record({ actor: agent, runId: 'nope', description: 'x', ops: [], inverse: [], touched: {} })).toThrow()
  })
})

describe('undoPlan', () => {
  it('undoes an agent run of 3 entries as one plan, restoring the pre-run state', () => {
    const s = session()
    const before = structuredClone(s.state)
    const run = agentRun(s)
    expect(s.history.entries().filter((e) => e.runId === run.id)).toHaveLength(3)

    const plan = s.history.undoPlan({ runId: run.id }, s.current)
    expect(plan.conflicts).toEqual([])
    const undo = applyPlan(s, plan.ops)
    expect(withoutVersions(s.state)).toStrictEqual(withoutVersions(before))
    // versions only climb (R14): every restored item is newer than the run left it
    expect(undo.touched).toEqual({ c1: 4, c2: 3, c3: 3 })
  })

  it('reports a clip the human edited after the run as a conflict and leaves their edit in place (Review Focus 3)', () => {
    const s = session()
    const before = structuredClone(s.state)
    const run = agentRun(s)
    s.edit(human, 'nudge c3', [{ op: 'moveItem', sequence: s.seq, item: 'c3', start: 250 }])

    const plan = s.history.undoPlan({ runId: run.id }, s.current)
    expect(plan.conflicts).toEqual(['c3'])
    applyPlan(s, plan.ops)
    const { c1, c2 } = { c1: find(s.state, s.seq, 'c1')!, c2: find(s.state, s.seq, 'c2')! }
    expect({ ...c1, version: 0 }).toEqual({ ...find(before, s.seq, 'c1')!, version: 0 })
    expect({ ...c2, version: 0 }).toEqual({ ...find(before, s.seq, 'c2')!, version: 0 })
    expect(find(s.state, s.seq, 'c3')).toMatchObject({ start: 250 })
  })

  it('merges per item: expect is the newest version the run left, so a later race still fails safely', () => {
    const s = session()
    const run = agentRun(s)
    const plan = s.history.undoPlan({ runId: run.id }, s.current)
    const restore = plan.ops.find((o) => o.op === 'restoreItems')
    expect(restore).toBeDefined()
    if (restore?.op !== 'restoreItems') return
    expect(restore.items.map((e) => [e.id, e.expect])).toEqual([
      ['c1', 3],
      ['c2', 2],
      ['c3', 2],
    ])
    // c1's put is the snapshot from before the run, not the one between the run's entries
    expect(restore.items[0]!.put!.item).toMatchObject({ start: 0, volumeDb: 0 })
    // a race between planning and applying makes the whole plan fail instead of clobbering
    applyPlan(s, [{ op: 'moveItem', sequence: s.seq, item: 'c2', start: 400 }], human)
    const r = applyOps(s.state, plan.ops, human, noLocks)
    expect(r.ok).toBe(false)
    if (!r.ok) expect(r.error.code).toBe('StaleVersion')
  })

  it('removes items the run created and re-creates items it deleted, at a version above any it had', () => {
    const s = session()
    const before = structuredClone(s.state)
    const run = s.history.beginRun(agent, 'restructure')
    s.edit(agent, 'add c4', [{ op: 'addItem', sequence: s.seq, track: s.v1, item: clip('c4', 120, 0, 10) }], run.id)
    s.edit(agent, 'move c2', [{ op: 'moveItem', sequence: s.seq, item: 'c2', start: 300 }], run.id)
    s.edit(agent, 'delete c2, move c4', [
      { op: 'deleteItem', sequence: s.seq, item: 'c2' },
      { op: 'moveItem', sequence: s.seq, item: 'c4', start: 130 },
    ], run.id)
    const plan = s.history.undoPlan({ runId: run.id }, s.current)
    expect(plan.conflicts).toEqual([])
    applyPlan(s, plan.ops)
    expect(withoutVersions(s.state)).toStrictEqual(withoutVersions(before))
    // c2 reached version 2 inside the run; its restored copy must be newer than that
    expect(find(s.state, s.seq, 'c2')!.version).toBe(3)
  })

  it('treats an item the run deleted but someone re-created, or that someone deleted after the run, as a conflict', () => {
    const s = session()
    const run = s.history.beginRun(agent, 'cleanup')
    s.edit(agent, 'delete c1', [{ op: 'deleteItem', sequence: s.seq, item: 'c1' }], run.id)
    s.edit(agent, 'move c2', [{ op: 'moveItem', sequence: s.seq, item: 'c2', start: 300 }], run.id)
    s.edit(agent, 'move c3', [{ op: 'moveItem', sequence: s.seq, item: 'c3', start: 400 }], run.id)
    s.edit(human, 'my own c1', [{ op: 'addItem', sequence: s.seq, track: s.v1, item: clip('c1', 500, 0, 10) }])
    s.edit(human, 'drop c2', [{ op: 'deleteItem', sequence: s.seq, item: 'c2' }])

    const plan = s.history.undoPlan({ runId: run.id }, s.current)
    expect(plan.conflicts.sort()).toEqual(['c1', 'c2'])
    applyPlan(s, plan.ops)
    expect(find(s.state, s.seq, 'c1')).toMatchObject({ start: 500, version: 1 })
    expect(find(s.state, s.seq, 'c2')).toBeUndefined()
    expect(find(s.state, s.seq, 'c3')).toMatchObject({ start: 60 })
  })

  it('undoes track removal and addition across entries in reverse order (remove T, then add U)', () => {
    const s = session()
    const before = structuredClone(s.state)
    const run = s.history.beginRun(agent, 'retrack')
    s.edit(agent, 'remove CC', [{ op: 'removeTrack', sequence: s.seq, track: s.cc }], run.id)
    s.edit(agent, 'add V2', [{ op: 'addTrack', sequence: s.seq, kind: 'video', name: 'V2', id: 'tU' }], run.id)
    s.edit(agent, 'c1 onto V2', [{ op: 'moveItem', sequence: s.seq, item: 'c1', start: 0, track: 'tU' }], run.id)
    const plan = s.history.undoPlan({ runId: run.id }, s.current)
    applyPlan(s, plan.ops)
    expect(withoutVersions(s.state)).toStrictEqual(withoutVersions(before))
  })

  it('undoes a single entry by id; undoing the rest of its run later counts that undo as part of the run', () => {
    const s = session()
    const before = structuredClone(s.state)
    const run = agentRun(s)
    const last = s.history.entries().at(-1)!
    const one = s.history.undoPlan({ entryId: last.id }, s.current)
    expect(one.conflicts).toEqual([])
    const r = applyPlan(s, one.ops)
    s.history.record({ actor: human, runId: null, description: `Undo: ${last.description}`, ops: one.ops, inverse: r.inverse, touched: r.touched, undoOf: { entryId: last.id } })
    s.history.markUndone({ entryId: last.id })
    expect(find(s.state, s.seq, 'c3')).toMatchObject({ start: 60 })
    expect(find(s.state, s.seq, 'c1')).toMatchObject({ start: 100, volumeDb: 0 })
    expect(s.history.undoPlan({ entryId: last.id }, s.current)).toEqual({ ops: [], conflicts: [] })

    // c1 and c3 now carry versions written by that undo; they are still "ours", not conflicts
    const rest = s.history.undoPlan({ runId: run.id }, s.current)
    expect(rest.conflicts).toEqual([])
    applyPlan(s, rest.ops)
    expect(withoutVersions(s.state)).toStrictEqual(withoutVersions(before))
  })

  it('treats an id the human deleted, re-added and edited back to the same version as a conflict (ABA via id reuse)', () => {
    const s = session()
    const run = s.history.beginRun(agent, 'shuffle')
    s.edit(agent, 'move c1', [{ op: 'moveItem', sequence: s.seq, item: 'c1', start: 100 }], run.id)
    s.edit(agent, 'move c1 again', [{ op: 'moveItem', sequence: s.seq, item: 'c1', start: 110 }], run.id)
    s.edit(agent, 'move c2', [{ op: 'moveItem', sequence: s.seq, item: 'c2', start: 300 }], run.id)
    expect(s.current('c1')).toBe(3)
    s.edit(human, 'delete c1', [{ op: 'deleteItem', sequence: s.seq, item: 'c1' }])
    s.edit(human, 'my c1', [{ op: 'addItem', sequence: s.seq, track: s.v1, item: clip('c1', 500, 0, 10) }])
    s.edit(human, 'edit c1', [{ op: 'setItem', sequence: s.seq, item: 'c1', patch: { volumeDb: -1 } }])
    s.edit(human, 'edit c1 again', [{ op: 'setItem', sequence: s.seq, item: 'c1', patch: { volumeDb: -2 } }])
    expect(s.current('c1')).toBe(3)
    const mine = structuredClone(find(s.state, s.seq, 'c1'))

    const plan = s.history.undoPlan({ runId: run.id }, s.current)
    expect(plan.conflicts).toEqual(['c1'])
    applyPlan(s, plan.ops)
    expect(find(s.state, s.seq, 'c1')).toStrictEqual(mine)
    expect(find(s.state, s.seq, 'c2')).toMatchObject({ start: 30 })
  })

  it('lists an item whose current version is below the recorded one as a conflict instead of failing the plan', () => {
    const s = session()
    const run = s.history.beginRun(agent, 'shuffle')
    s.edit(agent, 'move c1 twice', [{ op: 'moveItem', sequence: s.seq, item: 'c1', start: 100 }], run.id)
    s.edit(agent, 'move c1 again', [{ op: 'moveItem', sequence: s.seq, item: 'c1', start: 110 }], run.id)
    s.edit(human, 'delete c1', [{ op: 'deleteItem', sequence: s.seq, item: 'c1' }])
    s.edit(human, 'my c1', [{ op: 'addItem', sequence: s.seq, track: s.v1, item: clip('c1', 500, 0, 10) }])
    const plan = s.history.undoPlan({ runId: run.id }, s.current)
    expect(plan.conflicts).toEqual(['c1'])
    applyPlan(s, plan.ops)
    expect(find(s.state, s.seq, 'c1')).toMatchObject({ start: 500, version: 1 })
  })

  it('treats a human edit sandwiched between two of the run entries as a conflict', () => {
    const s = session()
    const run = s.history.beginRun(agent, 'shuffle')
    s.edit(agent, 'move c1', [{ op: 'moveItem', sequence: s.seq, item: 'c1', start: 100 }], run.id)
    s.edit(human, 'quieter c1', [{ op: 'setItem', sequence: s.seq, item: 'c1', patch: { volumeDb: -9 } }])
    s.edit(agent, 'move c1 again', [{ op: 'moveItem', sequence: s.seq, item: 'c1', start: 110 }], run.id)
    s.edit(agent, 'move c2', [{ op: 'moveItem', sequence: s.seq, item: 'c2', start: 300 }], run.id)
    const plan = s.history.undoPlan({ runId: run.id }, s.current)
    expect(plan.conflicts).toEqual(['c1'])
    applyPlan(s, plan.ops)
    expect(find(s.state, s.seq, 'c1')).toMatchObject({ start: 110, volumeDb: -9 })
    expect(find(s.state, s.seq, 'c2')).toMatchObject({ start: 30 })
  })

  it('detects a sandwiched edit from versions alone when the history lacks the other entry', () => {
    const s = session()
    const run = s.history.beginRun(agent, 'shuffle')
    s.edit(agent, 'move c1', [{ op: 'moveItem', sequence: s.seq, item: 'c1', start: 100 }], run.id)
    // an edit applied without being recorded (e.g. history from another session)
    applyPlan(s, [{ op: 'setItem', sequence: s.seq, item: 'c1', patch: { volumeDb: -9 } }])
    s.edit(agent, 'move c1 again', [{ op: 'moveItem', sequence: s.seq, item: 'c1', start: 110 }], run.id)
    const plan = s.history.undoPlan({ runId: run.id }, s.current)
    expect(plan.conflicts).toEqual(['c1'])
  })

  it('throws for an unknown target', () => {
    const h = new History()
    expect(() => h.undoPlan({ entryId: 'nope' }, () => undefined)).toThrow()
    expect(() => h.undoPlan({ runId: 'nope' }, () => undefined)).toThrow()
  })
})

describe('markUndone', () => {
  it('markUndone on a run marks every entry of the run and returns the changed summaries', () => {
    const s = session()
    const run = agentRun(s)
    const changed = s.history.markUndone({ runId: run.id })
    expect(changed.map((e) => e.id)).toEqual(s.history.entries().filter((e) => e.runId === run.id).map((e) => e.id))
    expect(changed.every((e) => e.undone && !('ops' in e))).toBe(true)
    expect(s.history.markUndone({ runId: run.id })).toEqual([])
    expect(s.history.entries().filter((e) => e.runId === run.id).every((e) => e.undone)).toBe(true)
    expect(s.history.entries()[0]!.undone).toBe(false)
    expect(s.history.undoPlan({ runId: run.id }, s.current)).toEqual({ ops: [], conflicts: [] })
  })
})

describe('append-only log (I6)', () => {
  it('drain() hands out each change once; fromRecords rebuilds the same history', () => {
    const s = session()
    const run = agentRun(s)
    s.history.markUndone({ entryId: s.history.entries()[1]!.id })
    const records = s.history.drain()
    expect(s.history.drain()).toEqual([])
    expect(records.filter((r) => r.t === 'run')).toHaveLength(2) // begin + end
    const copy = History.fromRecords(JSON.parse(JSON.stringify(records)))
    expect(copy.toJSON()).toStrictEqual(s.history.toJSON())
    expect(copy.undoPlan({ runId: run.id }, s.current)).toStrictEqual(s.history.undoPlan({ runId: run.id }, s.current))
    expect(History.fromRecords(s.history.snapshotRecords()).toJSON()).toStrictEqual(s.history.toJSON())
  })

  it('summaries() leave out ops, inverse and touched', () => {
    const s = session()
    const [first] = s.history.summaries()
    expect(first).toBeDefined()
    expect(Object.keys(first!).sort()).toEqual(['actor', 'at', 'description', 'id', 'runId', 'undone'])
  })
})

describe('toJSON', () => {
  it('round-trips through new History(...)', () => {
    const s = session()
    const run = agentRun(s)
    s.history.markUndone({ entryId: s.history.entries()[1]!.id })
    const json = JSON.parse(JSON.stringify(s.history.toJSON()))
    const copy = new History(json.entries, json.runs)
    expect(copy.toJSON()).toStrictEqual(s.history.toJSON())
    expect(copy.undoPlan({ runId: run.id }, s.current)).toStrictEqual(s.history.undoPlan({ runId: run.id }, s.current))
    // the copy is independent of the original
    copy.markUndone({ runId: run.id })
    expect(s.history.entries().filter((e) => e.undone)).toHaveLength(1)
  })
})
