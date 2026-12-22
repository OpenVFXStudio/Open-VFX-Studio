import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { mkdtemp, rm, stat, readFile, writeFile, readdir } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { applyOps, DEFAULT_TRANSFORM, History, type Asset } from '../src/index.js'
import { appendHistory, initProjectDir, loadProject, saveHistory, saveProject, __testHooks } from '../src/store.js'

let root: string
let dir: string
beforeEach(async () => {
  root = await mkdtemp(path.join(tmpdir(), 'ovs-store-'))
  dir = path.join(root, '테스트 폴더 (1)')
})
afterEach(async () => {
  __testHooks.beforeRename = undefined
  await rm(root, { recursive: true, force: true })
})

const actor = { kind: 'human' as const, name: 'josh' }
const asset = (id: string, p: string): Asset => ({
  id, path: p, kind: 'video', durationFrames: 90, srcFps: 30, width: 1280, height: 720,
  hasAudio: true, vfr: false, proxy: null, meta: {},
})

describe('project store', () => {
  it('creates the folder layout', async () => {
    await initProjectDir(dir, 'Demo')
    const names = await readdir(dir)
    for (const n of ['project.json', 'sequences', 'assets', 'scenes', 'history', 'cache']) expect(names).toContain(n)
  })

  it('round-trips init -> load -> op -> save dirty -> load', async () => {
    await initProjectDir(dir, 'Demo')
    const loaded = await loadProject(dir)
    expect(loaded.project.name).toBe('Demo')
    expect(loaded.sequences.size).toBe(1)
    const seqId = loaded.project.mainSequence
    const track = loaded.sequences.get(seqId)!.tracks[0]!
    const r = applyOps(
      { project: loaded.project, sequences: loaded.sequences },
      [
        { op: 'addAsset', asset: asset('a1', 'assets/a1.mp4') },
        { op: 'addItem', sequence: seqId, track: track.id, item: { type: 'clip', asset: 'a1', start: 0, in: 0, out: 30, volumeDb: 0, transform: DEFAULT_TRANSFORM } },
      ] as never,
      actor,
      new Map(),
    )
    if (!r.ok) throw new Error(r.error.message)
    await saveProject(dir, r.state, r.dirtySequences)
    const again = await loadProject(dir)
    expect(again.project).toEqual({ ...r.state.project, assets: { a1: { ...r.state.project.assets.a1!, missing: true } } })
    expect(again.sequences.get(seqId)).toEqual(r.state.sequences.get(seqId))
  })

  it('writes schema 2 only while a stage 1 field is used; a project without one stays byte-identical', async () => {
    await initProjectDir(dir, 'Demo')
    const file = path.join(dir, 'project.json')
    const made = await readFile(file, 'utf8')
    const st = await loadProject(dir)
    const seqId = st.project.mainSequence
    const sequences = new Map(st.sequences)
    const project = { ...st.project, assets: {} }
    await saveProject(dir, { project, sequences }, [seqId])
    expect(await readFile(file, 'utf8')).toBe(made)
    const seq = structuredClone(sequences.get(seqId)!)
    const clip = { type: 'clip' as const, id: 'c1', start: 0, version: 1, asset: 'a1', in: 0, out: 30, volumeDb: 0, transform: { ...DEFAULT_TRANSFORM, flipX: true } }
    seq.tracks[0]!.items.push(clip)
    sequences.set(seqId, seq)
    await saveProject(dir, { project, sequences }, [seqId])
    expect(JSON.parse(await readFile(file, 'utf8')).schema).toBe(2)
    expect((await loadProject(dir)).project.schema).toBe(2)
    // The field taken away again: back to 1, as made.
    seq.tracks[0]!.items = []
    await saveProject(dir, { project: { ...project, schema: 2 }, sequences }, [seqId])
    expect(await readFile(file, 'utf8')).toBe(made)
    // A folder in the media library is of the pro editor: 3.
    await saveProject(dir, { project: { ...project, bins: [{ id: 'x', name: 'X', assets: [] }] }, sequences }, [])
    expect(JSON.parse(await readFile(file, 'utf8')).schema).toBe(3)
    // So is an export loudness of the project's own.
    for (const settings of [{ loudnessLufs: -23 }, { loudnessLufs: -14, asMixed: true as const }]) {
      await saveProject(dir, { project: { ...project, settings }, sequences }, [])
      expect(JSON.parse(await readFile(file, 'utf8')).schema).toBe(3)
    }
  })

  it('saves only dirty sequence files', async () => {
    await initProjectDir(dir, 'Demo')
    const st = await loadProject(dir)
    const seqId = st.project.mainSequence
    const other = { ...structuredClone(st.sequences.get(seqId)!), id: 'q_other', name: 'Other' }
    const sequences = new Map(st.sequences).set('q_other', other)
    const project = { ...st.project, sequenceIds: [...st.project.sequenceIds, 'q_other'] }
    await saveProject(dir, { project, sequences }, [seqId, 'q_other'])
    const mt = async (id: string) => (await stat(path.join(dir, 'sequences', `${id}.json`))).mtimeMs
    const before = await mt('q_other')
    await new Promise((r) => setTimeout(r, 30))
    sequences.get(seqId)!.name = 'Renamed'
    await saveProject(dir, { project, sequences }, [seqId])
    expect(await mt('q_other')).toBe(before)
    expect((await loadProject(dir)).sequences.get(seqId)!.name).toBe('Renamed')
  })

  it('deletes the file of a dirty sequence that no longer exists', async () => {
    await initProjectDir(dir, 'Demo')
    const st = await loadProject(dir)
    const extra = { ...structuredClone(st.sequences.get(st.project.mainSequence)!), id: 'q_extra' }
    const withExtra = { project: { ...st.project, sequenceIds: [...st.project.sequenceIds, 'q_extra'] }, sequences: new Map(st.sequences).set('q_extra', extra) }
    await saveProject(dir, withExtra, ['q_extra'])
    expect(await readdir(path.join(dir, 'sequences'))).toContain('q_extra.json')
    await saveProject(dir, st, ['q_extra'])
    expect(await readdir(path.join(dir, 'sequences'))).not.toContain('q_extra.json')
  })

  it('removing a sequence: a crash before project.json is renamed leaves the project loadable', async () => {
    await initProjectDir(dir, 'Demo')
    const st = await loadProject(dir)
    const extra = { ...structuredClone(st.sequences.get(st.project.mainSequence)!), id: 'q_extra' }
    const withExtra = { project: { ...st.project, sequenceIds: [...st.project.sequenceIds, 'q_extra'] }, sequences: new Map(st.sequences).set('q_extra', extra) }
    await saveProject(dir, withExtra, ['q_extra'])
    __testHooks.beforeRename = (target) => {
      if (target.endsWith('project.json')) throw new Error('crash')
    }
    await expect(saveProject(dir, st, ['q_extra'])).rejects.toThrow('crash')
    __testHooks.beforeRename = undefined
    const again = await loadProject(dir)
    expect(again.project.sequenceIds).toContain('q_extra')
    expect(again.sequences.has('q_extra')).toBe(true)
  })

  it('keeps the old project.json readable when a save crashes before rename', async () => {
    await initProjectDir(dir, 'Demo')
    const st = await loadProject(dir)
    __testHooks.beforeRename = () => {
      throw new Error('crash')
    }
    await expect(saveProject(dir, { ...st, project: { ...st.project, name: 'New' } }, [])).rejects.toThrow('crash')
    __testHooks.beforeRename = undefined
    expect((await loadProject(dir)).project.name).toBe('Demo')
  })

  it('marks assets whose file is gone as missing', async () => {
    await initProjectDir(dir, 'Demo')
    await writeFile(path.join(dir, 'assets', 'here.mp4'), 'x')
    const st = await loadProject(dir)
    const r = applyOps(st, [
      { op: 'addAsset', asset: asset('a1', 'assets/here.mp4') },
      { op: 'addAsset', asset: asset('a2', 'assets/gone.mp4') },
    ] as never, actor, new Map())
    if (!r.ok) throw new Error(r.error.message)
    await saveProject(dir, r.state, [])
    const again = await loadProject(dir)
    expect(again.project.assets.a1!.missing).toBeFalsy()
    expect(again.project.assets.a2!.missing).toBe(true)
  })

  it('saves and loads history', async () => {
    await initProjectDir(dir, 'Demo')
    const h = new History()
    const run = h.beginRun(actor, 'test')
    h.endRun(run.id)
    await saveHistory(dir, h)
    const again = await loadProject(dir)
    expect(again.history.runs()).toEqual(h.runs())
    const lines = (await readFile(path.join(dir, 'history', 'history.jsonl'), 'utf8')).trim().split('\n')
    expect(lines.map((l) => JSON.parse(l).t)).toEqual(['run'])
  })

  it('I6: appends history changes without rewriting earlier lines; reloads them', async () => {
    await initProjectDir(dir, 'Demo')
    const file = path.join(dir, 'history', 'history.jsonl')
    const h = new History()
    const run = h.beginRun(actor, 'one')
    h.record({ actor, runId: run.id, description: 'a', ops: [], inverse: [], touched: { x: 1 } })
    await appendHistory(dir, h.drain())
    const first = await readFile(file, 'utf8')
    const e2 = h.record({ actor, runId: null, description: 'b', ops: [], inverse: [], touched: {} })
    h.endRun(run.id)
    h.markUndone({ entryId: e2.id })
    await appendHistory(dir, h.drain())
    const second = await readFile(file, 'utf8')
    expect(second.startsWith(first)).toBe(true)
    expect(second.slice(first.length).trim().split('\n').map((l) => JSON.parse(l).t)).toEqual(['entry', 'run', 'undone'])
    const again = (await loadProject(dir)).history
    expect(again.toJSON()).toStrictEqual(h.toJSON())
    expect(again.runs()[0]!.endedAt).not.toBeNull()
  })

  it('I6: drops a torn last line (crash mid-append) and repairs the file', async () => {
    await initProjectDir(dir, 'Demo')
    const h = new History()
    h.record({ actor, runId: null, description: 'kept', ops: [], inverse: [], touched: {} })
    await appendHistory(dir, h.drain())
    const file = path.join(dir, 'history', 'history.jsonl')
    await writeFile(file, (await readFile(file, 'utf8')) + '{"t":"entry","entry":{"id":"h', { flag: 'w' })
    const again = (await loadProject(dir)).history
    expect(again.summaries().map((e) => e.description)).toEqual(['kept'])
    expect((await readFile(file, 'utf8')).endsWith('\n')).toBe(true)
  })

  it('I6: migrates a legacy history.json to history.jsonl', async () => {
    await initProjectDir(dir, 'Demo')
    const h = new History()
    h.beginRun(actor, 'old')
    h.record({ actor, runId: null, description: 'legacy', ops: [], inverse: [], touched: {} })
    await writeFile(path.join(dir, 'history', 'history.json'), JSON.stringify(h.toJSON()))
    const again = (await loadProject(dir)).history
    expect(again.toJSON()).toStrictEqual(h.toJSON())
    const names = await readdir(path.join(dir, 'history'))
    expect(names).toContain('history.jsonl')
    expect(names).not.toContain('history.json')
    expect((await loadProject(dir)).history.toJSON()).toStrictEqual(h.toJSON())
  })
})
