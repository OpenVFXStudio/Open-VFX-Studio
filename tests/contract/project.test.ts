import { existsSync, readFileSync } from 'node:fs'
import path from 'node:path'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import { addFakeAsset, agent, cleanupTmp, clipOp, createProject, fakeAsset, human, itemsOf, startBinaryCore, tmpDir, until, type BinaryCore } from './harness.js'

let core: BinaryCore
const BAD_ID = '..\\..\\x'

beforeAll(async () => {
  core = await startBinaryCore()
})
afterAll(async () => {
  await core.stop()
  cleanupTmp()
})

/** A fresh project with the placeholder asset `av` and one video track. */
async function fresh() {
  const p = await createProject(core)
  await addFakeAsset(core)
  return p
}

describe('project: create, open, read', () => {
  it('creates a project in a folder with spaces and Korean characters, then reopens it', async () => {
    const dir = path.join(await tmpDir(), '내 영상 프로젝트')
    const c = await core.api('POST', '/api/project/create', { dir, name: 'Demo', fps: 24, width: 1280, height: 720 })
    expect(c.status).toBe(200)
    expect(c.json.dir).toBe(dir)
    expect(c.json.project).toMatchObject({ name: 'Demo', fps: 24, width: 1280, height: 720 })
    expect(existsSync(path.join(dir, 'project.json'))).toBe(true)
    expect(existsSync(path.join(dir, 'scenes'))).toBe(true)

    const dup = await core.api('POST', '/api/project/create', { dir, name: 'Again' })
    expect(dup.status).toBe(409)
    expect(dup.json.error.code).toBe('Exists')

    await createProject(core) // opens another project in between
    const open = await core.api('POST', '/api/project/open', { dir })
    expect(open.status).toBe(200)
    expect(open.json.project.name).toBe('Demo')
    expect(open.json.dir).toBe(dir)
    expect((await core.api('GET', '/api/project')).json.project.name).toBe('Demo')

    const missing = await core.api('POST', '/api/project/open', { dir: `${dir}-missing` })
    expect(missing.status).toBe(404)
    expect(missing.json.error.code).toBe('NotFound')
    expect((await core.api('POST', '/api/project/open', {})).status).toBe(400)
  })

  it('GET /api/project, /api/sequence/:id and /api/item/:id return the documented shapes', async () => {
    const { seqId, v1, project } = await fresh()
    expect(project).toMatchObject({ schema: 1, fps: 30, width: 1920, height: 1080, sampleRate: 48000, mainSequence: seqId })
    const p = await core.api('GET', '/api/project')
    expect(p.json).toMatchObject({ rev: expect.any(Number), project: { mainSequence: seqId, sequenceIds: [seqId], assets: { av: { id: 'av' } } } })

    const seq = await core.api('GET', `/api/sequence/${seqId}`)
    expect(seq.status).toBe(200)
    expect(seq.json.id).toBe(seqId)
    expect(seq.json.tracks.map((t: any) => t.kind).sort()).toEqual(['audio', 'caption', 'video'])
    expect(seq.json.rev).toBe(p.json.rev)

    await core.api('POST', '/api/ops', { actor: human, ops: [clipOp(seqId, v1, 'c1', 0), clipOp(seqId, v1, 'c2', 100)] })
    const it = await core.api('GET', '/api/item/c2')
    expect(it.status).toBe(200)
    expect(it.json).toMatchObject({ item: { id: 'c2', start: 100, version: 1, type: 'clip' }, track: { id: v1, kind: 'video' }, sequence: seqId })
    expect((await core.api('GET', `/api/item/c2?sequence=${seqId}`)).json.item.id).toBe('c2')
    expect(itemsOf((await core.api('GET', `/api/sequence/${seqId}?start=90&end=200`)).json).map((i) => i.id)).toEqual(['c2'])

    const noItem = await core.api('GET', '/api/item/zzz')
    expect(noItem.status).toBe(404)
    expect(noItem.json.error.code).toBe('NotFound')
    expect((await core.api('GET', '/api/sequence/zzz')).status).toBe(404)
  })

  it('answers a request that needs a project with 400 NoProject before any is open', async () => {
    const empty = await startBinaryCore()
    try {
      const r = await empty.api('GET', '/api/project')
      expect(r.status).toBe(400)
      expect(r.json.error.code).toBe('NoProject')
      expect((await empty.api('GET', '/api/health')).json).toMatchObject({ ok: true, project: null })
    } finally {
      await empty.stop()
    }
  })

  it('starts with --project and reports it on /api/health', async () => {
    const { dir } = await fresh()
    const withProject = await startBinaryCore({ projectDir: dir })
    try {
      expect((await withProject.api('GET', '/api/health')).json.project).toBe(dir)
      expect((await withProject.api('GET', '/api/project')).json.project.name).toBe('Contract')
    } finally {
      await withProject.stop()
    }
  })
})

describe('project: ops, conflicts, locks, events', () => {
  it('applies a batch atomically: touched versions, entryId, and rev +1 per batch', async () => {
    const { seqId, v1 } = await fresh()
    const rev0 = (await core.api('GET', '/api/project')).json.rev
    const a = await core.api('POST', '/api/ops', { actor: human, ops: [clipOp(seqId, v1, 'c1', 0), clipOp(seqId, v1, 'c2', 100)] })
    expect(a.status).toBe(200)
    expect(a.json.touched).toEqual({ c1: 1, c2: 1 })
    expect(a.json.entryId).toEqual(expect.any(String))
    expect(a.json.rev).toBe(rev0 + 1)
    // A failing op rejects the whole batch: nothing from it lands, rev does not move.
    const bad = await core.api('POST', '/api/ops', { actor: human, ops: [clipOp(seqId, v1, 'c3', 200), { op: 'moveItem', sequence: seqId, item: 'ghost', start: 1 }] })
    expect(bad.status).toBe(409) // op-level failures (OpError) are 409 with the op's code
    expect(bad.json.error.code).toBe('NotFound')
    expect(itemsOf((await core.api('GET', `/api/sequence/${seqId}`)).json).map((i) => i.id)).toEqual(['c1', 'c2'])
    expect((await core.api('GET', '/api/project')).json.rev).toBe(a.json.rev)
    const b = await core.api('POST', '/api/ops', { actor: human, ops: [{ op: 'moveItem', sequence: seqId, item: 'c1', start: 50 }] })
    expect(b.json.rev).toBe(a.json.rev + 1)
    expect(b.json.touched).toEqual({ c1: 2 })
  })

  it('rejects a stale `expect` with 409 StaleVersion carrying the item, and leaves the first edit', async () => {
    const { seqId, v1 } = await fresh()
    await core.api('POST', '/api/ops', { actor: human, ops: [clipOp(seqId, v1, 'c1', 0)] })
    const move = await core.api('POST', '/api/ops', { actor: human, ops: [{ op: 'moveItem', sequence: seqId, item: 'c1', start: 60, expect: 1 }] })
    expect(move.status).toBe(200)
    const stale = await core.api('POST', '/api/ops', { actor: agent, ops: [{ op: 'moveItem', sequence: seqId, item: 'c1', start: 300, expect: 1 }] })
    expect(stale.status).toBe(409)
    expect(stale.json.error.code).toBe('StaleVersion')
    expect(stale.json.error.item).toBe('c1')
    expect(typeof stale.json.error.message).toBe('string')
    const item = itemsOf((await core.api('GET', `/api/sequence/${seqId}`)).json).find((i) => i.id === 'c1')
    expect(item).toMatchObject({ start: 60, version: 2 })
  })

  it('rejects internal ops and the internal index field with 400 Invalid, and a bad actor', async () => {
    const { seqId, v1 } = await fresh()
    const bad = [
      { op: 'restoreItems', items: [] },
      { op: 'moveTrack', sequence: seqId, track: v1, index: 0, after: 'x' },
      { op: 'removeAsset', asset: 'av' },
      { op: 'addTrack', sequence: seqId, kind: 'video', name: 'V2', index: 0 },
    ]
    for (const op of bad) {
      const r = await core.api('POST', '/api/ops', { actor: human, ops: [op] })
      expect(r.status, JSON.stringify(op)).toBe(400)
      expect(r.json.error.code).toBe('Invalid')
    }
    expect((await core.api('POST', '/api/ops', { actor: { kind: 'robot', name: 'x' }, ops: [] })).status).toBe(400)
    expect((await core.api('POST', '/api/ops', { actor: human, ops: 'nope' })).status).toBe(400)
  })

  it('rejects an id such as ..\\..\\x with Invalid (op-level, so 409) and applies nothing', async () => {
    const { seqId, v1 } = await fresh()
    for (const op of [
      clipOp(seqId, v1, BAD_ID, 0),
      { op: 'addTrack', sequence: seqId, kind: 'video', name: 'x', id: BAD_ID },
      { op: 'addAsset', asset: fakeAsset(BAD_ID) },
    ]) {
      const r = await core.api('POST', '/api/ops', { actor: human, ops: [op] })
      expect(r.status, JSON.stringify(op)).toBe(409)
      expect(r.json.error.code).toBe('Invalid')
      expect(r.json.error.message).toMatch(/ids must be 1-64 characters/)
    }
    expect(itemsOf((await core.api('GET', `/api/sequence/${seqId}`)).json)).toEqual([])
  })

  it('rejects an edit by an agent on an item the human holds locked, until the lock is released', async () => {
    const { seqId, v1 } = await fresh()
    await core.api('POST', '/api/ops', { actor: agent, ops: [clipOp(seqId, v1, 'l1', 0)] })
    const lock = await core.api('POST', '/api/locks', { item: 'l1', actor: human })
    expect(lock.status).toBe(200)
    expect(lock.json).toMatchObject({ item: 'l1', actor: human, expiresAt: expect.any(Number) })
    expect((await core.api('GET', '/api/locks')).json.locks.map((l: any) => l.item)).toEqual(['l1'])
    const other = await core.api('POST', '/api/locks', { item: 'l1', actor: agent })
    expect(other.status).toBe(409)
    expect(other.json.error.code).toBe('Locked')
    const moved = await core.api('POST', '/api/ops', { actor: agent, ops: [{ op: 'moveItem', sequence: seqId, item: 'l1', start: 90 }] })
    expect(moved.status).toBe(409)
    expect(moved.json.error.code).toBe('Locked')
    expect(moved.json.error.item).toBe('l1')
    // The holder itself can still edit; an agent cannot unlock it.
    expect((await core.api('POST', '/api/ops', { actor: human, ops: [{ op: 'moveItem', sequence: seqId, item: 'l1', start: 10 }] })).status).toBe(200)
    expect((await core.api('DELETE', '/api/locks/l1', { actor: agent })).status).toBe(409)
    expect((await core.api('DELETE', '/api/locks/l1', { actor: human })).status).toBe(200)
    expect((await core.api('POST', '/api/ops', { actor: agent, ops: [{ op: 'moveItem', sequence: seqId, item: 'l1', start: 90 }] })).status).toBe(200)
  })

  it('broadcasts an `ops` event over WS with actor, ops, touched and rev, echoing clientBatchId', async () => {
    const { seqId, v1 } = await fresh()
    const ws = await core.events()
    try {
      const r = await core.api('POST', '/api/ops', { actor: human, clientBatchId: 'b-1', ops: [clipOp(seqId, v1, 'e1', 0)] })
      expect(r.status).toBe(200)
      expect(r.json.clientBatchId).toBe('b-1')
      const ev = await ws.waitFor((m) => m.type === 'ops' && m.clientBatchId === 'b-1')
      expect(ev).toMatchObject({ type: 'ops', actor: human, touched: { e1: 1 }, rev: r.json.rev })
      expect(ev.ops[0].op).toBe('addItem')
      // A batch without a client id carries none; an over-long one is refused.
      const plain = await core.api('POST', '/api/ops', { actor: agent, ops: [clipOp(seqId, v1, 'e2', 100)] })
      const ev2 = await ws.waitFor((m) => m.type === 'ops' && m.touched?.e2 === 1)
      expect(ev2.clientBatchId).toBeUndefined()
      expect(ev2.rev).toBe(plain.json.rev)
      expect(plain.json.rev).toBe(r.json.rev + 1)
      expect((await core.api('POST', '/api/ops', { actor: human, clientBatchId: 'x'.repeat(65), ops: [] })).status).toBe(400)
    } finally {
      ws.close()
    }
  })

  it('broadcasts a history event with the entry summary (no ops) for each applied batch', async () => {
    const { seqId, v1 } = await fresh()
    const ws = await core.events()
    try {
      const r = await core.api('POST', '/api/ops', { actor: human, ops: [clipOp(seqId, v1, 'h1', 0)] })
      const ev = await ws.waitFor((m) => m.type === 'history' && m.entries?.some((e: any) => e.id === r.json.entryId))
      expect(ev.entries[0]).toMatchObject({ id: r.json.entryId, actor: human, undone: false })
      expect(ev.entries[0].ops).toBeUndefined()
    } finally {
      ws.close()
    }
  })

  it('returns only items intersecting the range, quickly, on a 5,000-item track', async () => {
    const { seqId, v1 } = await fresh()
    const ops = Array.from({ length: 5000 }, (_, i) => clipOp(seqId, v1, `b${i}`, i * 40, 30))
    const add = await core.api('POST', '/api/ops', { actor: human, ops })
    expect(add.status).toBe(200)
    const query = () => core.api('GET', `/api/sequence/${seqId}?start=2000&end=2100`)
    await query() // warm-up: the first request after a 5,000-op batch may still share the core with the debounced save
    // Best of three, against a generous bound: catches a full-sequence response (MBs of JSON), not a busy machine.
    const times: number[] = []
    let r!: Awaited<ReturnType<typeof query>>
    for (let i = 0; i < 3; i++) {
      const t0 = performance.now()
      r = await query()
      times.push(performance.now() - t0)
    }
    expect(Math.min(...times)).toBeLessThan(1000)
    expect(itemsOf(r.json).map((i) => i.id)).toEqual(['b50', 'b51', 'b52'])
  })

  it('saves to disk (debounced) in the project folder format', async () => {
    const { dir, seqId, v1 } = await fresh()
    await core.api('POST', '/api/ops', { actor: human, ops: [clipOp(seqId, v1, 's1', 0)] })
    const seqFile = path.join(dir, 'sequences', `${seqId}.json`)
    // The files of one save are written one after the other: the last of them ends it.
    const says = (file: string, text: string) => existsSync(file) && readFileSync(file, 'utf8').includes(text)
    const [project, log] = [path.join(dir, 'project.json'), path.join(dir, 'history', 'history.jsonl')]
    await until('the project\'s files to hold the clip', () => says(seqFile, '"s1"') && says(project, '"av"') && says(log, '"s1"'), 10_000)
    const hist = readFileSync(log, 'utf8').trim().split('\n').map((l) => JSON.parse(l))
    expect(hist.length).toBeGreaterThanOrEqual(2)
    expect(JSON.stringify(hist.at(-1))).toContain('"s1"')
    expect(JSON.parse(readFileSync(project, 'utf8')).assets.av.id).toBe('av')
  })

  it('writes scene files only under scenes/', async () => {
    const { dir } = await fresh()
    const ok = await core.api('POST', '/api/scenes', { path: 'scenes/title.tsx', source: 'export default () => null' })
    expect(ok.status).toBe(200)
    expect(ok.json.path).toBe('scenes/title.tsx')
    expect(readFileSync(path.join(dir, 'scenes', 'title.tsx'), 'utf8')).toBe('export default () => null')
    for (const bad of ['../x.tsx', 'scenes/../../x.tsx', '/etc/x.tsx', 'C:/x.tsx', 'x.tsx', 'scenes']) {
      const r = await core.api('POST', '/api/scenes', { path: bad, source: 'x' })
      expect(r.status, bad).toBe(400)
      expect(r.json.error.code).toBe('Invalid')
    }
  })
})
