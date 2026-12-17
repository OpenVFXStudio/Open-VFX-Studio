import { describe, expect, it } from 'vitest'
import { easeAt, isKeyed, keyFrames, plainValue, removeKeyAt, setKeyAt, valueAt, type Ease, type Keyed } from '../src/keys.js'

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
