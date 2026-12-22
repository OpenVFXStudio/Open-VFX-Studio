import { describe, expect, it } from 'vitest'
import { addKeyAt, curveAt, easeAt, isKeyed, keyFrames, plainValue, removeKeyAt, setKeyAt, valueAt, withCurve, type Ease, type Key, type Keyed } from '../src/keys.js'

const K = (ease?: Ease): Keyed => ({ keys: [{ f: 0, v: 0, ...(ease ? { ease } : {}) }, { f: 10, v: 100 }] })

describe('keys', () => {
  it('a plain number is its value everywhere', () => expect(valueAt(7, -3)).toBe(7))
  it('holds the first value before and the last after', () => {
    expect(valueAt(K(), -5)).toBe(0)
    expect(valueAt(K(), 15)).toBe(100)
  })
  it('linear', () => expect(valueAt(K(), 5)).toBe(50))
  it('in, out, inOut, hold', () => {
    expect(valueAt(K('in'), 5)).toBeCloseTo(12.5)
    expect(valueAt(K('out'), 5)).toBeCloseTo(87.5)
    expect(valueAt(K('inOut'), 2)).toBeCloseTo(3.2)
    expect(valueAt(K('inOut'), 8)).toBeCloseTo(96.8)
    expect(valueAt(K('hold'), 9)).toBe(0)
    expect(valueAt(K('hold'), 10)).toBe(100)
  })
  it('setKeyAt and removeKeyAt', () => {
    expect(setKeyAt(5, 3, 9)).toEqual({ keys: [{ f: 3, v: 9 }] })
    expect(setKeyAt(K('out'), 0, 4)).toEqual({ keys: [{ f: 0, v: 4, ease: 'out' }, { f: 10, v: 100 }] })
    expect(setKeyAt(K(), 4, 1)).toEqual({ keys: [{ f: 0, v: 0 }, { f: 4, v: 1 }, { f: 10, v: 100 }] })
    expect(removeKeyAt({ keys: [{ f: 3, v: 9 }] }, 3)).toBe(9)
    expect(removeKeyAt(K(), 7)).toEqual(K())
  })
  it('helpers', () => {
    expect(isKeyed(3)).toBe(false)
    expect(isKeyed(K())).toBe(true)
    expect(plainValue(3)).toBe(3)
    expect(plainValue({ keys: [{ f: 4, v: 8 }, { f: 9, v: 1 }] })).toBe(8)
    expect(keyFrames(3)).toEqual([])
    expect(keyFrames(K())).toEqual([0, 10])
    expect(easeAt('linear', 0.25)).toBe(0.25)
  })
  it('setKeyAt does not mutate its input', () => {
    const k = K()
    setKeyAt(k, 4, 1)
    expect(k).toEqual(K())
  })
})

describe('bezier keys', () => {
  const seg = (over: Partial<Key> = {}, next: Partial<Key> = {}): Keyed => ({ keys: [{ f: 0, v: 0, ease: 'bezier', ...over }, { f: 10, v: 100, ...next }] })
  it('without handles eases at both ends', () => {
    expect(valueAt(seg(), 0)).toBe(0)
    expect(valueAt(seg(), 5)).toBeCloseTo(50, 9)
    expect(valueAt(seg(), 1)).toBeLessThan(10)
    expect(valueAt(seg(), 9)).toBeGreaterThan(90)
    expect(valueAt(seg(), 10)).toBe(100)
  })
  it('handles on the straight line give a straight line', () => {
    const k = seg({ out: { x: 0.2, v: 20 } }, { in: { x: 0.6, v: -60 } })
    for (const f of [1, 2.5, 5, 9]) expect(valueAt(k, f)).toBeCloseTo(f * 10, 9)
  })
  it('can pass its end value and come back', () => {
    const k = withCurve(seg(), 0, 'overshoot')
    const all = Array.from({ length: 101 }, (_, i) => valueAt(k, i / 10))
    expect(Math.max(...all)).toBeGreaterThan(108)
    expect(Math.max(...all)).toBeLessThan(112)
    expect(all[100]).toBe(100)
  })
  it('snappy covers most of the way early', () => {
    const k = withCurve(seg(), 0, 'snappy')
    expect(valueAt(k, 3)).toBeGreaterThan(60)
    expect(Math.max(...Array.from({ length: 101 }, (_, i) => valueAt(k, i / 10)))).toBe(100)
  })
  it('withCurve writes the handles of one segment and keeps the others', () => {
    const three: Keyed = { keys: [{ f: 0, v: 0 }, { f: 10, v: 10, in: { x: 0.2, v: 1 }, ease: 'out' }, { f: 20, v: 0, ease: 'in' }] }
    expect(withCurve(three, 1, 'smooth')).toEqual({ keys: [{ f: 0, v: 0 }, { f: 10, v: 10, in: { x: 0.2, v: 1 }, ease: 'bezier', out: { x: 0.42, v: 0 } }, { f: 20, v: 0, ease: 'in', in: { x: 0.42, v: 0 } }] })
    // Any other ease reads no handles, so the segment's are dropped.
    expect(withCurve(three, 0, 'hold')).toEqual({ keys: [{ f: 0, v: 0, ease: 'hold' }, { f: 10, v: 10, ease: 'out' }, { f: 20, v: 0, ease: 'in' }] })
    expect(withCurve(three, 0, 'linear')).toEqual({ keys: [{ f: 0, v: 0 }, { f: 10, v: 10, ease: 'out' }, { f: 20, v: 0, ease: 'in' }] })
    // The last key starts no segment.
    expect(withCurve(three, 2, 'smooth')).toEqual(three)
  })
  it('curveAt names the curve of a segment', () => {
    for (const c of ['smooth', 'snappy', 'overshoot', 'linear', 'hold', 'in', 'out', 'inOut'] as const) expect(curveAt(withCurve(seg(), 0, c), 0)).toBe(c)
    expect(curveAt(seg({ out: { x: 0.2, v: 20 } }), 0)).toBe('custom')
    expect(curveAt(seg(), 1)).toBe(null)
  })
  it('addKeyAt puts a key on the curve without bending it', () => {
    const k = withCurve(seg(), 0, 'overshoot')
    const cut = addKeyAt(k, 6)
    expect(keyFrames(cut)).toEqual([0, 6, 10])
    for (let f = 0; f <= 10; f += 0.5) expect(valueAt(cut, f)).toBeCloseTo(valueAt(k, f), 6)
    // A key there already, a plain number, held and straight segments, and a frame outside the keys.
    expect(addKeyAt(k, 10)).toEqual(k)
    expect(addKeyAt(4, 6)).toEqual({ keys: [{ f: 6, v: 4 }] })
    expect(addKeyAt(K('hold'), 6)).toEqual({ keys: [{ f: 0, v: 0, ease: 'hold' }, { f: 6, v: 0, ease: 'hold' }, { f: 10, v: 100 }] })
    expect(addKeyAt(K(), 20)).toEqual({ keys: [{ f: 0, v: 0 }, { f: 10, v: 100 }, { f: 20, v: 100 }] })
  })
  it('addKeyAt turns an old ease into the curve it draws', () => {
    for (const e of ['in', 'out', 'inOut'] as const) {
      const cut = addKeyAt(K(e), 4)
      // inOut is two curves in one: the nearest single curve is within 3 % of the change.
      for (let f = 0; f <= 10; f += 0.5) expect(Math.abs(valueAt(cut, f) - valueAt(K(e), f)), `${e} ${f}`).toBeLessThan(e === 'inOut' ? 3 : 1e-6)
    }
  })
})
