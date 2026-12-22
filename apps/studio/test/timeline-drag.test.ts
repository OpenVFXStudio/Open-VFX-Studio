// Drags on the timeline (timeline/dragPlan.ts): what the ops do, where the ghosts show and where an edge catches agree.
import { describe, expect, it } from 'vitest'
import { applyOps, createProject, itemEnd, snapPoints, type ClipItem, type Sequence, type Track } from '@ovs/project'
import { pastEnds, planDragTo, trackUnder, type DragOf, type DragTo } from '../src/timeline/dragPlan'
import { editIds } from '../src/timeline/edits'
import { buildRows } from '../src/timeline/rows'
import { HUMAN } from '../src/store'
import { refused } from './publicOps'

const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
const clip = (id: string, start: number, len = 100, o: Partial<ClipItem> = {}): ClipItem => ({ id, type: 'clip', start, version: 1, asset: 'a', in: 50, out: 50 + len, volumeDb: 0, transform: T, ...o })
const track = (id: string, kind: Track['kind'], items: ClipItem[], o: Partial<Track> = {}): Track => ({ id, kind, name: id, muted: false, items, ...o })
const seqOf = (tracks: Track[]): Sequence => ({ ...createProject('T').sequence, id: 's', tracks })
const S = () => seqOf([track('v1', 'video', [clip('p', 0, 100, { link: 'l' }), clip('q', 100), clip('r', 200)]), track('v2', 'video', [clip('o', 250, 50)]), track('a1', 'audio', [clip('s', 0, 100, { link: 'l' })])])

const to = (seq: Sequence, d: DragOf, o: Partial<DragTo>): DragTo => ({ frames: 0, pointer: 0, track: d.track, points: snapPoints(seq, { exclude: new Set(d.ids) }), within: 0, ripple: false, magnet: false, linking: true, sourceFrames: () => 900, ...o })
const hold = (seq: Sequence, id: string, o: Partial<DragOf> = {}): DragOf => {
  const i = seq.tracks.findIndex((t) => t.items.some((x) => x.id === id))
  return { mode: 'move', item: seq.tracks[i]!.items.find((x) => x.id === id)!, track: i, ids: editIds(seq, [id], true), alone: true, ...o }
}
/** The plan through applyOps, and its ghosts, which must be where the items then are. */
function drop(seq: Sequence, d: DragOf, o: Partial<DragTo>) {
  const r = planDragTo(seq, d, to(seq, d, o))
  expect(refused(r.ops)).toBeNull()
  const p = createProject('T').project
  const asset = { id: 'a', path: 'a.mp4', kind: 'video' as const, durationFrames: 900, srcFps: 30, width: 16, height: 9, hasAudio: true, vfr: false, proxy: null, meta: {} }
  const done = applyOps({ project: { ...p, assets: { a: asset }, sequenceIds: ['s'], mainSequence: 's' }, sequences: new Map([['s', seq]]) }, r.ops, HUMAN, new Map())
  if (!done.ok) throw new Error(done.error.message)
  const after = done.state.sequences.get('s')!
  const where = (id: string) => after.tracks.flatMap((t) => t.items.filter((i) => i.id === id).map((i) => [t.id, i.start, itemEnd(i)] as const))[0]!
  for (const g of r.ghosts) expect([g.track, g.start, g.end]).toEqual(where(g.item.id))
  return { ...r, after, where }
}

describe('moving', () => {
  it('takes the partner along, and shows a clip whose place is taken where it will really land', () => {
    const s = S()
    const r = drop(s, hold(s, 'p'), { frames: 250 })
    expect(r.where('p').slice(1)).toEqual([250, 350])
    expect(r.where('s')).toEqual(['a1', 250, 350])
    // V1 has r at 200-300 and V2 has o at 250-300: a new track in front, and its ghost says so.
    const g = r.ghosts.find((x) => x.item.id === 'p')!
    expect(g.fresh).toBe('video')
    expect(g.start).toBe(250)
  })
  it('catches a cut within reach, by either end, and says where', () => {
    const s = S()
    const r = drop(s, hold(s, 'o'), { frames: 53, within: 8, track: 1 })
    expect(r.where('o')).toEqual(['v2', 300, 350])
    expect(r.caught).toBe(300)
    expect(r.by).toBe(50)
    expect(drop(s, hold(s, 'o'), { frames: 53, within: 0, track: 1 }).caught).toBeNull()
  })
  it('stops at frame 0, with no line where nothing landed', () => {
    const s = S()
    expect(drop(s, hold(s, 'o'), { frames: -900, track: 1 })).toMatchObject({ by: -250, caught: null })
  })
  it('a clip alone goes onto a sound track; a pair stays on its kinds', () => {
    const s = S()
    expect(drop(s, hold(s, 'r'), { frames: 0, track: 2 }).where('r')).toEqual(['a1', 200, 300])
    expect(drop(s, hold(s, 'p'), { frames: 0, track: 2 }).ops).toEqual([])
  })
})

describe('a ripple over captions', () => {
  const cap = (id: string, start: number, len: number) => ({ id, type: 'caption' as const, version: 1, start, duration: len, text: id, style: 'default' })
  const s = seqOf([track('v1', 'video', [clip('p', 0), clip('q', 100)]), track('c1', 'caption', [cap('j', 40, 40), cap('k', 80, 10), cap('m', 90, 60)] as never)])
  it('shows them cut shorter where the rest will be, and the one that goes with no length', () => {
    const d = hold(s, 'p', { mode: 'trim', edge: 'end' })
    const r = planDragTo(s, d, to(s, d, { frames: -40, ripple: true }))
    expect(r.stopped).toBeUndefined()
    const shown = Object.fromEntries(r.ghosts.map((g) => [g.item.id, [g.start, g.end]]))
    expect(shown).toEqual({ p: [0, 60], q: [60, 160], j: [40, 60], k: [80, 80], m: [60, 110] })
  })
})

describe('the magnet', () => {
  it('a clip in a run changes places with the others, its sound with it', () => {
    const s = S()
    const r = drop(s, hold(s, 'p'), { frames: 205, pointer: 210, magnet: true })
    expect(['p', 'q', 'r'].map((id) => r.where(id)[1])).toEqual([100, 0, 200])
    expect(r.where('s')).toEqual(['a1', 100, 200])
  })
  it('a clip on its own still goes where it is put', () => {
    const s = S()
    expect(drop(s, hold(s, 'o'), { frames: 40, pointer: 300, track: 1, magnet: true }).where('o')).toEqual(['v2', 290, 340])
  })
})

describe('trimming', () => {
  it('an end moved in leaves a gap, or pulls what follows up', () => {
    const s = S()
    const d = hold(s, 'p', { mode: 'trim', edge: 'end' })
    expect(drop(s, d, { frames: -20 })).toMatchObject({ by: -20 })
    const r = drop(s, d, { frames: -20, ripple: true })
    expect(['p', 'q', 'r', 'o'].map((id) => r.where(id)[1])).toEqual([0, 80, 180, 230])
    expect(r.where('s')).toEqual(['a1', 0, 80])
  })
  it('a start trimmed with what follows stays where it is and shows later frames', () => {
    const s = S()
    const d = hold(s, 'q', { mode: 'trim', edge: 'start' })
    const r = drop(s, d, { frames: 30, ripple: true })
    expect(r.where('q')).toEqual(['v1', 100, 170])
    expect(r.by).toBe(30)
    // Its first frame would be 30 frames before it now: the pictures move with the cut, not with the clip's place.
    expect(r.ghosts.find((g) => g.item.id === 'q')!.base).toBe(70)
  })
})

describe('slipping', () => {
  it('to the right shows earlier frames, in the same place, with the partner', () => {
    const s = S()
    const r = drop(s, hold(s, 'p', { mode: 'slip' }), { frames: 20 })
    expect(r.where('p')).toEqual(['v1', 0, 100])
    expect(r.by).toBe(-20)
    expect((r.shown!.get('p') as ClipItem).in).toBe(30)
    expect((r.shown!.get('s') as ClipItem).in).toBe(30)
    expect(r.ghosts).toEqual([])
  })
  it('stops at the source’s beginning', () => {
    const s = S()
    expect(drop(s, hold(s, 'q', { mode: 'slip' }), { frames: 400 })).toMatchObject({ by: -50, stopped: { why: 'noRoom' } })
  })
})

describe('the source’s ends', () => {
  it('says when a trim has no more of the source, at which edge, and nothing when something else stops it', () => {
    const s = S()
    const end = hold(s, 'r', { mode: 'trim', edge: 'end' })
    // r shows 50-150 of 900 frames.
    expect(drop(s, end, { frames: 2000 })).toMatchObject({ by: 750, limit: { edge: 'end', footage: 'end' } })
    expect(drop(s, end, { frames: 700 }).limit).toBeUndefined()
    // With nothing left at all there is no edit, and it is still said.
    expect(drop(s, end, { frames: 5, sourceFrames: () => 150 })).toMatchObject({ ops: [], by: 0, limit: { edge: 'end' } })
    // One frame is the least a clip may be; a neighbour; the timeline's beginning.
    expect(drop(s, end, { frames: -500 }).limit).toBeUndefined()
    expect(drop(s, hold(s, 'q', { mode: 'trim', edge: 'end' }), { frames: 50 }).limit).toBeUndefined()
    const early = seqOf([track('v1', 'video', [clip('e', 20)])])
    expect(drop(early, hold(early, 'e', { mode: 'trim', edge: 'start' }), { frames: -60 })).toMatchObject({ by: -20 })
    expect(drop(early, hold(early, 'e', { mode: 'trim', edge: 'start' }), { frames: -60 }).limit).toBeUndefined()
    expect(drop(early, hold(early, 'e', { mode: 'trim', edge: 'start' }), { frames: -60, ripple: true })).toMatchObject({ limit: { edge: 'start', footage: 'start' } })
  })
  it('a slip too, at the edge the picture ran out at; a reversed clip has its source the other way round', () => {
    const s = S()
    const d = hold(s, 'q', { mode: 'slip' })
    expect(drop(s, d, { frames: 400 }).limit).toEqual({ edge: 'start', footage: 'start', ids: ['q'] })
    expect(drop(s, d, { frames: -2000 }).limit).toMatchObject({ edge: 'end', footage: 'end' })
    expect(drop(s, d, { frames: 10 }).limit).toBeUndefined()
    const back = seqOf([track('v1', 'video', [clip('b', 0, 100, { speed: -1, speedFrom: 150 })])])
    expect(planDragTo(back, hold(back, 'b', { mode: 'trim', edge: 'end' }), to(back, hold(back, 'b'), { frames: 500 })).limit).toMatchObject({ edge: 'end', footage: 'start' })
  })
})

describe('past the last track', () => {
  const names = (s: Sequence) => s.tracks.map((t) => `${t.name}:${t.items.map((i) => i.id).join('')}`)
  it('makes a new one there: over the pictures, under the captions; the partner stays on its own', () => {
    const s = seqOf([...S().tracks.slice(0, 2), track('c1', 'caption', []), S().tracks[2]!])
    const r = drop(s, hold(s, 'p'), { frames: 10, track: 1, beyond: true })
    expect(names(r.after)).toEqual(['v1:qr', 'v2:o', 'V3:p', 'c1:', 'a1:s'])
    expect(r.where('p').slice(1)).toEqual([10, 110])
    expect(r.where('s')).toEqual(['a1', 10, 110])
    expect(r.ghosts.find((g) => g.item.id === 'p')!.fresh).toBe('video')
  })
  it('a sound goes under the last sound track; several keep their order', () => {
    const s = S()
    const two = seqOf([...s.tracks, track('a2', 'audio', [clip('t', 500), clip('u', 700)])])
    expect(names(drop(two, hold(two, 't'), { track: 3, beyond: true }).after).slice(2)).toEqual(['a1:s', 'a2:u', 'A3:t'])
    // q (V1) and o (V2), held by q: q on the first new track, o on one over it.
    const r = drop(s, hold(s, 'q', { ids: ['q', 'o'], alone: false }), { track: 1, beyond: true })
    expect(names(r.after)).toEqual(['v1:pr', 'v2:', 'V3:q', 'V4:o', 'a1:s'])
  })
  it('a clip that has the last track to itself is there already', () => {
    const s = S()
    expect(drop(s, hold(s, 'o'), { frames: 40, track: 1, beyond: true }).after.tracks).toHaveLength(3)
  })
  it('takes a clear overshoot, not a few pixels', () => {
    const s = seqOf([...S().tracks, track('c1', 'caption', []), track('c2', 'caption', [])])
    const rows = buildRows(s.tracks, { open: new Set(), size: 'm' })
    const rowOf = (id: string) => rows.find((r) => r.kind === 'track' && s.tracks[r.track]!.id === id)!
    const [top, a1] = [rowOf('v2').top, rowOf('a1')]
    expect([top + 5, top - 10, top - 20, -40].map((y) => pastEnds(rows, s.tracks, 0, y))).toEqual([false, false, true, true])
    const end = a1.top + a1.height
    expect([end - 5, end + 10, end + 20].map((y) => pastEnds(rows, s.tracks, 2, y))).toEqual([false, false, true])
    // A picture held under the sounds, a sound over the pictures: no.
    expect(pastEnds(rows, s.tracks, 0, end + 50)).toBe(false)
    expect(pastEnds(rows, s.tracks, 2, -40)).toBe(false)
  })
})

describe('the track under the pointer', () => {
  it('is the row’s own where the item may live, else the nearest of its kind', () => {
    const s = seqOf([...S().tracks, track('c1', 'caption', []), track('c2', 'caption', [])])
    const rows = buildRows(s.tracks, { open: new Set(), size: 'm' })
    const item = s.tracks[0]!.items[1]!
    const y = (id: string) => rows.find((r) => r.kind === 'track' && s.tracks[r.track]!.id === id)!.top + 5
    expect(trackUnder(rows, s.tracks, item, 0, y('v2'))).toBe(1)
    expect(trackUnder(rows, s.tracks, item, 0, y('a1'))).toBe(2)
    // Over the folded captions: the frontmost video track, right under them.
    expect(trackUnder(rows, s.tracks, item, 0, 3)).toBe(1)
    // Below everything: the lowest video track.
    expect(trackUnder(rows, s.tracks, item, 1, 9999)).toBe(0)
  })
})
