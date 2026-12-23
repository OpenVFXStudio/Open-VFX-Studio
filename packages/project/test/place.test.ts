import { describe, expect, it } from 'vitest'
import { applyOps, itemEnd, placeClip, withSpeed, type ClipItem, type Item, type NewClip, type PlaceMode, type Sequence } from '../src/index.js'
import { cap, clip, find, human, idMaker, marked, marks, sequence, stateOf, track, TR, view } from './plan-kit.js'

/** Twenty frames of a file from its frame 40. */
const part = (start: number, over: Partial<NewClip> = {}): NewClip => ({ type: 'clip', asset: 'a1', start, in: 40, out: 60, volumeDb: 0, transform: { ...TR }, ...over })
function put(seq: Sequence, on: string, clip: NewClip, mode: PlaceMode, linked?: boolean) {
  const plan = placeClip(stateOf(seq), seq.id, on, clip, mode, { newId: idMaker(), ...(linked === undefined ? {} : { linked }) })
  const r = applyOps(stateOf(seq), plan.ops, human, new Map())
  if (!r.ok) throw new Error(r.error.message)
  // One undo puts everything back.
  const back = applyOps(r.state, r.inverse, human, new Map())
  if (!back.ok) throw new Error(back.error.message)
  expect(view(back.state.sequences.get(seq.id)!)).toEqual(view(seq))
  return { ...plan, seq: r.state.sequences.get(seq.id)! }
}
const pair = (n: string, start: number, end: number, a = start) => ({ v: clip(`v${n}`, start, end, { audio: false, link: `l${n}` }), a: clip(`a${n}`, a, end, { link: `l${n}` }) })
const links = (seq: Sequence) => Object.fromEntries(seq.tracks.flatMap((t) => t.items).flatMap((i) => (i.type === 'clip' && i.link ? [[i.id, i.link]] : [])))

describe('insert', () => {
  it('at a cut: what follows goes right on every track, markers too', () => {
    const seq = marked(sequence(track('V1', 'video', [clip('a', 0, 100), clip('b', 100, 200)]), track('A1', 'audio', [clip('s', 100, 200, { asset: 'song' })]), track('C1', 'caption', [cap('c', 120, 150)])), 99, 100)
    const r = put(seq, 'V1', part(100), 'insert')
    expect(view(r.seq)).toEqual({ V1: 'a 0-100, i-1 100-120, b 120-220', A1: 's 120-220', C1: 'c 140-170' })
    expect(marks(r.seq)).toEqual([99, 120])
    expect(r.created).toEqual(['i-1'])
    expect(find(r.seq, 'i-1')).toMatchObject({ asset: 'a1', in: 40, out: 60 })
  })
  it('in the middle: everything there is split, but captions, so all stays in step', () => {
    const p = pair('1', 0, 100)
    const seq = sequence(track('V1', 'video', [p.v]), track('V2', 'video', [clip('t', 20, 90)]), track('A1', 'audio', [p.a]), track('A2', 'audio', [clip('m', 0, 200, { asset: 'song' })]), track('C1', 'caption', [cap('c', 40, 60)]))
    const r = put(seq, 'V1', part(50), 'insert')
    expect(view(r.seq)).toEqual({ V1: 'v1 0-50, i-5 50-70, i-1 70-120', V2: 't 20-50, i-2 70-110', A1: 'a1 0-50, i-3 70-120', A2: 'm 0-50, i-4 70-220', C1: 'c 40-60' })
    expect(links(r.seq)).toEqual({ v1: 'l1', a1: 'l1', 'i-1': 'l1@50', 'i-3': 'l1@50' })
  })
  it('a track that does not follow cuts stays, but the sound of a split picture', () => {
    const p = pair('1', 0, 100)
    const seq = sequence(track('V1', 'video', [p.v]), track('A1', 'audio', [p.a], { ripple: false }), track('A2', 'audio', [clip('m', 0, 200, { asset: 'song' })], { ripple: false }))
    expect(view(put(seq, 'V1', part(50), 'insert').seq)).toEqual({ V1: 'v1 0-50, i-3 50-70, i-1 70-120', A1: 'a1 0-50, i-2 70-120', A2: 'm 0-200' })
  })
  it('on a track that does not follow cuts itself', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 0, 100), clip('b', 100, 200)], { ripple: false }), track('V2', 'video', [clip('t', 100, 120)]))
    expect(view(put(seq, 'V1', part(100), 'insert').seq)).toEqual({ V1: 'a 0-100, i-1 100-120, b 120-220', V2: 't 120-140' })
  })
  it('a sound that begins later than the place goes with the second half of its picture', () => {
    const p = pair('1', 0, 100, 60)
    const r = put(sequence(track('V1', 'video', [p.v]), track('A1', 'audio', [p.a])), 'V1', part(50), 'insert')
    expect(view(r.seq)).toEqual({ V1: 'v1 0-50, i-2 50-70, i-1 70-120', A1: 'a1 80-120' })
    expect(links(r.seq).a1).toBe('l1@50')
  })
  it('a sound that begins before its picture is not cut: it goes along', () => {
    const p = pair('1', 60, 100, 40)
    expect(view(put(sequence(track('V1', 'video', [p.v]), track('A1', 'audio', [p.a])), 'V1', part(50), 'insert').seq)).toEqual({ V1: 'i-1 50-70, v1 80-120', A1: 'a1 60-120' })
  })
  it('a locked track stays; on one nothing is done', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 0, 100)]), track('V2', 'video', [clip('t', 0, 100)], { locked: true }))
    expect(view(put(seq, 'V1', part(50), 'insert').seq)).toEqual({ V1: 'a 0-50, i-2 50-70, i-1 70-120', V2: 't 0-100' })
    expect(put(seq, 'V2', part(50), 'insert')).toMatchObject({ ops: [], stopped: { why: 'locked', track: 'V2' }, created: [] })
  })
  it('a clip whose cut-out lies on a locked track cannot be split: nothing is done', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 0, 100)]), track('V2', 'video', [clip('top', 0, 100, { linkedTo: 'a' })], { locked: true }))
    expect(put(seq, 'V1', part(50), 'insert')).toMatchObject({ ops: [], stopped: { why: 'locked', track: 'V2' } })
  })
  it('splits a cut-out with its original', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 0, 100)]), track('V2', 'video', [clip('top', 0, 100, { linkedTo: 'a' })]))
    expect(view(put(seq, 'V1', part(50), 'insert').seq)).toEqual({ V1: 'a 0-50, i-2 50-70, i-1 70-120', V2: 'top 0-50, i-1-top 70-120' })
  })
})

describe('overwrite', () => {
  it('takes the place of what lies there and moves nothing', () => {
    const seq = marked(sequence(track('V1', 'video', [clip('a', 0, 100), clip('b', 100, 110), clip('c', 110, 200)]), track('V2', 'video', [clip('t', 0, 200)])), 150)
    const r = put(seq, 'V1', part(95), 'overwrite')
    expect(view(r.seq)).toEqual({ V1: 'a 0-95, i-3 95-115, i-2 115-200', V2: 't 0-200' })
    expect(marks(r.seq)).toEqual([150])
    expect(find(r.seq, 'i-2')).toMatchObject({ in: 105 })
  })
  it('inside one clip leaves both its ends', () => {
    expect(view(put(sequence(track('V1', 'video', [clip('a', 0, 100)])), 'V1', part(40), 'overwrite').seq)).toEqual({ V1: 'a 0-40, i-3 40-60, i-2 60-100' })
  })
  it('in an empty place is a plain add', () => {
    expect(put(sequence(track('V1', 'video', [clip('a', 0, 40)])), 'V1', part(40), 'overwrite').ops).toHaveLength(1)
  })
  it('picture and sound take the linked sound along, with linking on', () => {
    const p = pair('1', 0, 100)
    const seq = sequence(track('V1', 'video', [p.v]), track('A1', 'audio', [p.a]))
    const r = put(seq, 'V1', part(40), 'overwrite')
    expect(view(r.seq)).toEqual({ V1: 'v1 0-40, i-5 40-60, i-3 60-100', A1: 'a1 0-40, i-4 60-100' })
    const of = links(r.seq)
    expect([of.v1, of['i-3']]).toEqual([of.a1, of['i-4']])
    expect(view(put(seq, 'V1', part(40), 'overwrite', false).seq).A1).toBe('a1 0-100')
  })
  it.each([['picture only', { audio: false }], ['a silent video', { asset: 'silent' }], ['a still', { asset: 'still', in: 0, out: 20 }]] as const)('%s leaves the sound that is there', (_, over) => {
    const own = put(sequence(track('V1', 'video', [clip('a', 0, 100)])), 'V1', part(40, over), 'overwrite')
    const [v, a] = own.seq.tracks.map((t) => t.items as ClipItem[])
    expect(v!.map((i) => [i.start, itemEnd(i), i.audio])).toEqual([[0, 40, undefined], [40, 60, 'audio' in over ? false : undefined], [60, 100, undefined]])
    // The talk goes on: the same frames of the same file, on a sound track, bound to nothing.
    expect(a!.map((i) => [i.start, itemEnd(i), i.asset, i.in, i.link])).toEqual([[40, 60, 'a1', 140, undefined]])
    const p = pair('1', 0, 100)
    const out = put(sequence(track('V1', 'video', [p.v]), track('A1', 'audio', [p.a])), 'V1', part(40, over), 'overwrite').seq
    expect((out.tracks[1]!.items as ClipItem[]).map((i) => [i.start, itemEnd(i), i.in])).toEqual([[0, 40, 100], [40, 60, 140], [60, 100, 160]])
  })
  it('sound only never touches a picture', () => {
    const p = pair('1', 0, 100)
    const r = put(sequence(track('V1', 'video', [p.v]), track('A1', 'audio', [p.a])), 'A1', part(40), 'overwrite')
    expect(view(r.seq)).toEqual({ V1: 'v1 0-100', A1: 'a1 0-40, i-3 40-60, i-2 60-100' })
  })
  it('linked sound on a locked track stays, and that is said', () => {
    const p = pair('1', 40, 60)
    const r = put(sequence(track('V1', 'video', [p.v]), track('A1', 'audio', [p.a], { locked: true })), 'V1', part(40), 'overwrite')
    expect(view(r.seq)).toEqual({ V1: 'i-1 40-60', A1: 'a1 40-60' })
    expect(r.stopped).toEqual({ why: 'locked', track: 'A1' })
  })
  it('keeps the frames of a clip with speed', () => {
    const fast = withSpeed(clip('a', 0, 100) as ClipItem, 2, null) as Item
    const r = put(sequence(track('V1', 'video', [fast])), 'V1', part(10), 'overwrite')
    expect(view(r.seq).V1).toBe(`a 0-10, i-3 10-30, i-2 30-${itemEnd(fast)}`)
  })
})
