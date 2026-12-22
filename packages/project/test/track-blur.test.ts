// Spec 2026-12-12-hide-track-blur-area: setTrack (a track's off switch) and blur items.
import { describe, expect, it } from 'vitest'
import { applyOps, createProject, DEFAULT_TRANSFORM, History, toOtio, type Actor, type Asset, type Locks, type Op, type OpState, type Sequence } from '../src/index.js'
import { resolveTimeline } from '../src/resolve.js'

const human: Actor = { kind: 'human', name: 'josh' }
const agent: Actor = { kind: 'agent', name: 'claude' }
const noLocks: Locks = new Map()
const asset = (id: string): Asset => ({ id, path: `media/${id}.mp4`, kind: 'video', durationFrames: 300, srcFps: 30, width: 1920, height: 1080, hasAudio: true, vfr: false, proxy: null, meta: {} })
const blur = (id: string, start: number, duration: number, over: Record<string, unknown> = {}) => ({
  id, type: 'blur' as const, start, duration, region: { x: 100, y: 50, w: 400, h: 80 }, kind: 'blur' as const, strength: 20, ...over,
})

function setup() {
  const { project, sequence } = createProject('Demo')
  project.assets.a1 = asset('a1')
  const [v1, a1, cc] = sequence.tracks.map((t) => t.id) as [string, string, string]
  let state: OpState = { project, sequences: new Map([[sequence.id, sequence]]) }
  const seq = sequence.id
  const apply = (ops: Op[], actor: Actor = human) => {
    const r = applyOps(state, ops, actor, noLocks)
    if (r.ok) state = r.state
    return r
  }
  apply([
    { op: 'addItem', sequence: seq, track: v1, item: { id: 'c1', type: 'clip', asset: 'a1', start: 0, in: 0, out: 90, volumeDb: 0, transform: DEFAULT_TRANSFORM } },
    { op: 'addItem', sequence: seq, track: cc, item: { id: 't1', type: 'caption', start: 0, duration: 30, text: 'hi', style: 'default' } },
  ])
  return { seq, v1, a1, cc, apply, get state() { return state } }
}
const track = (st: OpState, seq: string, id: string) => (st.sequences.get(seq) as Sequence).tracks.find((t) => t.id === id)!

describe('setTrack', () => {
  it('switches a track off and on; its inverse puts the old value back', () => {
    const s = setup()
    const r = s.apply([{ op: 'setTrack', sequence: s.seq, track: s.cc, patch: { muted: true } }])
    if (!r.ok) throw new Error(r.error.message)
    expect(track(s.state, s.seq, s.cc).muted).toBe(true)
    expect(r.inverse).toEqual([{ op: 'setTrack', sequence: s.seq, track: s.cc, patch: { muted: false } }])
    expect(r.touched).toEqual({})
    expect(r.dirtySequences).toEqual([s.seq])
    s.apply(r.inverse)
    expect(track(s.state, s.seq, s.cc).muted).toBe(false)
  })

  it('refuses an unknown track, a missing patch and a non-boolean', () => {
    const s = setup()
    const err = (op: Op) => {
      const r = s.apply([op])
      return r.ok ? null : r.error.code
    }
    expect(err({ op: 'setTrack', sequence: s.seq, track: 'nope', patch: { muted: true } })).toBe('NotFound')
    expect(err({ op: 'setTrack', sequence: s.seq, track: s.cc } as never)).toBe('Invalid')
    expect(err({ op: 'setTrack', sequence: s.seq, track: s.cc, patch: { muted: 'yes' } } as never)).toBe('Invalid')
    expect(err({ op: 'setTrack', sequence: s.seq, track: s.cc, patch: { kind: 'video' } } as never)).toBe('Invalid')
  })

  it('a hidden track is left out of resolve', () => {
    const s = setup()
    s.apply([{ op: 'setTrack', sequence: s.seq, track: s.cc, patch: { muted: true } }])
    const layers = resolveTimeline(s.state.project, s.state.sequences, s.seq, { start: 0, end: 90 })
    expect(layers.map((l) => l.kind)).toEqual(['video', 'audio'])
  })

  it('undoing an older switch after someone else switched the same track is a conflict track:<id>', () => {
    const s = setup()
    const h = new History()
    const rec = (actor: Actor, muted: boolean) => {
      const ops: Op[] = [{ op: 'setTrack', sequence: s.seq, track: s.cc, patch: { muted } }]
      const r = s.apply(ops, actor)
      if (!r.ok) throw new Error(r.error.message)
      return h.record({ actor, runId: null, description: 'x', ops, inverse: r.inverse, touched: r.touched })
    }
    const first = rec(agent, true)
    rec(human, false)
    const cur = (id: string) => undefined as number | undefined
    const plan = h.undoPlan({ entryId: first.id }, cur, s.state)
    expect(plan.conflicts).toEqual([`track:${s.cc}`])
    expect(plan.ops).toEqual([])
  })
})

describe('blur items', () => {
  it('go on video tracks only', () => {
    const s = setup()
    const add = (track: string) => s.apply([{ op: 'addItem', sequence: s.seq, track, item: blur('b1', 10, 30) }])
    expect(add(s.a1).ok).toBe(false)
    expect(add(s.cc).ok).toBe(false)
    expect(add(s.v1).ok).toBe(false) // overlaps c1 on V1
    const r = s.apply([
      { op: 'addTrack', sequence: s.seq, kind: 'video', name: 'Blur', id: 'tb', index: 1 },
      { op: 'addItem', sequence: s.seq, track: 'tb', item: blur('b1', 10, 30) },
    ])
    expect(r.ok).toBe(true)
  })

  it('check region, kind and strength', () => {
    const s = setup()
    s.apply([{ op: 'addTrack', sequence: s.seq, kind: 'video', name: 'Blur', id: 'tb' }])
    const add = (over: Record<string, unknown>) => s.apply([{ op: 'addItem', sequence: s.seq, track: 'tb', item: blur('b1', 10, 30, over) as never }]).ok
    expect(add({ region: { x: 0, y: 0, w: 0, h: 10 } })).toBe(false)
    expect(add({ kind: 'smear' })).toBe(false)
    expect(add({ strength: 0 })).toBe(false)
    expect(add({ strength: 101 })).toBe(false)
    expect(add({ region: { x: -50, y: 2000, w: 10, h: 10 }, kind: 'pixelate', strength: 100 })).toBe(true)
  })

  it('trim, split and set like a caption', () => {
    const s = setup()
    s.apply([
      { op: 'addTrack', sequence: s.seq, kind: 'video', name: 'Blur', id: 'tb' },
      { op: 'addItem', sequence: s.seq, track: 'tb', item: blur('b1', 10, 60) },
    ])
    expect(s.apply([{ op: 'trimItem', sequence: s.seq, item: 'b1', edge: 'start', to: 20 }]).ok).toBe(true)
    expect(s.apply([{ op: 'splitItem', sequence: s.seq, item: 'b1', at: 40, rightId: 'b2' }]).ok).toBe(true)
    expect(s.apply([{ op: 'setItem', sequence: s.seq, item: 'b2', patch: { region: { x: 1, y: 2, w: 3, h: 4 }, kind: 'pixelate', strength: 8 } }]).ok).toBe(true)
    expect(s.apply([{ op: 'setItem', sequence: s.seq, item: 'b2', patch: { volumeDb: -3 } }]).ok).toBe(false)
    const items = track(s.state, s.seq, 'tb').items
    expect(items).toEqual([
      { ...blur('b1', 20, 20), version: 3 },
      { ...blur('b2', 40, 30, { region: { x: 1, y: 2, w: 3, h: 4 }, kind: 'pixelate', strength: 8 }), version: 2 },
    ])
  })

  it('resolve to a blur layer in the stack', () => {
    const s = setup()
    s.apply([
      { op: 'addTrack', sequence: s.seq, kind: 'video', name: 'Blur', id: 'tb', index: 1 },
      { op: 'addItem', sequence: s.seq, track: 'tb', item: blur('b1', 10, 30, { kind: 'pixelate' }) },
    ])
    const layers = resolveTimeline(s.state.project, s.state.sequences, s.seq, { start: 20, end: 90 })
    expect(layers.map((l) => [l.kind, l.itemId, l.z])).toEqual([['video', 'c1', 0], ['audio', 'c1', 1], ['blur', 'b1', 2], ['caption', 't1', 3]])
    expect(layers[2]).toEqual({ kind: 'blur', z: 2, start: 20, end: 40, itemId: 'b1', source: { region: { x: 100, y: 50, w: 400, h: 80 }, effect: 'pixelate', strength: 20 }, transform: DEFAULT_TRANSFORM, volumeDb: 0 })
  })

  it('are left out of OTIO', () => {
    const s = setup()
    s.apply([
      { op: 'addTrack', sequence: s.seq, kind: 'video', name: 'Blur', id: 'tb' },
      { op: 'addItem', sequence: s.seq, track: 'tb', item: blur('b1', 10, 30) },
    ])
    const otio = JSON.stringify(toOtio(s.state.project, s.state.sequences, s.seq, { projectDir: '', sceneFiles: {} }))
    expect(otio).not.toContain('"b1"')
  })
})
