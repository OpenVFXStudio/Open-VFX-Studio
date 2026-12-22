// The timeline's own plans (timeline/edits.ts): each is applied through applyOps, so no plan is one the core refuses.
import { describe, expect, it } from 'vitest'
import { applyOps, createProject, itemEnd, type ClipItem, type Op, type Sequence, type Track } from '@ovs/project'
import { acrossPlan, allIds, deletePlan, drifts, editIds, nextCut, selectIds, splitPlan } from '../src/timeline/edits'
import { HUMAN } from '../src/store'

const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
export const clip = (id: string, start: number, len = 100, o: Partial<ClipItem> = {}): ClipItem => ({ id, type: 'clip', start, version: 1, asset: 'a', in: 0, out: len, volumeDb: 0, transform: T, ...o })
const track = (id: string, kind: Track['kind'], items: ClipItem[], o: Partial<Track> = {}): Track => ({ id, kind, name: id, muted: false, items, ...o })
const seqOf = (tracks: Track[]): Sequence => ({ ...createProject('T').sequence, id: 's', tracks })
function apply(seq: Sequence, ops: Op[]): Sequence {
  const p = createProject('T').project
  const asset = { id: 'a', path: 'a.mp4', kind: 'video' as const, durationFrames: 900, srcFps: 30, width: 16, height: 9, hasAudio: true, vfr: false, proxy: null, meta: {} }
  const r = applyOps({ project: { ...p, assets: { a: asset }, sequenceIds: ['s'], mainSequence: 's' }, sequences: new Map([['s', seq]]) }, ops, HUMAN, new Map())
  if (!r.ok) throw new Error(r.error.message)
  return r.state.sequences.get('s')!
}
const at = (s: Sequence, id: string) => s.tracks.flatMap((t) => t.items.filter((i) => i.id === id).map((i) => [t.id, i.start, itemEnd(i)]))[0]

const pair = () => seqOf([track('v1', 'video', [clip('p', 0, 100, { link: 'l' }), clip('q', 100)]), track('v2', 'video', [clip('top', 0, 100, { linkedTo: 'p' })]), track('a1', 'audio', [clip('s', 0, 100, { link: 'l' })])])

describe('what an edit and a click take', () => {
  it('a click selects the clip first, then its partner; a copy on top is not shown as chosen', () => {
    expect(selectIds(pair(), ['s'], true)).toEqual(['s', 'p'])
    expect(selectIds(pair(), ['s'], false)).toEqual(['s'])
    expect(selectIds(pair(), ['q'], true)).toEqual(['q'])
  })
  it('an edit takes the copy along, and the partner while linking is on', () => {
    expect(editIds(pair(), ['p'], true).sort()).toEqual(['p', 's', 'top'])
    expect(editIds(pair(), ['p'], false).sort()).toEqual(['p', 'top'])
  })
  it('Select all leaves locked tracks out', () => {
    const s = pair()
    expect(allIds({ ...s, tracks: s.tracks.map((t) => (t.id === 'a1' ? { ...t, locked: true } : t)) })).toEqual(['p', 'q', 'top'])
  })
})

describe('split', () => {
  it('cuts a linked pair at one frame, its copy with it, into two pairs', () => {
    const s = pair()
    const plan = splitPlan(s, editIds(s, ['p'], true), 40)
    expect(plan.stopped).toBeUndefined()
    const after = apply(s, plan.ops)
    expect(after.tracks.map((t) => t.items.length)).toEqual([3, 2, 2])
    const right = (i: number) => after.tracks[i]!.items.find((x) => x.start === 40) as ClipItem
    expect(right(0).link).toBe('l@40')
    expect(right(2).link).toBe('l@40')
  })
  it('with nothing chosen cuts every unlocked track; a locked one is not meant, so it is not said', () => {
    const s = pair()
    const locked = { ...s, tracks: s.tracks.map((t) => (t.id === 'a1' ? { ...t, locked: true as const } : t)) }
    const plan = splitPlan(locked, null, 40)
    expect(plan.stopped).toBeUndefined()
    expect(apply(locked, plan.ops).tracks.map((t) => t.items.length)).toEqual([3, 2, 1])
  })
  it('a clip whose copy is on a locked track stays whole, with the track to name', () => {
    const s = pair()
    const locked = { ...s, tracks: s.tracks.map((t) => (t.id === 'v2' ? { ...t, locked: true as const } : t)) }
    expect(splitPlan(locked, ['p'], 40)).toEqual({ ops: [], stopped: { why: 'locked', track: 'v2' } })
  })
  it('a cut on a clip’s edge is none', () => {
    expect(splitPlan(pair(), null, 100).ops).toEqual([])
  })
})

describe('delete', () => {
  it('takes copies along, leaves what is locked and says so', () => {
    const s = pair()
    expect(apply(s, deletePlan(s, ['p']).ops).tracks.map((t) => t.items.length)).toEqual([1, 0, 1])
    const locked = { ...s, tracks: s.tracks.map((t) => (t.id === 'a1' ? { ...t, locked: true as const } : t)) }
    const plan = deletePlan(locked, ['p', 's'])
    expect(plan.stopped).toEqual({ why: 'locked', track: 'a1' })
    expect(plan.ops.map((o) => 'item' in o && o.item)).toEqual(['p', 'top'])
  })
})

describe('cuts and drift', () => {
  it('the next cut either way: captions count only when there is nothing else', () => {
    const cap = { id: 'c', type: 'caption' as const, start: 30, version: 1, duration: 10, text: 'x', style: 'd' }
    const s = seqOf([track('v1', 'video', [clip('p', 20, 80)]), { ...track('c1', 'caption', []), items: [cap] }])
    expect([nextCut(s, 0, 1), nextCut(s, 20, 1), nextCut(s, 100, 1)]).toEqual([20, 100, null])
    expect([nextCut(s, 100, -1), nextCut(s, 20, -1), nextCut(s, 0, -1)]).toEqual([20, 0, null])
    expect(nextCut({ ...s, tracks: [s.tracks[1]!] }, 0, 1)).toBe(30)
  })
  it('a pair out of step shows on both, a pair in step on neither', () => {
    const s = pair()
    expect(drifts(s).size).toBe(0)
    const late = { ...s, tracks: s.tracks.map((t) => (t.id === 'a1' ? { ...t, items: [clip('s', 3, 100, { link: 'l' })] } : t)) }
    expect([...drifts(late)]).toEqual([
      ['p', -3],
      ['s', 3],
    ])
  })
})

describe('a clip dragged to a track of another kind', () => {
  it('lands there, or on the next free one, or on a new one in front of its kind', () => {
    const s = seqOf([track('v1', 'video', [clip('p', 0), clip('q', 100)]), track('a1', 'audio', [clip('m', 0)]), track('a2', 'audio', [])])
    expect(at(apply(s, acrossPlan(s, s.tracks[0]!.items[1]!, 200, 1).ops), 'q')).toEqual(['a1', 200, 300])
    expect(at(apply(s, acrossPlan(s, s.tracks[0]!.items[1]!, 50, 1).ops), 'q')).toEqual(['a2', 50, 150])
    const full = { ...s, tracks: [s.tracks[0]!, s.tracks[1]!] }
    const after = apply(full, acrossPlan(full, full.tracks[0]!.items[1]!, 50, 1, () => 'new').ops)
    expect(after.tracks.map((t) => [t.id, t.name])).toEqual([['v1', 'v1'], ['a1', 'a1'], ['new', 'A2']])
    expect(at(after, 'q')).toEqual(['new', 50, 150])
  })
  it('a graphic has no place on a sound track', () => {
    const s = seqOf([track('a1', 'audio', [])])
    expect(acrossPlan(s, { id: 'x', type: 'scene', start: 0, version: 1, src: 's.tsx', duration: 10, props: {}, transform: T }, 0, 0).ops).toEqual([])
  })
})
