// The other direction of the Rust golden-folder test (plan 1b, Review Focus 1): crates/ovs-project/tests/
// golden_folder.rs copies the TS-made fixture, undoes its agent run in Rust and saves into target/golden-out/.
// This opens that folder with the TS store. It runs that Rust test itself first (`cargo test -p ovs-project --test
// golden_folder`, fast once compiled), so the folder is always fresh and the case never skips.
import { spawnSync } from 'node:child_process'
import { existsSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { beforeAll, describe, expect, it } from 'vitest'
import type { Item } from '../src/index.js'
import { loadProject } from '../src/store.js'

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..')
const dir = path.join(repo, 'target', 'golden-out')

beforeAll(() => {
  const r = spawnSync('cargo', ['test', '-p', 'ovs-project', '--test', 'all', 'golden_folder::'], { cwd: repo, encoding: 'utf8', windowsHide: true })
  if (r.error) throw new Error(`cargo test -p ovs-project --test all golden_folder::: ${r.error.message}`)
  if (r.status !== 0) throw new Error(`cargo test -p ovs-project --test all golden_folder:: failed (exit ${r.status}):\n${r.stdout}\n${r.stderr}`)
  if (!existsSync(path.join(dir, 'project.json'))) throw new Error(`the Rust golden test left no project.json in ${dir}`)
}, 600_000)

describe('project folder written by the Rust core', () => {
  it('opens with the TS store with the agent run undone and the undo recorded', async () => {
    const { project, sequences, history } = await loadProject(dir)
    expect(project.name).toBe('Golden 골든 프로젝트')
    expect([...sequences.keys()]).toEqual([project.mainSequence, 'q-inner', 'q-mix'])
    expect(project.assets.a2!.missing).toBe(true)
    expect(project.assets.a1!.missing).toBeUndefined()

    const main = sequences.get(project.mainSequence)!
    const find = (id: string) => main.tracks.flatMap((t) => t.items).find((i) => i.id === id) as (Item & { type: 'clip' }) | undefined
    expect(main.tracks[0]!.items).toHaveLength(5000)
    expect(find('c0003')).toMatchObject({ start: 30, out: 10 })
    expect(find('c0002')).toMatchObject({ start: 20, out: 10 })
    expect(find('c0004')).toMatchObject({ volumeDb: 0 })
    expect(find('c4000')).toMatchObject({ volumeDb: -3 })
    expect(find('cap1')).toBeUndefined()
    expect(main.markers.map((m) => m.id)).not.toContain('mk1')
    expect(main.comments.map((c) => [c.id, c.status, c.resolution])).toEqual([
      ['m1', 'sent', null],
      ['m2', 'pending', null],
    ])

    const run = history.runs()[0]!
    expect(run.description).toBe('tighten the intro')
    const entries = history.entries()
    expect(entries.filter((e) => e.runId === run.id).every((e) => e.undone)).toBe(true)
    const last = entries.at(-1)!
    expect(last).toMatchObject({ description: 'Undo: tighten the intro', undoOf: { runId: run.id }, undone: false, runId: null })
    expect(last.touched).toMatchObject({ c0003: expect.any(Number), c0002: expect.any(Number), c0004: expect.any(Number) })

    // The TS core can keep working with it: the run has nothing left to undo, and the Rust-written undo entry can
    // itself be undone (redo) without conflicts.
    const versions = new Map<string, number>()
    for (const s of sequences.values()) for (const t of s.tracks) for (const it of t.items) versions.set(it.id, it.version)
    const state = { project, sequences }
    expect(history.undoPlan({ runId: run.id }, (id) => versions.get(id), state)).toEqual({ ops: [], conflicts: [] })
    const redo = history.undoPlan({ entryId: last.id }, (id) => versions.get(id), state)
    expect(redo.conflicts).toEqual([])
    expect(redo.ops.length).toBeGreaterThan(0)
  })
})
