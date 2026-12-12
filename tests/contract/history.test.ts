import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import { addFakeAsset, agent, cleanupTmp, clipOp, createProject, human, itemsOf, startBinaryCore, type BinaryCore } from './harness.js'

let core: BinaryCore
beforeAll(async () => {
  core = await startBinaryCore()
})
afterAll(async () => {
  await core.stop()
  cleanupTmp()
})

async function fresh() {
  const p = await createProject(core)
  await addFakeAsset(core)
  return p
}
const ids = async (seqId: string) => itemsOf((await core.api('GET', `/api/sequence/${seqId}`)).json).map((i) => i.id)

describe('history: runs and undo', () => {
  it('begins and ends a run; ops join it; history lists the run and its entries', async () => {
    const { seqId, v1 } = await fresh()
    const run = await core.api('POST', '/api/runs', { actor: agent, description: 'two clips' })
    expect(run.status).toBe(200)
    expect(run.json).toMatchObject({ id: expect.any(String), actor: agent, description: 'two clips', endedAt: null })
    const runId: string = run.json.id
    expect((await core.api('POST', '/api/ops', { actor: agent, runId, ops: [clipOp(seqId, v1, 'r1', 0)] })).status).toBe(200)
    expect((await core.api('POST', '/api/ops', { actor: agent, runId, ops: [clipOp(seqId, v1, 'r2', 100)] })).status).toBe(200)
    const end = await core.api('POST', `/api/runs/${runId}/end`)
    expect(end.status).toBe(200)
    expect(end.json.endedAt).not.toBeNull()

    const h = (await core.api('GET', '/api/history')).json
    expect(h.runs.find((r: any) => r.id === runId)).toMatchObject({ description: 'two clips', endedAt: expect.anything() })
    expect(h.entries.filter((e: any) => e.runId === runId)).toHaveLength(2)

    expect((await core.api('POST', '/api/runs/nope/end')).status).toBe(404)
    // Ended runs and runs of another actor take no more ops.
    const ended = await core.api('POST', '/api/ops', { actor: agent, runId, ops: [clipOp(seqId, v1, 'x', 200)] })
    expect([ended.status, ended.json.error.code]).toEqual([409, 'Invalid'])
    const run2 = (await core.api('POST', '/api/runs', { actor: agent, description: 'other' })).json.id
    const wrongActor = await core.api('POST', '/api/ops', { actor: human, runId: run2, ops: [clipOp(seqId, v1, 'x', 200)] })
    expect([wrongActor.status, wrongActor.json.error.code]).toEqual([409, 'Invalid'])
    expect((await core.api('POST', '/api/ops', { actor: agent, runId: 'nope', ops: [clipOp(seqId, v1, 'x', 200)] })).status).toBe(404)
  })

  it('undoes a whole run and records an `Undo: <description>` entry', async () => {
    const { seqId, v1 } = await fresh()
    const runId: string = (await core.api('POST', '/api/runs', { actor: agent, description: 'add two' })).json.id
    await core.api('POST', '/api/ops', { actor: agent, runId, ops: [clipOp(seqId, v1, 'a1', 0)] })
    await core.api('POST', '/api/ops', { actor: agent, runId, ops: [clipOp(seqId, v1, 'a2', 100)] })
    await core.api('POST', `/api/runs/${runId}/end`)
    expect(await ids(seqId)).toEqual(['a1', 'a2'])
    const u = await core.api('POST', '/api/undo', { runId, actor: human })
    expect(u.status).toBe(200)
    expect(u.json).toEqual({ undone: 2, conflicts: [] })
    expect(await ids(seqId)).toEqual([])
    const h = (await core.api('GET', '/api/history')).json
    const last = h.entries.at(-1)
    expect(last).toMatchObject({ description: 'Undo: add two', undoOf: { runId }, actor: human })
    expect(h.entries.filter((e: any) => e.runId === runId).every((e: any) => e.undone === true)).toBe(true)
  })

  it('lists conflicts and applies nothing unless forced; force undoes the non-conflicting part', async () => {
    const { seqId, v1 } = await fresh()
    const runId: string = (await core.api('POST', '/api/runs', { actor: agent, description: 'two clips' })).json.id
    await core.api('POST', '/api/ops', { actor: agent, runId, ops: [clipOp(seqId, v1, 'r1', 0)] })
    await core.api('POST', '/api/ops', { actor: agent, runId, ops: [clipOp(seqId, v1, 'r2', 100)] })
    await core.api('POST', `/api/runs/${runId}/end`)
    // The human moves r2 afterwards: undoing the run conflicts on r2.
    expect((await core.api('POST', '/api/ops', { actor: human, ops: [{ op: 'moveItem', sequence: seqId, item: 'r2', start: 200, expect: 1 }] })).status).toBe(200)
    const blocked = await core.api('POST', '/api/undo', { runId })
    expect(blocked.status).toBe(200)
    expect(blocked.json).toEqual({ undone: 0, conflicts: ['r2'] })
    expect(await ids(seqId)).toEqual(['r1', 'r2'])
    const forced = await core.api('POST', '/api/undo', { runId, force: true })
    expect(forced.json).toEqual({ undone: 1, conflicts: ['r2'] })
    expect(await ids(seqId)).toEqual(['r2'])
  })

  it('undoes one entry by entryId; 404 for unknown run/entry; exactly one target is required', async () => {
    const { seqId, v1 } = await fresh()
    const r = await core.api('POST', '/api/ops', { actor: human, ops: [clipOp(seqId, v1, 'e1', 0)] })
    const u = await core.api('POST', '/api/undo', { entryId: r.json.entryId })
    expect(u.json).toEqual({ undone: 1, conflicts: [] })
    expect(await ids(seqId)).toEqual([])
    expect((await core.api('POST', '/api/undo', { entryId: 'hnope' })).status).toBe(404)
    expect((await core.api('POST', '/api/undo', { runId: 'rnope' })).status).toBe(404)
    expect((await core.api('POST', '/api/undo', {})).status).toBe(400)
    expect((await core.api('POST', '/api/undo', { runId: 'a', entryId: 'b' })).status).toBe(400)
  })

  it('redoes by undoing the Undo entry: the items come back', async () => {
    const { seqId, v1 } = await fresh()
    const r = await core.api('POST', '/api/ops', { actor: human, ops: [clipOp(seqId, v1, 'z1', 0), clipOp(seqId, v1, 'z2', 100)] })
    await core.api('POST', '/api/undo', { entryId: r.json.entryId })
    expect(await ids(seqId)).toEqual([])
    const undoEntry = (await core.api('GET', '/api/history')).json.entries.at(-1)
    expect(undoEntry.undoOf).toEqual({ entryId: r.json.entryId })
    const redo = await core.api('POST', '/api/undo', { entryId: undoEntry.id })
    expect(redo.status).toBe(200)
    expect(redo.json).toEqual({ undone: 2, conflicts: [] })
    expect(await ids(seqId)).toEqual(['z1', 'z2'])
    const h = (await core.api('GET', '/api/history')).json
    expect(h.entries.find((e: any) => e.id === undoEntry.id).undone).toBe(true)
    expect(h.entries.at(-1).description).toBe(`Undo: ${undoEntry.description}`)
  })

  it('GET /api/history?summary=1 leaves out ops, inverse and touched; the full form has them', async () => {
    const { seqId, v1 } = await fresh()
    const r = await core.api('POST', '/api/ops', { actor: human, ops: [clipOp(seqId, v1, 'm1', 0)] })
    const sum = (await core.api('GET', '/api/history?summary=1')).json
    expect(Object.keys(sum).sort()).toEqual(['entries', 'runs'])
    expect(sum.entries.at(-1)).toMatchObject({ id: r.json.entryId, actor: human, undone: false })
    for (const e of sum.entries) {
      expect(e.ops).toBeUndefined()
      expect(e.inverse).toBeUndefined()
      expect(e.touched).toBeUndefined()
    }
    const full = (await core.api('GET', '/api/history')).json
    expect(full.entries.at(-1).ops).toHaveLength(1)
    expect(full.entries.at(-1).inverse.length).toBeGreaterThan(0)
    expect(full.entries.at(-1).touched).toEqual({ m1: 1 })
    expect((await core.api('GET', '/api/history?summary=true')).json.entries.at(-1).ops).toBeUndefined()
    expect((await core.api('GET', '/api/history?summary=maybe')).status).toBe(400)
  })

  it('broadcasts history events with the changed entries and run when undoing and beginning a run', async () => {
    const { seqId, v1 } = await fresh()
    const ws = await core.events()
    try {
      const runId: string = (await core.api('POST', '/api/runs', { actor: agent, description: 'evt' })).json.id
      await ws.waitFor((m) => m.type === 'history' && m.runs?.some((r: any) => r.id === runId))
      const r = await core.api('POST', '/api/ops', { actor: agent, runId, ops: [clipOp(seqId, v1, 'ev1', 0)] })
      await core.api('POST', `/api/runs/${runId}/end`, {})
      await core.api('POST', '/api/undo', { entryId: r.json.entryId, actor: human })
      const ev = await ws.waitFor((m) => m.type === 'history' && m.entries?.some((e: any) => e.id === r.json.entryId && e.undone === true))
      expect(ev.entries.some((e: any) => e.undoOf?.entryId === r.json.entryId)).toBe(true)
      expect(ev.entries.every((e: any) => e.ops === undefined)).toBe(true)
    } finally {
      ws.close()
    }
  })
})
