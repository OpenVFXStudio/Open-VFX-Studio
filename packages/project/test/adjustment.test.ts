// Adjustment clips in the model: where they may go, what a trim or a split does to their keys, the layer they make and
// the project version that holds them.
import { describe, expect, it } from 'vitest'
import { applyOps, createProject, ItemSchema, schemaVersion, type AdjustmentItem, type Op, type OpState } from '../src/index.js'
import { itemKeyFrame, itemTimelineFrame, resolveTimeline } from '../src/resolve.js'
import { layerValuesAt } from '../src/values.js'

const grade: Partial<AdjustmentItem> = { color: { exposure: { keys: [{ f: 10, v: 0 }, { f: 30, v: 1 }] } } }
const item = (o: Partial<AdjustmentItem> = {}): AdjustmentItem => ({ id: 'a', type: 'adjustment', start: 100, version: 1, duration: 60, ...o })
function state(o: Partial<AdjustmentItem> = {}): { s: OpState; seq: string; tracks: string[] } {
  const p = createProject('T')
  const seq = { ...p.sequence, tracks: p.sequence.tracks.map((t, i) => (i === 0 ? { ...t, items: [item(o)] } : t)) }
  return { s: { project: p.project, sequences: new Map([[seq.id, seq]]) } as OpState, seq: seq.id, tracks: seq.tracks.map((t) => t.id) }
}
const run = (s: OpState, ops: Op[]) => applyOps(s, ops, { kind: 'human', name: 'tester' }, new Map())
const items = (s: OpState, seq: string) => s.sequences.get(seq)!.tracks.flatMap((t) => t.items) as AdjustmentItem[]
/** The item's exposure on each timeline frame, as the picture beneath gets it. */
const exposure = (s: OpState, seq: string, t: number) => {
  const l = resolveTimeline(s.project, s.sequences, seq, { start: 0, end: 1000 }).find((x) => x.start <= t && t < x.end)
  return l ? layerValuesAt(l, t).exposure : null
}

describe('an adjustment clip', () => {
  it('is an item of a video track', () => {
    expect(ItemSchema.parse(item(grade))).toEqual(item(grade))
    const { s, seq, tracks } = state()
    expect(run(s, [{ op: 'addItem', sequence: seq, track: tracks[0]!, item: { ...item(), id: 'b', start: 300 } } as Op]).ok).toBe(true)
    expect(run(s, [{ op: 'addItem', sequence: seq, track: tracks[1]!, item: { ...item(), id: 'b' } } as Op]).ok).toBe(false)
  })
  it('takes a colour and built-in effects, never a page', () => {
    const { s, seq } = state()
    expect(run(s, [{ op: 'setItem', sequence: seq, item: 'a', patch: { color: { contrast: 0.2 } } } as Op]).ok).toBe(true)
    const page = { id: 'fx1', effect: 'effects/x.html', on: true, settings: {} }
    expect(run(s, [{ op: 'setItem', sequence: seq, item: 'a', patch: { effects: [page] } } as Op]).ok).toBe(false)
    expect(run(s, [{ op: 'setItem', sequence: seq, item: 'a', patch: { transform: { x: 1 } } } as Op]).ok).toBe(false)
  })
  it('keeps its keys where they were when its start is trimmed, both ways, and when it is split', () => {
    const { s, seq } = state(grade)
    const before = [115, 120, 125].map((t) => exposure(s, seq, t))
    expect(before).toEqual([0.25, 0.5, 0.75])
    for (const ops of [
      [{ op: 'trimItem', sequence: seq, item: 'a', edge: 'start', to: 112 }],
      [{ op: 'trimItem', sequence: seq, item: 'a', edge: 'start', to: 80 }],
      [{ op: 'splitItem', sequence: seq, item: 'a', at: 118, rightId: 'b' }],
    ] as Op[][]) {
      const r = run(s, ops)
      if (!r.ok) throw new Error(r.error.message)
      expect([115, 120, 125].map((t) => exposure(r.state, seq, t))).toEqual(before)
      for (const i of items(r.state, seq)) expect(itemTimelineFrame(i, itemKeyFrame(i, 5))).toBe(i.start + 5)
    }
  })
  it('makes one layer over its time, or none when it changes nothing', () => {
    const { s, seq } = state(grade)
    expect(resolveTimeline(s.project, s.sequences, seq, { start: 110, end: 1000 })).toEqual([
      { kind: 'adjustment', z: 0, start: 110, end: 160, itemId: 'a', source: { beneath: true }, transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }, volumeDb: 0, keyFrom: 10, color: grade.color },
    ])
    const plain = state()
    expect(resolveTimeline(plain.s.project, plain.s.sequences, plain.seq, { start: 0, end: 1000 })).toEqual([])
  })
  it('makes the project version 3, which an older OVS refuses', () => {
    expect(schemaVersion(state().s.sequences.values())).toBe(3)
    expect(schemaVersion([createProject('T').sequence])).toBe(1)
  })
  it('so does a curve with handles', () => {
    const { sequence } = createProject('T')
    const curved = item({ color: { exposure: { keys: [{ f: 0, v: 0, ease: 'bezier' }, { f: 9, v: 1 }] } } })
    const clip = { id: 'c', type: 'clip', asset: 'a', start: 0, in: 0, out: 10, volumeDb: 0, transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }, version: 1, color: curved.color }
    sequence.tracks[0]!.items.push(ItemSchema.parse(clip))
    expect(schemaVersion([sequence])).toBe(3)
  })
})
