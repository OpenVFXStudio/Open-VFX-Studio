import { describe, expect, it } from 'vitest'
import {
  closeGap,
  copyItems,
  detachAudio,
  drift,
  duplicateItems,
  insertGap,
  itemEnd,
  linkItems,
  moveItems,
  pasteItems,
  reorderItem,
  rippleDelete,
  rippleOn,
  slipItems,
  snap,
  snapPoints,
  trimItems,
  unlinkItems,
  withCopies,
  withLinked,
  withSpeed,
  type ClipItem,
  type Item,
  type Op,
  type Plan,
  type Sequence,
} from '../src/index.js'
import { applied, cap, clip, commented, find, hasSound, idMaker, marked, marks, notes, scene, sequence, sourceFrames, track, view } from './plan-kit.js'

const sped = (c: Item, speed: Parameters<typeof withSpeed>[1]): Item => withSpeed(c as ClipItem, speed, null)
const RAMP = { keys: [{ f: 0, v: 1 }, { f: 8, v: 3 }] }
const src = { sourceFrames }

/** A picture (v<n>) with its detached sound (a<n>). */
const pair = (n: string, start: number, end: number) => ({ v: clip(`v${n}`, start, end, { audio: false, link: `l${n}` }), a: clip(`a${n}`, start, end, { link: `l${n}` }) })

describe('withLinked, withCopies', () => {
  const p = pair('1', 0, 10)
  const seq = sequence(
    track('V1', 'video', [p.v, clip('x', 10, 20)]),
    track('V2', 'video', [clip('top', 0, 10, { linkedTo: 'v1' })]),
    track('A1', 'audio', [p.a]),
  )
  it('adds the clips with the same link and the Subject-on-top copies, once', () => {
    expect(withLinked(seq, ['a1'])).toEqual(['a1', 'v1', 'top'])
    expect(withLinked(seq, ['x'])).toEqual(['x'])
    expect(withLinked(seq, ['v1', 'v1', 'top', 'gone'])).toEqual(['v1', 'top', 'a1'])
  })
  it('a copy does not bring its original', () => expect(withLinked(seq, ['top'])).toEqual(['top']))
  it('withCopies leaves linked partners out', () => expect(withCopies(seq, ['v1'])).toEqual(['v1', 'top']))
})

describe('snapPoints, snap', () => {
  const seq: Sequence = {
    ...sequence(track('V1', 'video', [clip('a', 5, 10), clip('b', 10, 20)]), track('C1', 'caption', [cap('c', 12, 15)])),
    markers: [{ id: 'm1', at: 33, label: '', kind: 'marker' }],
  }
  it('gives the start, cuts, markers, playhead and range, sorted and once each', () => {
    expect(snapPoints(seq, { exclude: new Set() })).toEqual([0, 5, 10, 12, 15, 20, 33])
    expect(snapPoints(seq, { exclude: new Set(['a', 'c']), playhead: 7, range: { in: 10, out: 40 } })).toEqual([0, 7, 10, 20, 33, 40])
  })
  it('catches the nearest point within reach', () => {
    expect(snap([0, 10, 20], [12, 27], 5)).toEqual({ delta: -2, at: 10 })
    expect(snap([0, 10, 20], [13, 21], 5)).toEqual({ delta: -1, at: 20 })
    expect(snap([0, 10, 20], [15], 5)).toEqual({ delta: -5, at: 10 })
    expect(snap([0, 10, 20], [15], 4)).toBeNull()
    expect(snap([], [15], 4)).toBeNull()
    expect(snap([10], [10], 0)).toEqual({ delta: 0, at: 10 })
  })
})

describe('moveItems', () => {
  it('moves neighbours together, whichever way', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 10, 20), clip('b', 20, 30), clip('c', 30, 40)]))
    expect(view(applied(seq, moveItems(seq, ['a', 'b', 'c'], { delta: 5, trackDelta: 0 }))).V1).toBe('a 15-25, b 25-35, c 35-45')
    expect(view(applied(seq, moveItems(seq, ['c', 'a', 'b'], { delta: -5, trackDelta: 0 }))).V1).toBe('a 5-15, b 15-25, c 25-35')
  })
  it('stops at frame 0, all by the same amount', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 3, 10), clip('b', 20, 30)]))
    const p = moveItems(seq, ['a', 'b'], { delta: -10, trackDelta: 0 })
    expect(p.stopped).toEqual({ why: 'noRoom', track: 'V1' })
    expect(view(applied(seq, p)).V1).toBe('a 0-7, b 17-27')
  })
  it('carries the version the plan was made for', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 0, 10, { version: 7 })]))
    expect(moveItems(seq, ['a'], { delta: 1, trackDelta: 0 }).ops).toEqual([{ op: 'moveItem', sequence: 'q1', item: 'a', start: 1, expect: 7 }])
  })
  it('puts a clip that would land on another on the next track in front that is free', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 0, 10), clip('b', 10, 20)]), track('V2', 'video', [clip('t', 12, 14)]), track('V3', 'video'))
    const p = moveItems(seq, ['a'], { delta: 5, trackDelta: 0 })
    expect(p.stopped).toBeUndefined()
    expect(view(applied(seq, p))).toEqual({ V1: 'b 10-20', V2: 't 12-14', V3: 'a 5-15' })
  })
  it('adds a track when none is free, behind the captions', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 0, 10), clip('b', 10, 20)]), track('A1', 'audio'), track('C1', 'caption'))
    const after = applied(seq, moveItems(seq, ['a'], { delta: 5, trackDelta: 0, newId: idMaker() }))
    expect(after.tracks.map((t) => `${t.id} ${t.kind} ${t.name}`)).toEqual(['V1 video V1', 't-1 video V2', 'A1 audio A1', 'C1 caption C1'])
    expect(view(after)['t-1']).toBe('a 5-15')
  })
  it('keeps the shape of the selection: what lies over what stays so', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 0, 10), clip('b', 10, 20)]), track('V2', 'video', [clip('title', 2, 8)]), track('V3', 'video'))
    expect(view(applied(seq, moveItems(seq, ['a', 'title'], { delta: 5, trackDelta: 0 })))).toEqual({ V1: 'b 10-20', V2: 'a 5-15', V3: 'title 7-13' })
  })
  it('leaves the sound of a pair on its track when only the picture is in the way', () => {
    const p = pair('1', 0, 10)
    const seq = sequence(track('V1', 'video', [p.v, clip('b', 10, 20)]), track('V2', 'video'), track('A1', 'audio', [p.a]))
    expect(view(applied(seq, moveItems(seq, ['v1', 'a1'], { delta: 5, trackDelta: 0 })))).toEqual({ V1: 'b 10-20', V2: 'v1 5-15', A1: 'a1 5-15' })
  })
  it('changes tracks by kind, and only the kind asked for', () => {
    const p = pair('1', 0, 10)
    const seq = sequence(track('V1', 'video', [p.v]), track('A1', 'audio', [p.a]), track('V2', 'video'), track('A2', 'audio'))
    expect(view(applied(seq, moveItems(seq, ['v1', 'a1'], { delta: 0, trackDelta: 1 })))).toEqual({ V1: '', A1: '', V2: 'v1 0-10', A2: 'a1 0-10' })
    expect(view(applied(seq, moveItems(seq, ['v1', 'a1'], { delta: 2, trackDelta: 1, kind: 'video' })))).toEqual({ V1: '', A1: 'a1 2-12', V2: 'v1 2-12', A2: '' })
  })
  it('moves clips over two tracks without a clash on the way', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 0, 10), clip('b', 10, 20)]), track('V2', 'video', [clip('c', 0, 10), clip('d', 10, 20)]), track('V3', 'video'))
    expect(view(applied(seq, moveItems(seq, ['a', 'b', 'c', 'd'], { delta: 10, trackDelta: 1 })))).toEqual({ V1: '', V2: 'a 10-20, b 20-30', V3: 'c 10-20, d 20-30' })
  })
  it('stops at the last track there is', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 0, 10)]), track('V2', 'video', [clip('b', 20, 30)]), track('V3', 'video'))
    const p = moveItems(seq, ['a', 'b'], { delta: 0, trackDelta: 5 })
    expect(p.stopped).toEqual({ why: 'noRoom', track: 'V2' })
    expect(view(applied(seq, p))).toEqual({ V1: '', V2: 'a 0-10', V3: 'b 20-30' })
  })
  it('leaves what is on a locked track, and passes over locked tracks', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 0, 10), clip('b', 10, 20)]), track('V2', 'video', [clip('l', 50, 60)], { locked: true }), track('V3', 'video'))
    const p = moveItems(seq, ['a', 'l'], { delta: 5, trackDelta: 0 })
    expect(p.stopped).toEqual({ why: 'locked', track: 'V2' })
    expect(view(applied(seq, p))).toEqual({ V1: 'b 10-20', V2: 'l 50-60', V3: 'a 5-15' })
    expect(moveItems(seq, ['l'], { delta: 5, trackDelta: 0 })).toEqual({ ops: [], stopped: { why: 'locked', track: 'V2' } })
  })
  it('takes a Subject-on-top copy along', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 0, 10)]), track('V2', 'video', [clip('top', 0, 10, { linkedTo: 'a' })]))
    expect(view(applied(seq, moveItems(seq, ['a'], { delta: 5, trackDelta: 0 })))).toEqual({ V1: 'a 5-15', V2: 'top 5-15' })
  })
  it('keepTracks: goes as far as the neighbours let it', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 5, 10), clip('b', 13, 20)]), track('V2', 'video', [clip('t', 5, 8)]))
    const p = moveItems(seq, ['a', 't'], { delta: 10, trackDelta: 0, keepTracks: true })
    expect(p.stopped).toEqual({ why: 'collision', track: 'V1' })
    expect(view(applied(seq, p))).toEqual({ V1: 'a 8-13, b 13-20', V2: 't 8-11' })
    expect(view(applied(seq, moveItems(seq, ['b'], { delta: -10, trackDelta: 0, keepTracks: true }))).V1).toBe('a 5-10, b 10-17')
  })
  it('does nothing for nothing', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 5, 10)]))
    expect(moveItems(seq, ['a'], { delta: 0, trackDelta: 0 })).toEqual({ ops: [] })
    expect(moveItems(seq, [], { delta: 4, trackDelta: 0 })).toEqual({ ops: [] })
    expect(moveItems(seq, ['gone'], { delta: 4, trackDelta: 0 })).toEqual({ ops: [] })
    expect(moveItems(seq, ['a'], { delta: NaN, trackDelta: Infinity })).toEqual({ ops: [] })
  })
})

describe('trimItems without ripple', () => {
  const seq = sequence(track('V1', 'video', [clip('a', 10, 20, { in: 3 }), clip('b', 24, 34, { in: 985 })]), track('C1', 'caption', [cap('c', 12, 20)]))
  const trim = (ids: string[], edge: 'start' | 'end', delta: number, s = seq) => trimItems(s, ids, edge, delta, { ripple: false, ...src })
  it('stops at the start of the source', () => {
    const p = trim(['a'], 'start', -9)
    expect(p.stopped).toEqual({ why: 'noRoom', track: 'V1' })
    expect(find(applied(seq, p), 'a')).toMatchObject({ start: 7, in: 0, out: 13 })
  })
  it('stops at the end of the source', () => expect(view(applied(seq, trim(['b'], 'end', 50))).V1).toBe('a 10-20, b 24-39'))
  it('stops at a neighbour', () => {
    const p = trim(['a'], 'end', 9)
    expect(p.stopped).toEqual({ why: 'collision', track: 'V1' })
    expect(view(applied(seq, p)).V1).toBe('a 10-24, b 24-34')
    expect(view(applied(seq, trim(['b'], 'start', -9))).V1).toBe('a 10-20, b 20-34')
  })
  it('leaves one frame', () => {
    expect(view(applied(seq, trim(['a'], 'end', -50))).V1).toBe('a 10-11, b 24-34')
    expect(view(applied(seq, trim(['a'], 'start', 50))).V1).toBe('a 19-20, b 24-34')
  })
  it('several items move by the smallest amount any of them allows', () => {
    const p = trim(['a', 'c'], 'end', -8)
    expect(p.stopped).toEqual({ why: 'noRoom', track: 'C1' })
    expect(view(applied(seq, p))).toEqual({ V1: 'a 10-13, b 24-34', C1: 'c 12-13' })
  })
  it('does nothing when an edge is already at its limit', () => {
    const s = sequence(track('V1', 'video', [clip('a', 0, 10), clip('b', 10, 20)]))
    expect(trim(['a'], 'end', 3, s)).toEqual({ ops: [], stopped: { why: 'collision', track: 'V1' } })
  })
  it('trims a copy that shares the edge, and leaves one that does not', () => {
    const s = sequence(track('V1', 'video', [clip('a', 0, 10)]), track('V2', 'video', [clip('t1', 0, 10, { linkedTo: 'a' })]), track('V3', 'video', [clip('t2', 0, 6, { linkedTo: 'a' })]))
    expect(view(applied(s, trim(['a'], 'end', -3, s)))).toEqual({ V1: 'a 0-7', V2: 't1 0-7', V3: 't2 0-6' })
  })
  it('leaves an item on a locked track', () => {
    const s = sequence(track('V1', 'video', [clip('a', 0, 10)]), track('A1', 'audio', [clip('s', 0, 10)], { locked: true }))
    const p = trim(['a', 's'], 'end', -3, s)
    expect(p.stopped).toEqual({ why: 'locked', track: 'A1' })
    expect(view(applied(s, p))).toEqual({ V1: 'a 0-7', A1: 's 0-10' })
  })
  it('holds a clip with speed, forward and backwards, at its source', () => {
    const fast = sequence(track('V1', 'video', [sped(clip('f', 50, 60, { in: 4 }), 2)]))
    expect(find(applied(fast, trim(['f'], 'start', -20, fast)), 'f')).toMatchObject({ start: 48, in: 0 })
    const back = sequence(track('V1', 'video', [sped(clip('r', 50, 60, { in: 4 }), -2)]))
    const r = find(applied(back, trim(['r'], 'end', 20, back)), 'r') as ClipItem
    expect(r.in).toBeLessThan(2)
    expect(itemEnd(r) - itemEnd(find(back, 'r'))).toBe(2)
  })
})

describe('trimItems with ripple', () => {
  const p1 = pair('1', 0, 10)
  const p2 = pair('2', 10, 20)
  const seq = sequence(
    track('V1', 'video', [p1.v, p2.v]),
    track('A1', 'audio', [p1.a, p2.a]),
    track('C1', 'caption', [cap('c1', 2, 6), cap('c2', 12, 16)]),
    track('M', 'audio', [clip('song', 0, 200, { asset: 'song' })]),
  )
  const trim = (s: Sequence, ids: string[], edge: 'start' | 'end', delta: number) => trimItems(s, ids, edge, delta, { ripple: true, ...src })
  it('an end moved in pulls everything after it along', () => {
    const p = trim(seq, ['v1', 'a1'], 'end', -3)
    expect(p.stopped).toBeUndefined()
    expect(view(applied(seq, p))).toEqual({ V1: 'v1 0-7, v2 7-17', A1: 'a1 0-7, a2 7-17', C1: 'c1 2-6, c2 9-13', M: 'song 0-200' })
  })
  it('an end moved out pushes everything after it along', () => {
    expect(view(applied(seq, trim(seq, ['v1', 'a1'], 'end', 4)))).toEqual({ V1: 'v1 0-14, v2 14-24', A1: 'a1 0-14, a2 14-24', C1: 'c1 2-6, c2 16-20', M: 'song 0-200' })
  })
  it('a start moved in keeps the clip where it began', () => {
    const after = applied(seq, trim(seq, ['v2', 'a2'], 'start', 2))
    expect(view(after)).toEqual({ V1: 'v1 0-10, v2 10-18', A1: 'a1 0-10, a2 10-18', C1: 'c1 2-6, c2 10-14', M: 'song 0-200' })
    expect(find(after, 'v2')).toMatchObject({ in: 102, out: 110 })
  })
  it('a start moved out shows more of the source, also from frame 0', () => {
    const after = applied(seq, trim(seq, ['v1', 'a1'], 'start', -5))
    expect(view(after)).toMatchObject({ V1: 'v1 0-15, v2 15-25', A1: 'a1 0-15, a2 15-25', C1: 'c1 7-11, c2 17-21' })
    expect(find(after, 'v1')).toMatchObject({ in: 95, out: 110 })
  })
  it('a pair that has drifted closes by one amount and does not drift more', () => {
    const s = sequence(track('V1', 'video', [clip('v1', 0, 10), clip('v2', 10, 20)]), track('A1', 'audio', [clip('a1', 3, 13), clip('a2', 13, 23)]))
    expect(view(applied(s, trim(s, ['v1', 'a1'], 'end', -2)))).toEqual({ V1: 'v1 0-8, v2 8-18', A1: 'a1 3-11, a2 11-21' })
    expect(view(applied(s, trim(s, ['v1', 'a1'], 'end', 2)))).toEqual({ V1: 'v1 0-12, v2 12-22', A1: 'a1 3-15, a2 15-25' })
  })
  it('two clips one after the other: what follows both moves twice', () => {
    const s = sequence(track('V1', 'video', [clip('a', 0, 10), clip('b', 10, 20), clip('c', 20, 30)]))
    expect(view(applied(s, trim(s, ['a', 'b'], 'end', -2))).V1).toBe('a 0-8, b 8-16, c 16-26')
    expect(view(applied(s, trim(s, ['a', 'b'], 'end', 2))).V1).toBe('a 0-12, b 12-24, c 24-34')
    expect(view(applied(s, trim(s, ['a', 'b'], 'start', 2))).V1).toBe('a 0-8, b 8-16, c 16-26')
    expect(view(applied(s, trim(s, ['a', 'b'], 'start', -2))).V1).toBe('a 0-12, b 12-24, c 24-34')
  })
  it('starts moved out on two tracks: each clip has room of its own', () => {
    const s = sequence(track('V1', 'video', [clip('a', 10, 14), clip('b', 14, 30)]), track('V2', 'video', [clip('y', 5, 28)]))
    expect(view(applied(s, trim(s, ['a', 'b', 'y'], 'start', -3)))).toEqual({ V1: 'a 13-20, b 20-39', V2: 'y 5-31' })
  })
  it('closes as far as it can when something else is in the way', () => {
    const s = sequence(track('V1', 'video', [clip('a', 0, 10), clip('b', 10, 20)]), track('V2', 'video', [clip('x', 5, 9), clip('y', 11, 14)]))
    const p = trim(s, ['a'], 'end', -5)
    expect(p.stopped).toEqual({ why: 'collision', track: 'V2', held: { tracks: ['V2'], linked: [] } })
    expect(view(applied(s, p))).toEqual({ V1: 'a 0-5, b 8-18', V2: 'x 5-9, y 9-12' })
  })
})

describe('slipItems', () => {
  const slip = (s: Sequence, ids: string[], delta: number) => slipItems(s, ids, delta, src)
  it('changes what a clip shows, not where it is, and stops at the source', () => {
    const p = pair('1', 5, 15)
    const seq = sequence(track('V1', 'video', [p.v]), track('A1', 'audio', [p.a]))
    expect(find(applied(seq, slip(seq, ['v1', 'a1'], 7)), 'a1')).toMatchObject({ start: 5, in: 107, out: 117 })
    const back = slip(seq, ['v1'], -500)
    expect(back.stopped).toEqual({ why: 'noRoom', track: 'V1' })
    expect(find(applied(seq, back), 'v1')).toMatchObject({ in: 0, out: 10 })
    expect(find(applied(seq, slip(seq, ['v1'], 5000)), 'v1')).toMatchObject({ in: 990, out: 1000 })
  })
  it('moves the map of a clip with speed', () => {
    for (const speed of [2, -1.5, RAMP]) {
      const seq = sequence(track('V1', 'video', [sped(clip('s', 5, 25), speed)]))
      const before = find(seq, 's') as ClipItem
      expect(find(applied(seq, slip(seq, ['s'], -30)), 's')).toMatchObject({ start: 5, in: before.in - 30, out: before.out - 30, duration: before.duration })
    }
  })
  it('slips the right half of a split clip with speed back over the whole source', () => {
    for (const speed of [2, RAMP]) {
      const whole = sequence(track('V1', 'video', [sped(clip('s', 0, 40, { in: 0 }), speed)]))
      const seq = applied(whole, { ops: [{ op: 'splitItem', sequence: 'q1', item: 's', at: 10, rightId: 'r' }] })
      const before = find(seq, 'r') as ClipItem
      const p = slip(seq, ['r'], -before.in)
      expect(p.stopped).toBeUndefined()
      expect(find(applied(seq, p), 'r')).toMatchObject({ start: 10, in: 0, out: before.out - before.in, duration: before.duration })
    }
  })
  it('slips a scene inside its own time, and passes over what has no source', () => {
    const seq = sequence(track('V1', 'video', [scene('s', 0, 10, 5), clip('pic', 10, 20, { asset: 'still', in: 0 })]), track('C1', 'caption', [cap('c', 0, 5)]))
    const p = slip(seq, ['s', 'pic', 'c'], -9)
    expect(p.stopped).toEqual({ why: 'noRoom', track: 'V1' })
    expect(p.ops).toHaveLength(1)
    expect(find(applied(seq, p), 's')).not.toHaveProperty('in')
  })
})

describe('rippleDelete', () => {
  it('closes the gap on every unlocked track, by one amount', () => {
    const seq = sequence(
      track('V1', 'video', [clip('a', 0, 10), clip('b', 10, 20), clip('c', 20, 30)]),
      track('V2', 'video', [clip('t', 25, 28)]),
      track('A1', 'audio', [clip('song', 0, 100, { asset: 'song' })]),
      track('C1', 'caption', [cap('x', 22, 24)]),
      track('L', 'audio', [clip('k', 40, 50)], { locked: true }),
    )
    const p = rippleDelete(seq, ['b'])
    expect(p.stopped).toBeUndefined()
    expect(view(applied(seq, p))).toEqual({ V1: 'a 0-10, c 10-20', V2: 't 15-18', A1: 'song 0-100', C1: 'x 12-14', L: 'k 40-50' })
  })
  it('stops at an item that spans the gap', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 0, 10), clip('b', 10, 20), clip('c', 20, 30)]), track('V2', 'video', [clip('t', 8, 16), clip('u', 20, 25)]))
    const p = rippleDelete(seq, ['b'])
    expect(p.stopped).toMatchObject({ why: 'collision', track: 'V2' })
    expect(view(applied(seq, p))).toEqual({ V1: 'a 0-10, c 16-26', V2: 't 8-16, u 16-21' })
  })
  it('several gaps: each closes', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 0, 10), clip('b', 10, 20), clip('c', 20, 25), clip('d', 25, 30), clip('e', 30, 40)]))
    expect(view(applied(seq, rippleDelete(seq, ['b', 'd', 'gone']))).V1).toBe('a 0-10, c 10-15, e 15-25')
  })
  it('a pair that has drifted: what follows each half keeps its place beside the other', () => {
    const seq = sequence(
      track('V1', 'video', [clip('v1', 0, 10), clip('v2', 10, 20), clip('v3', 20, 30)]),
      track('A1', 'audio', [clip('a1', 3, 13), clip('a2', 13, 23), clip('a3', 23, 33)]),
    )
    const p = rippleDelete(seq, ['v2', 'a2'])
    expect(p.stopped).toBeUndefined()
    expect(view(applied(seq, p))).toEqual({ V1: 'v1 0-10, v3 10-20', A1: 'a1 3-13, a3 13-23' })
  })
  it('takes the copies of a deleted clip and leaves what is locked', () => {
    const seq = sequence(
      track('V1', 'video', [clip('a', 0, 10), clip('b', 10, 20)]),
      track('V2', 'video', [clip('top', 0, 10, { linkedTo: 'a' })]),
      track('A1', 'audio', [clip('s', 0, 10)], { locked: true }),
    )
    const p = rippleDelete(seq, ['a', 's'])
    expect(p.stopped).toEqual({ why: 'locked', track: 'A1' })
    expect(view(applied(seq, p))).toEqual({ V1: 'b 0-10', V2: '', A1: 's 0-10' })
  })
})

describe('closeGap, insertGap', () => {
  const seq = sequence(
    track('V1', 'video', [clip('a', 5, 10), clip('b', 20, 30)]),
    track('V2', 'video', [clip('t', 12, 16), clip('u', 22, 25)]),
    track('L', 'video', [clip('k', 40, 50)], { locked: true }),
  )
  it('closes the gap under a frame', () => {
    expect(view(applied(seq, closeGap(seq, 'V1', 2)))).toEqual({ V1: 'a 0-5, b 15-25', V2: 't 7-11, u 17-20', L: 'k 40-50' })
    const p = closeGap(seq, 'V1', 10)
    expect(p.stopped).toMatchObject({ why: 'collision', track: 'V2' })
    expect(view(applied(seq, p))).toEqual({ V1: 'a 5-10, b 14-24', V2: 't 12-16, u 16-19', L: 'k 40-50' })
  })
  it('finds no gap in an item, after the last one or on a track that is not there', () => {
    for (const at of [5, 9, 25, 30, 99]) expect(closeGap(seq, 'V1', at)).toEqual({ ops: [] })
    expect(closeGap(seq, 'nope', 2)).toEqual({ ops: [] })
    expect(closeGap(seq, 'L', 2)).toEqual({ ops: [], stopped: { why: 'locked', track: 'L' } })
  })
  it('opens a gap on every unlocked track or on those named; what spans it stays', () => {
    expect(view(applied(seq, insertGap(seq, 13, 7)))).toEqual({ V1: 'a 5-10, b 27-37', V2: 't 12-16, u 29-32', L: 'k 40-50' })
    const p = insertGap(seq, 20, 7, { tracks: ['V1', 'L'] })
    expect(p.stopped).toEqual({ why: 'locked', track: 'L' })
    expect(view(applied(seq, p))).toEqual({ V1: 'a 5-10, b 27-37', V2: 't 12-16, u 22-25', L: 'k 40-50' })
  })
  it('takes no gap of nothing', () => {
    for (const n of [0, -4, NaN]) expect(insertGap(seq, 0, n)).toEqual({ ops: [] })
  })
})

describe('captions make way for a ripple', () => {
  const abc = [clip('a', 0, 100), clip('b', 100, 200), clip('c', 200, 300)]
  const caps = (...c: Item[]) => sequence(track('V1', 'video', abc), track('C1', 'caption', c))
  const cut = (...c: Item[]) => {
    const s = caps(...c)
    const p = rippleDelete(s, ['b'])
    expect(p.stopped).toBeUndefined()
    expect(view(applied(s, p)).V1).toBe('a 0-100, c 100-200')
    return view(applied(s, p)).C1
  }
  it('one across the cut gets shorter, whichever end is in it', () => {
    expect(cut(cap('x', 80, 130))).toBe('x 80-100')
    expect(cut(cap('x', 170, 230))).toBe('x 100-130')
    expect(cut(cap('x', 80, 230))).toBe('x 80-130')
    expect(cut(cap('x', 100, 230))).toBe('x 100-130')
  })
  it('one wholly inside goes, those before stay and those after follow', () => {
    expect(cut(cap('w', 20, 100), cap('x', 120, 160), cap('y', 160, 200), cap('z', 200, 230))).toBe('w 20-100, z 100-130')
  })
  it('one that would only flash goes; a short one that is not cut stays', () => {
    expect(cut(cap('w', 90, 95), cap('x', 95, 130), cap('y', 194, 206), cap('z', 206, 209))).toBe('w 90-95, y 100-106, z 106-109')
  })
  it('a ripple trim cuts them at the frames that go', () => {
    const s = caps(cap('x', 80, 110), cap('y', 185, 230))
    const o = { ripple: true, ...src }
    expect(view(applied(s, trimItems(s, ['b'], 'start', 20, o)))).toEqual({ V1: 'a 0-100, b 100-180, c 180-280', C1: 'x 80-100, y 165-210' })
    expect(view(applied(s, trimItems(s, ['b'], 'end', -10, o)))).toEqual({ V1: 'a 0-100, b 100-190, c 190-290', C1: 'x 80-110, y 185-220' })
    // Making room leaves one across that point as it is.
    expect(view(applied(s, trimItems(s, ['b'], 'end', 10, o)))).toEqual({ V1: 'a 0-100, b 100-210, c 210-310', C1: 'x 80-110, y 185-230' })
    expect(view(applied(s, insertGap(s, 100, 10))).C1).toBe('x 80-110, y 195-240')
  })
  it('several cuts out of one', () => {
    const s = sequence(track('V1', 'video', [clip('a', 0, 50), clip('b', 50, 70), clip('c', 70, 90), clip('d', 90, 100), clip('e', 100, 150)]), track('C1', 'caption', [cap('x', 60, 120)]))
    expect(view(applied(s, rippleDelete(s, ['b', 'd'])))).toEqual({ V1: 'a 0-50, c 50-70, e 70-120', C1: 'x 50-90' })
  })
  it('something else in the way: they lose only what really closes', () => {
    const s = sequence(track('V1', 'video', abc), track('V2', 'video', [clip('t', 90, 160), clip('u', 200, 220)]), track('C1', 'caption', [cap('x', 80, 180), cap('y', 180, 230)]))
    const p = rippleDelete(s, ['b'])
    expect(p.stopped).toMatchObject({ track: 'V2', held: { tracks: ['V2'] } })
    expect(view(applied(s, p))).toEqual({ V1: 'a 0-100, c 160-260', V2: 't 90-160, u 160-180', C1: 'x 80-160, y 160-190' })
  })
  it('a track of them that is locked or does not follow cuts stays as it is', () => {
    const x = () => [cap(`x${Math.random()}`, 80, 130)]
    const s = sequence(track('V1', 'video', abc), track('C1', 'caption', x(), { locked: true }), track('C2', 'caption', x(), { ripple: false }))
    const after = applied(s, rippleDelete(s, ['b']))
    expect(after.tracks.slice(1)).toEqual(s.tracks.slice(1))
  })
  it('the one the edit is made on is left as the edit makes it', () => {
    const s = sequence(track('V1', 'video', [clip('a', 0, 20), clip('b', 20, 40)]), track('C1', 'caption', [cap('x', 5, 22), cap('y', 22, 40)]))
    expect(view(applied(s, trimItems(s, ['a', 'x'], 'end', -5, { ripple: true, ...src })))).toEqual({ V1: 'a 0-15, b 15-35', C1: 'x 5-17, y 17-35' })
  })
})

describe('what holds a ripple up', () => {
  const abc = [clip('a', 0, 10), clip('b', 10, 20), clip('c', 20, 30)]
  const seq = sequence(
    track('V1', 'video', abc),
    track('V2', 'video', [clip('t', 5, 14), clip('u', 24, 28)]),
    track('A1', 'audio', [clip('r', 0, 25)]),
    track('A2', 'audio', [clip('s', 12, 18), clip('w', 20, 30)]),
    track('A3', 'audio', [clip('song', 0, 17, { asset: 'song' }), clip('more', 22, 40, { asset: 'song' })]),
    track('A4', 'audio', [clip('k', 12, 18), clip('l', 20, 30)], { locked: true }),
  )
  it('is every track that does, not only the first', () => {
    const p = rippleDelete(seq, ['b'])
    expect(p.stopped).toEqual({ why: 'collision', track: 'A2', held: { tracks: ['A2', 'A3'], linked: [] } })
    expect(view(applied(seq, p))).toMatchObject({ V1: 'a 0-10, c 18-28', V2: 't 5-14, u 22-26', A2: 's 12-18, w 18-28', A3: 'song 0-17, more 20-38' })
  })
  /** The first plan, then as if those tracks had not followed cuts from the start. */
  const without = (seq: Sequence, plan: (s: Sequence) => Plan) => {
    const first = plan(seq)
    const now = applied(seq, first)
    const out = new Set(first.stopped!.held!.tracks)
    const off = { ...seq, tracks: seq.tracks.map((t) => (out.has(t.id) ? { ...t, ripple: false as const } : t)) }
    const all = plan(off)
    expect(all.stopped).toBeUndefined()
    const target = applied(off, all)
    const rest = rippleOn(now, target)
    expect(view(applied(now, rest))).toEqual(view(target))
    expect(marks(applied(now, rest))).toEqual(marks(target))
    return { first: view(now), then: view(target), rest }
  }
  it('goes on without them, as if they had stayed out of it from the start', () => {
    const s = marked(sequence(...seq.tracks, track('C1', 'caption', [cap('x', 2, 16), cap('y', 16, 21), cap('z', 21, 40)])), 5, 15, 25)
    const { first, then, rest } = without(s, (x) => rippleDelete(x, ['b']))
    expect(first).toMatchObject({ V1: 'a 0-10, c 18-28', C1: 'x 2-16, z 19-38' })
    expect(then).toMatchObject({ V1: 'a 0-10, c 10-20', V2: 't 5-14, u 14-18', A1: 'r 0-25', A2: 's 12-18, w 20-30', A3: 'song 0-17, more 22-40', C1: 'x 2-10, z 11-30' })
    expect(rest.ops.every((o) => ['moveItem', 'trimItem', 'deleteItem', 'setMarker'].includes(o.op))).toBe(true)
  })
  it('closes no more than was asked', () => {
    // The gap of 10 that was there before stays.
    const s = sequence(track('V1', 'video', [clip('a', 0, 20), clip('b', 30, 40)]), track('A1', 'audio', [clip('r', 0, 28), clip('q', 30, 35)]))
    const { first, then } = without(s, (x) => trimItems(x, ['a'], 'end', -6, { ripple: true, ...src }))
    expect(first).toEqual({ V1: 'a 0-14, b 28-38', A1: 'r 0-28, q 28-33' })
    expect(then).toEqual({ V1: 'a 0-14, b 24-34', A1: 'r 0-28, q 30-35' })
  })
  it('several gaps, each held up by its own track', () => {
    const s = sequence(track('V1', 'video', [...abc, clip('d', 30, 40), clip('e', 40, 50)]), track('A1', 'audio', [clip('r', 5, 35), clip('q', 40, 45)]), track('A2', 'audio', [clip('m', 0, 12), clip('n', 20, 30)]))
    expect(rippleDelete(s, ['b', 'd']).stopped!.held).toEqual({ tracks: ['A1', 'A2'], linked: [] })
    expect(without(s, (x) => rippleDelete(x, ['b', 'd'])).then.V1).toBe('a 0-10, c 10-20, e 20-30')
  })
  it('tells apart what is linked to the clip the edit is made on: that should go along', () => {
    const p1 = pair('b', 10, 20)
    const s = sequence(track('V1', 'video', [abc[0]!, p1.v, abc[2]!]), track('A1', 'audio', [p1.a, clip('n', 20, 30)]), track('A2', 'audio', [clip('r', 0, 14), clip('q', 20, 25)]))
    const p = trimItems(s, ['vb'], 'end', -8, { ripple: true, ...src })
    expect(p.stopped).toMatchObject({ track: 'A1', held: { tracks: ['A2'], linked: ['A1'] } })
  })
  it('a closed gap says so too', () => {
    const s = sequence(track('V1', 'video', [clip('a', 0, 10), clip('b', 20, 30)]), track('A1', 'audio', [clip('r', 5, 17), clip('q', 20, 25)]))
    expect(closeGap(s, 'V1', 12).stopped!.held).toEqual({ tracks: ['A1'], linked: [] })
  })
})

describe('a clip and its sound that begin or end apart (J and L cuts)', () => {
  /** V1: a, b, c. A1: their sounds; the sound of b begins at `cut`, with the picture at 100. */
  const talk = (cut: number, more = true) =>
    sequence(
      track('V1', 'video', [clip('a', 0, 100, { link: 'la', audio: false }), clip('b', 100, 200, { link: 'lb', in: 300, audio: false }), ...(more ? [clip('c', 200, 260, { link: 'lc', audio: false })] : [])]),
      track('A1', 'audio', [clip('as', 0, cut, { link: 'la' }), clip('bs', cut, 200, { link: 'lb', in: 200 + cut }), ...(more ? [clip('cs', 200, 260, { link: 'lc' })] : [])]),
    )
  const sync = (seq: Sequence) => ['b', 'c'].filter((id) => seq.tracks.some((t) => t.items.some((i) => i.id === id))).map((id) => drift(seq, id))
  const both = ['a', 'as']
  it('ripple delete: the next clip keeps its sound, and the frames that stay open are said', () => {
    for (const more of [true, false]) {
      const p = rippleDelete(talk(90, more), both)
      expect(view(applied(talk(90, more), p))).toMatchObject({ V1: more ? 'b 10-110, c 110-170' : 'b 10-110', A1: more ? 'bs 0-110, cs 110-170' : 'bs 0-110' })
      expect(p.stopped).toEqual({ why: 'collision', track: 'A1' })
    }
  })
  it('ripple delete: a sound that begins after its picture leaves no black', () => {
    for (const more of [true, false]) {
      const p = rippleDelete(talk(110, more), both)
      expect(view(applied(talk(110, more), p)).V1).toBe(more ? 'b 0-100, c 100-160' : 'b 0-100')
      expect(sync(applied(talk(110, more), p))).toEqual(more ? [0, 0] : [0])
      expect(p.stopped).toBeUndefined()
    }
  })
  it('in the middle of a video: closes to the last frame when the cuts lie alike, else says what stays open', () => {
    const seq = (cut: number) =>
      sequence(
        track('V1', 'video', [clip('z', 0, 50), clip('a', 50, 100, { link: 'la' }), clip('b', 100, 200, { link: 'lb', in: 300 })]),
        track('A1', 'audio', [clip('zs', 0, 45), clip('as', 45, cut, { link: 'la' }), clip('bs', cut, 200, { link: 'lb', in: 200 + cut })]),
      )
    const even = rippleDelete(seq(95), both)
    expect(even.stopped).toBeUndefined()
    expect(view(applied(seq(95), even))).toMatchObject({ V1: 'z 0-50, b 50-150', A1: 'zs 0-45, bs 45-150' })
    const p = rippleDelete(seq(90), both)
    expect(p.stopped).toEqual({ why: 'collision', track: 'A1' })
    expect(view(applied(seq(90), p))).toMatchObject({ V1: 'z 0-50, b 55-155', A1: 'zs 0-45, bs 45-155' })
  })
  it('the sound of the next clip goes along where there is room, though it begins in the gap', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 50, 150), clip('b', 150, 250, { link: 'l', in: 300 })]), track('A1', 'audio', [clip('bs', 140, 250, { link: 'l', in: 290 })]))
    const p = rippleDelete(seq, ['a'])
    expect(p.stopped).toBeUndefined()
    expect(view(applied(seq, p))).toMatchObject({ V1: 'b 50-150', A1: 'bs 40-150' })
    // Closing it to frame 0: the sound gets there first.
    const next = applied(seq, p)
    expect(closeGap(next, 'V1', 0).stopped).toEqual({ why: 'collision', track: 'A1' })
    expect(view(applied(next, closeGap(next, 'V1', 0)))).toMatchObject({ V1: 'b 10-110', A1: 'bs 0-110' })
  })
  it('one half deleted or trimmed: the other holds the next pair back, and is said to belong to it', () => {
    const p = rippleDelete(talk(90), ['a'])
    expect(p).toEqual({ ops: [{ op: 'deleteItem', sequence: 'q1', item: 'a', expect: 1 }], stopped: { why: 'collision', track: 'A1', held: { tracks: [], linked: ['A1'] } } })
    expect(sync(applied(talk(90), trimItems(talk(90), ['a'], 'end', -10, { ripple: true, sourceFrames })))).toEqual([0, 0])
  })
  it('a gap at the picture cut takes the sound of the next clip along', () => {
    for (const cut of [90, 100, 110]) {
      const p = insertGap(talk(cut), 100, 30)
      expect(p.stopped).toBeUndefined()
      expect(view(applied(talk(cut), p))).toMatchObject({ V1: 'a 0-100, b 130-230, c 230-290', A1: `as 0-${cut}, bs ${cut + 30}-230, cs 230-290` })
    }
  })
  it('a gap in a picture leaves its sound with it, though that begins there', () => {
    const p = insertGap(talk(110), 105, 30)
    expect(view(applied(talk(110), p))).toMatchObject({ V1: 'a 0-100, b 100-200, c 230-290', A1: 'as 0-110, bs 110-200, cs 230-290' })
  })
  it('an end trimmed out by one half pushes both of the next on', () => {
    const p = trimItems(talk(90), ['a'], 'end', 10, { ripple: true, sourceFrames })
    expect(view(applied(talk(90), p))).toMatchObject({ V1: 'a 0-110, b 110-210, c 210-270', A1: 'as 0-90, bs 100-210, cs 210-270' })
    const l = trimItems(talk(110), ['as'], 'end', 10, { ripple: true, sourceFrames })
    expect(sync(applied(talk(110), l))).toEqual([0, 0])
  })
  it('a gap opened where a sound would then lie on another: it stays, and that is told', () => {
    const seq = sequence(track('V1', 'video', [clip('b', 100, 200, { link: 'l', in: 300 })]), track('A1', 'audio', [clip('bs', 60, 80, { link: 'l', in: 260 }), clip('q', 85, 99)]))
    const p = insertGap(seq, 100, 10)
    expect(p.stopped).toEqual({ why: 'drifted', track: 'A1' })
    expect(view(applied(seq, p))).toMatchObject({ V1: 'b 110-210', A1: 'bs 60-80, q 85-99' })
  })
})

describe('a track that does not follow cuts (ripple: false)', () => {
  const stays = { ripple: false } as const
  const [p, q] = [pair('1', 10, 20), pair('2', 20, 30)]
  const song = clip('song', 0, 25, { asset: 'song' })
  const next = clip('next', 25, 60, { asset: 'song' })
  const seq = marked(sequence(track('V1', 'video', [clip('a', 0, 10), p.v, q.v]), track('V2', 'video', [clip('t', 32, 35)]), track('M', 'audio', [song, next], stays)), 5, 20, 33)
  const music = 'song 0-25, next 25-60'

  it('ripple delete: the music neither moves nor holds it up', () => {
    const plan = rippleDelete(seq, ['v1'])
    expect(plan.stopped).toBeUndefined()
    const after = applied(seq, plan)
    expect(view(after)).toEqual({ V1: 'a 0-10, v2 10-20', V2: 't 22-25', M: music })
    expect(marks(after)).toEqual([5, 10, 23])
  })
  it('a ripple trim of an end, in and out', () => {
    const go = (d: number) => trimItems(seq, ['v1'], 'end', d, { ripple: true, ...src })
    expect(go(-4).stopped).toBeUndefined()
    expect(view(applied(seq, go(-4)))).toEqual({ V1: 'a 0-10, v1 10-16, v2 16-26', V2: 't 28-31', M: music })
    expect(marks(applied(seq, go(-4)))).toEqual([5, 16, 29])
    expect(view(applied(seq, go(4)))).toEqual({ V1: 'a 0-10, v1 10-24, v2 24-34', V2: 't 36-39', M: music })
    expect(marks(applied(seq, go(4)))).toEqual([5, 24, 37])
  })
  it('a ripple trim of a start, in and out', () => {
    const go = (d: number) => trimItems(seq, ['v1'], 'start', d, { ripple: true, ...src })
    expect(go(4).stopped).toBeUndefined()
    expect(view(applied(seq, go(4)))).toEqual({ V1: 'a 0-10, v1 10-16, v2 16-26', V2: 't 28-31', M: music })
    expect(view(applied(seq, go(-4)))).toEqual({ V1: 'a 0-10, v1 10-24, v2 24-34', V2: 't 36-39', M: music })
  })
  it('a trim on such a track itself ripples it and the tracks that follow', () => {
    const plan = trimItems(seq, ['song'], 'end', -3, { ripple: true, ...src })
    expect(plan.stopped).toBeUndefined()
    expect(view(applied(seq, plan))).toEqual({ V1: 'a 0-10, v1 10-20, v2 20-30', V2: 't 29-32', M: 'song 0-22, next 22-57' })
  })
  it('a ripple trim keeps the linked sounds there in step, and leaves the partner of the trimmed clip', () => {
    const two = sequence(track('V1', 'video', [p.v, q.v]), track('A1', 'audio', [p.a, q.a], stays))
    // Longer: there is room for the later sound. Shorter: the sound of the trimmed clip is in its way.
    const out = trimItems(two, ['v1'], 'end', 5, { ripple: true, ...src })
    expect(out.stopped).toBeUndefined()
    expect(view(applied(two, out))).toEqual({ V1: 'v1 10-25, v2 25-35', A1: 'a1 10-20, a2 25-35' })
    const inward = trimItems(two, ['v1'], 'end', -5, { ripple: true, ...src })
    expect(inward.stopped).toEqual({ why: 'drifted', track: 'A1' })
    expect(view(applied(two, inward))).toEqual({ V1: 'v1 10-15, v2 15-25', A1: 'a1 10-20, a2 20-30' })
    expect(drift(applied(two, inward), 'a2')).toBe(5)
    // Opened at its start: the clip keeps its place, so its sound does too.
    expect(view(applied(two, trimItems(two, ['v1'], 'start', -5, { ripple: true, ...src })))).toEqual({ V1: 'v1 10-25, v2 25-35', A1: 'a1 10-20, a2 25-35' })
  })
  it('changing places with the neighbours: other clips there stay, a linked sound goes along as ever', () => {
    const two = sequence(track('V1', 'video', [p.v, q.v]), track('A1', 'audio', [clip('w', 0, 5), p.a, q.a, clip('z', 30, 40)], stays))
    const plan = reorderItem(two, 'v2', 8)
    expect(plan.stopped).toBeUndefined()
    expect(view(applied(two, plan))).toEqual({ V1: 'v2 10-20, v1 20-30', A1: 'w 0-5, a2 10-20, a1 20-30, z 30-40' })
  })
  it('a move is no ripple: it takes what is named, and only that', () => {
    expect(view(applied(seq, moveItems(seq, ['next'], { delta: 5, trackDelta: 0 }))).M).toBe('song 0-25, next 30-65')
  })
})

describe('markers follow a ripple', () => {
  const abc = track('V1', 'video', [clip('a', 0, 10), clip('b', 10, 20), clip('c', 20, 30)])
  // Review comments go exactly where markers do, in every one of these.
  const after = (seq: Sequence, frames: number[], plan: (s: Sequence) => { ops: Op[] }): number[] => {
    const s = commented(marked(seq, ...frames), ...frames)
    const now = applied(s, plan(s))
    expect(notes(now)).toEqual(marks(now))
    return marks(now)
  }
  it('rippleDelete: from the end of the gap on they move with the items, inside it they go to its start', () => {
    expect(after(sequence(abc), [0, 9, 10, 13, 19, 20, 25, 500], (s) => rippleDelete(s, ['b']))).toEqual([0, 9, 10, 10, 10, 10, 15, 490])
  })
  it('keep all but their frame', () => {
    const s = marked(sequence(abc), 25, 26)
    const p = rippleDelete(s, ['b'])
    expect(applied(s, p).markers).toEqual(s.markers.map((m) => ({ ...m, at: m.at - 10 })))
    expect(p.ops.filter((o) => o.op === 'setMarker')).toEqual([15, 16].map((at, i) => ({ op: 'setMarker', sequence: 'q1', marker: `m${i}`, patch: { at } })))
  })
  it('comments keep all but their frame, whatever their status, and come after the markers', () => {
    const s = commented(marked(sequence(abc), 25), 25, 26, 5)
    const p = rippleDelete(s, ['b'])
    expect(applied(s, p).comments).toEqual(s.comments.map((c) => ({ ...c, at: c.at === 5 ? 5 : c.at - 10 })))
    expect(p.ops.slice(-3)).toEqual([
      { op: 'setMarker', sequence: 'q1', marker: 'm0', patch: { at: 15 } },
      { op: 'setComment', sequence: 'q1', comment: 'n0', patch: { at: 15 } },
      { op: 'setComment', sequence: 'q1', comment: 'n1', patch: { at: 16 } },
    ])
  })
  it('rippleDelete: several gaps', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 0, 10), clip('b', 10, 20), clip('c', 20, 25), clip('d', 25, 30), clip('e', 30, 40)]))
    expect(after(seq, [5, 15, 22, 27, 30, 35], (s) => rippleDelete(s, ['b', 'd']))).toEqual([5, 10, 12, 15, 15, 20])
  })
  it('rippleDelete: they move as far as the items do when something is in the way', () => {
    const seq = sequence(abc, track('V2', 'video', [clip('t', 8, 16), clip('u', 20, 25)]))
    expect(after(seq, [12, 16, 18, 20, 25], (s) => rippleDelete(s, ['b']))).toEqual([12, 16, 16, 16, 21])
  })
  it('rippleDelete: not at all when nothing can close', () => {
    const seq = sequence(abc, track('V2', 'video', [clip('x', 12, 20), clip('y', 20, 24)]))
    expect(after(seq, [12, 20, 25], (s) => rippleDelete(s, ['b']))).toEqual([12, 20, 25])
  })
  it('move when no item does: after the last one, and past a locked track', () => {
    expect(after(sequence(abc), [25, 30, 40], (s) => rippleDelete(s, ['c']))).toEqual([20, 20, 30])
    const seq = sequence(abc, track('L', 'audio', [clip('k', 20, 30)], { locked: true }))
    expect(after(seq, [30], (s) => rippleDelete(s, ['b', 'k']))).toEqual([20])
  })
  it('stay when only locked items were to go', () => {
    const seq = sequence(track('L', 'audio', [clip('k', 20, 30)], { locked: true }))
    expect(after(seq, [30], (s) => rippleDelete(s, ['k']))).toEqual([30])
  })
  it('closeGap', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 5, 10), clip('b', 20, 30)]), track('V2', 'video', [clip('t', 12, 16), clip('u', 22, 25)]))
    expect(after(seq, [0, 3, 5, 40], (s) => closeGap(s, 'V1', 2))).toEqual([0, 0, 0, 35])
    expect(after(seq, [9, 12, 15, 20, 40], (s) => closeGap(s, 'V1', 10))).toEqual([9, 12, 14, 14, 34])
    expect(after(seq, [40], (s) => closeGap(s, 'V1', 30))).toEqual([40])
  })
  it('insertGap: over all tracks, not on named ones', () => {
    const seq = sequence(abc)
    expect(after(seq, [9, 10, 40], (s) => insertGap(s, 10, 7))).toEqual([9, 17, 47])
    expect(after(seq, [9, 10, 40], (s) => insertGap(s, 10, 7, { tracks: ['V1'] }))).toEqual([9, 10, 40])
    expect(after(seq, [40], (s) => insertGap(s, 35, 7))).toEqual([47])
  })
  it('trimItems with ripple', () => {
    const trim = (edge: 'start' | 'end', delta: number, frames: number[], seq = sequence(abc), ids = ['b']) => after(seq, frames, (s) => trimItems(s, ids, edge, delta, { ripple: true, ...src }))
    expect(trim('end', -4, [10, 15, 16, 18, 20, 25])).toEqual([10, 15, 16, 16, 16, 21])
    expect(trim('end', 4, [10, 19, 20, 25])).toEqual([10, 19, 24, 29])
    // A start moved in takes the first frames away, one moved out puts frames before them.
    expect(trim('start', 4, [9, 10, 12, 14, 18, 25])).toEqual([9, 10, 10, 10, 14, 21])
    expect(trim('start', -4, [9, 10, 18, 25])).toEqual([9, 14, 22, 29])
    const tight = sequence(abc, track('V2', 'video', [clip('x', 12, 18), clip('y', 21, 24)]))
    expect(trim('end', -5, [16, 18, 20, 25], tight)).toEqual([16, 17, 17, 22])
    // Two gaps that lie over each other: the second closes, which leaves the first no room.
    const over = sequence(track('V1', 'video', [clip('p', 0, 30)]), track('V2', 'video', [clip('z', 0, 1), clip('q', 1, 20)]))
    expect(trim('start', 10, [0, 5, 15, 30], over, ['p', 'q'])).toEqual([0, 1, 5, 20])
  })
  it('stay for all that is no ripple', () => {
    const at = [0, 12, 25, 50]
    const seq = sequence(abc)
    expect(after(seq, at, (s) => trimItems(s, ['b'], 'end', -4, { ripple: false, ...src }))).toEqual(at)
    expect(after(seq, at, (s) => moveItems(s, ['a', 'b', 'c'], { delta: 5, trackDelta: 0 }))).toEqual(at)
    expect(after(seq, at, (s) => reorderItem(s, 'a', 30))).toEqual(at)
    expect(after(seq, at, (s) => pasteItems(s, copyItems(s, ['b']), 12))).toEqual(at)
    expect(after(seq, at, (s) => duplicateItems(s, ['b']))).toEqual(at)
  })
})
