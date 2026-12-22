// Folders of the media library (bins.ts): what the conformance corpus does not say about them.
import { describe, expect, it } from 'vitest'
import { applyOps, binOf, createProject, editBins, ProjectSchema, type Asset, type Op, type OpState } from '../src/index.js'

const asset = (id: string): Asset => ({ id, path: `${id}.mp4`, kind: 'video', durationFrames: 90, srcFps: 30, width: 16, height: 9, hasAudio: true, vfr: false, proxy: null, meta: {} })
const me = { kind: 'human', id: 'u', name: 'U' } as const
function start(): OpState {
  const { project, sequence } = createProject('T')
  return { project: { ...project, assets: { a: asset('a'), b: asset('b') } }, sequences: new Map([[sequence.id, sequence]]) }
}
const run = (s: OpState, ops: Op[]) => {
  const r = applyOps(s, ops, me, new Map())
  if (!r.ok) throw new Error(r.error.message)
  return r
}

describe('folders', () => {
  it('a file is in one folder at most, and an edit is taken back exactly', () => {
    const one = editBins([], { bins: [{ id: 'y', name: 'Y' }, { id: 'x', name: 'X' }], put: [{ asset: 'b', bin: 'y' }, { asset: 'a', bin: 'y' }] })
    if ('missing' in one) throw new Error(one.missing)
    expect(one.bins).toEqual([{ id: 'x', name: 'X', assets: [] }, { id: 'y', name: 'Y', assets: ['a', 'b'] }])
    const two = editBins(one.bins, { removed: ['x'], put: [{ asset: 'a', bin: null }], bins: [{ id: 'y', name: 'Z' }] })
    if ('missing' in two) throw new Error(two.missing)
    expect(two.bins).toEqual([{ id: 'y', name: 'Z', assets: ['b'] }])
    const back = editBins(two.bins, two.back)
    expect('bins' in back && back.bins).toEqual(one.bins)
    expect(binOf(one.bins, 'a')).toBe('y')
    expect(binOf(undefined, 'a')).toBeNull()
  })

  it('a project without folders has no field for them, before and after', () => {
    const s = start()
    const made = run(s, [{ op: 'editBins', bins: [{ id: 'x', name: 'X' }], put: [{ asset: 'a', bin: 'x' }] }])
    expect(made.state.project.bins).toEqual([{ id: 'x', name: 'X', assets: ['a'] }])
    const gone = run(made.state, [{ op: 'editBins', removed: ['x'] }])
    expect('bins' in gone.state.project).toBe(false)
    expect('bins' in ProjectSchema.parse(s.project)).toBe(false)
  })

  it('a removed file can be put back into its folder before it is there again (undo)', () => {
    const s = run(start(), [{ op: 'editBins', bins: [{ id: 'x', name: 'X' }], put: [{ asset: 'a', bin: 'x' }] }]).state
    const cut = run(s, [{ op: 'editBins', put: [{ asset: 'a', bin: null }] }, { op: 'removeAsset', asset: 'a' }])
    expect(binOf(cut.state.project.bins, 'a')).toBeNull()
    const back = run(cut.state, cut.inverse).state
    expect(back.project.bins).toEqual(s.project.bins)
    expect(back.project.assets.a).toEqual(s.project.assets.a)
  })
})
