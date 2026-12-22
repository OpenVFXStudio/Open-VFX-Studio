// The keyframe graph's plans (src/graph/plan.ts, values.ts, geometry.ts; pro editor, stage 5): keys in, keys out.
import { describe, expect, it } from 'vitest'
import { applyOps, valueAt, type ClipItem, type Key, type Keyed, type Sequence } from '@ovs/project'
import { boxed, curvePath, fitSpan, grips, handleAt, lineAt, scrolled, shownAt, ticks, yOf, zoomed, type Plot } from '../src/graph/geometry'
import { addKey, copyKeys, curveShown, deleteKeys, handlesAt, moveKeys, pasteKeys, room, segmentsFor, setCurve, setHandle, setValue, type Planned } from '../src/graph/plan'
import { changeOps, linesOf, partsOf, type Line } from '../src/graph/values'
import { en } from '../src/i18n/en'
import { buildFixture } from './fixtures'

const ALL = { picture: true, sound: true, speed: true }
const clip = (more: Partial<ClipItem> = {}): ClipItem => ({ id: 'c', type: 'clip', start: 100, version: 1, asset: 'a', in: 30, out: 130, volumeDb: 0, transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }, ...more }) as ClipItem
const T = clip().transform
const keys = (...k: Key[]): Keyed => ({ keys: k })
const lines = (c: ClipItem) => linesOf(c, ALL, en)
const line = (c: ClipItem, id: string): Line => lines(c).find((l) => l.id === id)!
const moved = (p: Planned, id: string) => (p.changes.get(id) as { keys: Key[] }).keys

describe('the values of an item', () => {
  it('lists what can carry keys, in its own units, at its own times', () => {
    const c = clip({ transform: { ...T, opacity: keys({ f: 40, v: 0 }, { f: 60, v: 1 }) } })
    const l = line(c, 'transform.opacity')
    expect(l).toMatchObject({ label: 'Opacity', unit: 'percent', factor: 100, lo: 0, hi: 1 })
    expect(l.at(40)).toBe(110)
    expect(l.key(110)).toBe(40)
    expect(lines(c).map((x) => x.id)).toEqual(expect.arrayContaining(['transform.x', 'color.exposure', 'volumeDb', 'speed']))
    expect(linesOf(c, { picture: false, sound: true, speed: false }, en).map((x) => x.id)).toEqual(['volumeDb'])
  })
  it('knows what a sound, a still and a caption have', () => {
    expect(partsOf(clip(), { kind: 'audio', hasAudio: true })).toEqual({ picture: false, sound: true, speed: true })
    expect(partsOf(clip(), { kind: 'image' })).toEqual({ picture: true, sound: false, speed: false })
    expect(partsOf({ id: 'x', type: 'caption', start: 0, version: 1, duration: 9, text: 'a', style: 'b' } as never, undefined)).toBeNull()
  })
  it("writes changes of several values as one edit, a page effect's setting too", () => {
    const { sequences, seqId } = buildFixture()
    const seq = sequences.get(seqId)!
    const effects = [{ id: 'fx1', effect: 'effects/glow.html', on: true, settings: { amount: keys({ f: 30, v: 1 }), tint: '#ffffff' } }]
    const c = clip({ id: 'clipA', effects } as never)
    const ops = changeOps(seq, c, new Map<string, Keyed>([['transform.x', 5], ['color.contrast', 0.5], ['fx.fx1.amount', 2]]))
    expect(ops).toEqual([{ op: 'setItem', sequence: seqId, item: 'clipA', expect: 1, patch: { transform: { x: 5 }, color: { contrast: 0.5 }, effects: [{ ...effects[0], settings: { amount: 2, tint: '#ffffff' } }] } }])
    expect(changeOps(seq, c, new Map())).toEqual([])
  })
  it('a speed change goes through the clip-speed rules and applies', () => {
    const { project, sequences, seqId } = buildFixture()
    const seq = sequences.get(seqId)!
    const c = seq.tracks[0]!.items[0] as ClipItem
    const [op] = changeOps(seq, c, new Map([['speed', keys({ f: 0, v: 1 }, { f: 50, v: 2 })]]))
    expect(op).toMatchObject({ op: 'setItem', patch: { speed: keys({ f: 0, v: 1 }, { f: 50, v: 2 }) } })
    const after = applyOps({ project, sequences }, [op!], { kind: 'human', name: 'user' }, new Map() as never)
    expect(after.ok).toBe(true)
  })
})

describe('moving keys', () => {
  const c = clip({ transform: { ...T, x: keys({ f: 40, v: 0 }, { f: 60, v: 10 }, { f: 80, v: 20 }), opacity: keys({ f: 50, v: 0.5 }, { f: 90, v: 1 }) } })
  it('moves them in time and value, keeps the rest', () => {
    const p = moveKeys(lines(c), { 'transform.x': [60] }, 5, () => 3)
    expect(moved(p, 'transform.x')).toEqual([{ f: 40, v: 0 }, { f: 65, v: 13 }, { f: 80, v: 20 }])
    expect(p.picked).toEqual({ 'transform.x': [65] })
  })
  it('never passes or lands on a key that stays; keys of several values go together', () => {
    expect(moved(moveKeys(lines(c), { 'transform.x': [60] }, 500), 'transform.x').map((k) => k.f)).toEqual([40, 79, 80])
    expect(moved(moveKeys(lines(c), { 'transform.x': [60] }, -500), 'transform.x').map((k) => k.f)).toEqual([40, 41, 80])
    expect(room(lines(c), { 'transform.x': [60], 'transform.opacity': [50] })).toEqual({ min: -19, max: 19 })
    const both = moveKeys(lines(c), { 'transform.x': [80], 'transform.opacity': [50] }, 60)
    expect(moved(both, 'transform.x').map((k) => k.f)).toEqual([40, 60, 119])
    expect(moved(both, 'transform.opacity').map((k) => k.f)).toEqual([89, 90])
  })
  it('stops at what the value may be, the keys keeping their distances', () => {
    const p = moveKeys(lines(c), { 'transform.opacity': [50, 90] }, 0, () => -0.8)
    expect(moved(p, 'transform.opacity')).toEqual([{ f: 50, v: 0 }, { f: 90, v: 0.5 }])
    expect(moveKeys(lines(c), { 'transform.opacity': [50, 90] }, 0, () => 1).changes.size).toBe(0)
  })
  it('follows a slowed and a reversed clip', () => {
    const slow = clip({ in: 0, out: 50, speed: 0.5, speedFrom: 0, duration: 100, transform: { ...T, x: keys({ f: 10, v: 0 }, { f: 12, v: 1 }) } } as never)
    // Two timeline frames a key time.
    expect(moved(moveKeys(lines(slow), { 'transform.x': [12] }, 10), 'transform.x').map((k) => k.f)).toEqual([10, 17])
    expect(moved(moveKeys(lines(slow), { 'transform.x': [12] }, -3), 'transform.x').map((k) => k.f)).toEqual([10, 11])
    const back = clip({ in: 0, out: 100, speed: -1, speedFrom: 100, duration: 100, transform: { ...T, x: keys({ f: 10, v: 0 }, { f: 30, v: 1 }) } } as never)
    const p = moveKeys(lines(back), { 'transform.x': [10] }, -5)
    expect(moved(p, 'transform.x').map((k) => k.f)).toEqual([15, 30])
  })
})

describe('adding, deleting and setting keys', () => {
  const x = keys({ f: 40, v: 0, ease: 'in' }, { f: 80, v: 10 })
  const c = clip({ transform: { ...T, x } })
  it('a key on the curve leaves the motion as it was', () => {
    const p = addKey(line(c, 'transform.x'), 120)
    const next = p.changes.get('transform.x')!
    expect(p.picked).toEqual({ 'transform.x': [50] })
    for (let f = 40; f <= 80; f++) expect(valueAt(next, f)).toBeCloseTo(valueAt(x, f), 6)
  })
  it('a key at a value goes there, held to what it may be', () => {
    expect(addKey(line(c, 'transform.opacity'), 110, 3).changes.get('transform.opacity')).toEqual(keys({ f: 40, v: 1 }))
  })
  it('the last key taken away leaves its number', () => {
    expect(deleteKeys(lines(c), { 'transform.x': [40, 80] }).changes.get('transform.x')).toBe(10)
    expect(moved(setValue(lines(c), { 'transform.x': [80] }, 7), 'transform.x')[1]).toMatchObject({ v: 7 })
  })
})

describe('curves and handles', () => {
  const c = clip({ transform: { ...T, x: keys({ f: 40, v: 0 }, { f: 60, v: 10 }, { f: 80, v: 0 }) } })
  const l = line(c, 'transform.x')
  const none = () => null
  it('a named curve goes on the segments between the picked keys, else on from the picked one', () => {
    expect(segmentsFor(l, [40, 60], null)).toEqual([0])
    expect(segmentsFor(l, [40, 60, 80], null)).toEqual([0, 1])
    expect(segmentsFor(l, [60], null)).toEqual([1])
    expect(segmentsFor(l, [80], null)).toEqual([1])
    expect(segmentsFor(l, undefined, 45)).toEqual([0])
    expect(segmentsFor(l, undefined, 200)).toEqual([])
    const p = setCurve([l], { 'transform.x': [40] }, 'overshoot', none)
    const next = { ...l, keyed: p.changes.get('transform.x')! }
    expect(curveShown([next], { 'transform.x': [40] }, none)).toBe('overshoot')
    expect(curveShown([next], { 'transform.x': [40, 60, 80] }, none)).toBe('custom')
    expect(Math.max(...Array.from({ length: 20 }, (_, n) => valueAt(next.keyed, 40 + n)))).toBeGreaterThan(10.5)
  })
  it('a curve that may not leave its range does not', () => {
    const o = clip({ transform: { ...T, opacity: keys({ f: 40, v: 0 }, { f: 60, v: 1 }) } })
    const next = setCurve(lines(o), { 'transform.opacity': [40] }, 'overshoot', none).changes.get('transform.opacity')!
    for (let f = 40; f <= 60; f += 0.5) expect(valueAt(next, f)).toBeLessThanOrEqual(1)
  })
  it('a dragged handle makes its segment a curve and leaves the other as it was', () => {
    const p = setHandle(l, 60, 'out', { x: 0.5, v: 4 })
    expect(moved(p, 'transform.x')).toEqual([{ f: 40, v: 0 }, { f: 60, v: 10, ease: 'bezier', out: { x: 0.5, v: 4 } }, { f: 80, v: 0, in: { x: 1 / 3, v: 10 / 3 } }])
  })
  it('two handles in one line turn together, and apart with Alt', () => {
    const smooth = { ...l, keyed: setCurve([l], { 'transform.x': [40, 60, 80] }, 'smooth', none).changes.get('transform.x')! }
    const both = moved(setHandle(smooth, 60, 'out', { x: 0.5, v: 5 }), 'transform.x')[1]!
    // 5 over 10 frames is half a value a frame; the other handle reaches 0.42 × 20 frames back.
    expect(both.in!.v).toBeCloseTo(-0.5 * 0.42 * 20, 9)
    expect(moved(setHandle(smooth, 60, 'out', { x: 0.5, v: 5 }, true), 'transform.x')[1]!.in).toEqual({ x: 0.42, v: 0 })
  })
  it('a held segment has no handles; the ends have one', () => {
    const h = line(clip({ transform: { ...T, x: keys({ f: 40, v: 0, ease: 'hold' }, { f: 60, v: 10 }, { f: 80, v: 0 }) } }), 'transform.x')
    expect(handlesAt(h, 40)).toEqual([])
    expect(handlesAt(h, 60).map((x) => x.side)).toEqual(['out'])
    expect(handlesAt(h, 80).map((x) => x.side)).toEqual(['in'])
  })
})

describe('copying keys between clips', () => {
  const from = clip({ transform: { ...T, x: keys({ f: 40, v: 0, ease: 'bezier', out: { x: 0.1, v: 0 } }, { f: 60, v: 10, in: { x: 0.9, v: 0 } }), opacity: keys({ f: 50, v: 0 }) } })
  const to = clip({ id: 'd', start: 500, in: 0, out: 100, transform: { ...T, x: keys({ f: 5, v: 1 }, { f: 30, v: 2 }, { f: 90, v: 3 }) } })
  it('puts them at the same distances, in place of the keys between', () => {
    const got = copyKeys(lines(from), 100)!
    expect(got.from).toBe(10)
    const p = pasteKeys(lines(to), got, 520)
    expect(moved(p, 'transform.x')).toEqual([{ f: 5, v: 1 }, { f: 20, v: 0, ease: 'bezier', out: { x: 0.1, v: 0 } }, { f: 40, v: 10, in: { x: 0.9, v: 0 } }, { f: 90, v: 3 }])
    expect(moved(p, 'transform.opacity')).toEqual([{ f: 30, v: 0 }])
    expect(copyKeys(lines(clip()), 100)).toBeNull()
  })
  it('only the picked ones; a value the other clip has not is left out', () => {
    const got = copyKeys(lines(from), 100, { 'transform.opacity': [50] })!
    expect(got.lines.map((x) => x.id)).toEqual(['transform.opacity'])
    expect(pasteKeys(linesOf(to, { picture: false, sound: true, speed: false }, en), got, 500).changes.size).toBe(0)
  })
  it('plays the same on a reversed clip', () => {
    const back = clip({ id: 'r', start: 0, in: 0, out: 100, speed: -1, speedFrom: 100, duration: 100 } as never)
    const got = copyKeys(lines(from), 100)!
    const l = line(back, 'transform.x')
    const next = pasteKeys(lines(back), got, 10).changes.get('transform.x')!
    const src = line(from, 'transform.x')
    for (let t = 0; t <= 20; t++) expect(valueAt(next, l.key(10 + t))).toBeCloseTo(valueAt(src.keyed, src.key(110 + t)), 6)
    // And back again.
    const again = copyKeys(lines({ ...back, transform: { ...T, x: next } }), 0)!
    expect(again.lines[0]!.keys.map((k) => k.t)).toEqual([0, 20])
    expect(again.lines[0]!.keys[0]!.key).toMatchObject({ ease: 'bezier', out: { x: 0.1, v: 0 } })
  })
})

describe('the graph’s measures', () => {
  const c = clip({ transform: { ...T, x: keys({ f: 40, v: 0, ease: 'bezier', out: { x: 0.5, v: 0 } }, { f: 60, v: 100, in: { x: 0.5, v: 0 } }) } })
  const l = line(c, 'transform.x')
  const p: Plot = { view: { startFrame: 100, framesPerPx: 0.1, scrollY: 0 }, w: 400, h: 132, spans: { px: { lo: 0, hi: 100 } } }
  it('fits what is there, with room around one value', () => {
    expect(fitSpan([l])).toEqual({ lo: 0, hi: 100 })
    expect(fitSpan([line(c, 'transform.rotation')])).toEqual({ lo: -5, hi: 5 })
    expect(shownAt({ lo: 0, hi: 100 }, 132, yOf({ lo: 0, hi: 100 }, 132, 37))).toBeCloseTo(37)
    expect(scrolled({ lo: 0, hi: 100 }, 132, 10)).toEqual({ lo: -10, hi: 90 })
    const z = zoomed({ lo: 0, hi: 100 }, 132, 2, 66)
    expect([z.lo, z.hi]).toEqual([25, 75])
    expect(ticks({ lo: 0, hi: 100 }, 132).map((x) => x.v)).toEqual([0, 50, 100])
  })
  it('a handle’s end and the handle at a place are each other’s reverse', () => {
    const g = grips(p, l, { 'transform.x': [40] })
    expect(g).toEqual([{ line: 'transform.x', f: 40, side: 'out', x0: 100, y0: 116, x: 200, y: 116 }])
    expect(handleAt(p, l, 40, 'out', 150, 66)).toEqual({ x: 0.25, v: 50 })
    expect(handleAt(p, l, 40, 'out', 50, 66)!.x).toBe(0)
    expect(handleAt(p, l, 60, 'in', 0, 16)!.x).toBe(1)
  })
  it('finds a curve, boxes keys and draws a path', () => {
    expect(lineAt(p, [l], 200, 66)?.id).toBe('transform.x')
    expect(lineAt(p, [l], 200, 20)).toBeNull()
    expect(boxed(p, [l], { x: 90, y: 100 }, { x: 120, y: 130 })).toEqual({ 'transform.x': [40] })
    expect(curvePath(p, l)).toMatch(/^M0 116L1\.5 116/)
    expect(curvePath(p, line(c, 'transform.y'))).toMatch(/^M0 .*H400$/)
  })
})
