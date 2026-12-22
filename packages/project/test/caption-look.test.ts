import { describe, expect, it } from 'vitest'
import { applyOps, createProject, lookOf, schemaVersion, type CaptionLook, type Op, type OpState as State } from '../src/index.js'
import { resolveTimeline } from '../src/resolve.js'

const me = { kind: 'human', name: 'josh' } as const

function start(): { state: State; seq: string; cc: string } {
  const { project, sequence } = createProject('looks')
  return { state: { project, sequences: new Map([[sequence.id, sequence]]) }, seq: sequence.id, cc: sequence.tracks.find((t) => t.kind === 'caption')!.id }
}
function run(state: State, ops: Op[]) {
  const r = applyOps(state, ops, me, new Map())
  if (!r.ok) throw new Error(r.error.message)
  return r
}
const line = (seq: string, track: string, id: string, at: number, look?: CaptionLook): Op =>
  ({ op: 'addItem', sequence: seq, track, item: { type: 'caption', id, start: at, duration: 30, text: id, style: 'default', ...(look ? { look } : {}) } })

describe('a caption look', () => {
  it('is absent on what has none, and the layer says nothing of it', () => {
    const { state, seq, cc } = start()
    const r = run(state, [line(seq, cc, 'one', 0)])
    const layers = resolveTimeline(r.state.project, r.state.sequences, seq, { start: 0, end: 30 })
    expect(layers.map((l) => l.source)).toEqual([{ text: 'one', style: 'default' }])
    expect(schemaVersion(r.state.sequences.values())).toBe(1)
  })

  it('of the track is every line of it, and a line has its own over it', () => {
    const { state, seq, cc } = start()
    const r = run(state, [
      line(seq, cc, 'one', 0),
      line(seq, cc, 'two', 30, { color: '#ffcc00', place: 'top' }),
      { op: 'setTrack', sequence: seq, track: cc, patch: { look: { color: '#ffffff', size: 64 } } },
    ])
    const looks = resolveTimeline(r.state.project, r.state.sequences, seq, { start: 0, end: 60 }).map((l) => ('look' in l.source ? l.source.look : null))
    expect(looks).toEqual([{ color: '#ffffff', size: 64 }, { color: '#ffcc00', size: 64, place: 'top' }])
    expect(schemaVersion(r.state.sequences.values())).toBe(3)
  })

  it('that is empty still counts: it is the styled default', () => {
    expect(lookOf({ look: {} }, {})).toEqual({})
    expect(lookOf({}, { look: {} })).toEqual({})
    expect(lookOf({}, {})).toBeUndefined()
  })

  it('is replaced whole, null takes it off, and undo puts back what was', () => {
    const { state, seq, cc } = start()
    const a = run(state, [line(seq, cc, 'one', 0, { size: 40 }), { op: 'setTrack', sequence: seq, track: cc, patch: { look: { weight: 400 } } }])
    const b = run(a.state, [
      { op: 'setItem', sequence: seq, item: 'one', patch: { look: null } },
      { op: 'setTrack', sequence: seq, track: cc, patch: { look: null } },
    ])
    const track = b.state.sequences.get(seq)!.tracks.find((t) => t.id === cc)!
    expect('look' in track).toBe(false)
    expect('look' in track.items[0]!).toBe(false)
    const back = run(b.state, b.inverse)
    const was = a.state.sequences.get(seq)!.tracks.find((t) => t.id === cc)!
    const now = back.state.sequences.get(seq)!.tracks.find((t) => t.id === cc)!
    expect(now.look).toEqual(was.look)
    expect((now.items[0] as { look?: CaptionLook }).look).toEqual({ size: 40 })
  })

  it('comes back with a removed track', () => {
    const { state, seq, cc } = start()
    const a = run(state, [{ op: 'setTrack', sequence: seq, track: cc, patch: { look: { size: 70 } } }])
    const b = run(a.state, [{ op: 'removeTrack', sequence: seq, track: cc }])
    expect(run(b.state, b.inverse).state.sequences.get(seq)!.tracks.find((t) => t.id === cc)!.look).toEqual({ size: 70 })
  })

  it('goes with both halves of a line cut in two', () => {
    const { state, seq, cc } = start()
    const r = run(state, [line(seq, cc, 'one', 0, { size: 40 }), { op: 'splitItem', sequence: seq, item: 'one', at: 10, rightId: 'half' }])
    const items = r.state.sequences.get(seq)!.tracks.find((t) => t.id === cc)!.items as Array<{ look?: CaptionLook }>
    expect(items.map((i) => i.look)).toEqual([{ size: 40 }, { size: 40 }])
  })

  it('is refused with a value it cannot have, and on what is no caption', () => {
    const { state, seq, cc } = start()
    const a = run(state, [line(seq, cc, 'one', 0)])
    const video = a.state.sequences.get(seq)!.tracks.find((t) => t.kind === 'video')!.id
    const set = (look: unknown, track = cc) => applyOps(a.state, [{ op: 'setTrack', sequence: seq, track, patch: { look: look as CaptionLook } }], me, new Map()).ok
    for (const bad of [{ size: 4 }, { size: 900 }, { color: 'red' }, { place: 'left' }, { width: 0 }, { backgroundOpacity: 101 }, { font: 'a;b' }, { font: '' }, { size: 40.5 }]) expect(set(bad), JSON.stringify(bad)).toBe(false)
    expect(set({ size: 40 })).toBe(true)
    expect(set({ size: 40 }, video)).toBe(false)
  })
})
