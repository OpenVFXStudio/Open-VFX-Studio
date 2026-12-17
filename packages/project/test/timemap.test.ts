import { describe, expect, it } from 'vitest'
import { valueAt, type Keyed } from '../src/keys.js'
import { MAX_RAMP_SPAN, isReverse, keyFrameAt, keyTime, shownFrame, shownRange, speedDist, speedLength, timelineOfKey, type SpeedMap } from '../src/timemap.js'

const m = (speed: Keyed, from = 0, cut = 0): SpeedMap => ({ speed, from, cut })
const shown = (map: SpeedMap, n: number) => Array.from({ length: n }, (_, t) => shownFrame(isReverse(map.speed), keyTime(map, t)))

/** The defining loop of speedLength. */
function brute(map: SpeedMap, frames: number): number {
  const base = speedDist(map.speed, map.cut)
  let len = 1
  while (speedDist(map.speed, map.cut + len) - base < frames - 1e-9) len++
  return len
}

describe('time map', () => {
  it('half speed repeats each frame', () => {
    expect(shown(m(0.5, 10), 5)).toEqual([10, 10, 11, 11, 12])
    expect(keyTime(m(0.5), 1.5)).toBe(0.75)
  })
  it('double speed skips', () => {
    expect(shown(m(2), 3)).toEqual([0, 2, 4])
    expect(speedLength(m(2), 5)).toBe(3)
    expect(shownRange(m(2), 3)).toEqual({ in: 0, out: 5 })
  })
  it('fast speed drops frames it never shows from the range', () => expect(shownRange(m(3), speedLength(m(3), 11))).toEqual({ in: 0, out: 10 }))
  it('reverse starts at the frame before from', () => {
    expect(shown(m(-1, 20), 4)).toEqual([19, 18, 17, 16])
    expect(shown(m(-0.5, 20), 4)).toEqual([19, 19, 18, 18])
    expect(shownRange(m(-1, 20), 4)).toEqual({ in: 16, out: 20 })
  })
  it('a cut map continues the uncut one', () => {
    for (const s of [0.25, 0.5, -0.25, 3]) for (let t = 0; t < 12; t++) expect(keyTime(m(s, 40, 5), t)).toBe(keyTime(m(s, 40, 0), t + 5))
  })
  it('a ramp is a per-frame sum and holds after its last key', () => {
    const ramp: Keyed = { keys: [{ f: 0, v: 1 }, { f: 10, v: 0.25 }] }
    let sum = 0
    for (let i = 0; i < 10; i++) sum += Math.abs(valueAt(ramp, i))
    expect(speedDist(ramp, 10)).toBe(sum)
    expect(speedDist(ramp, 12)).toBe(sum + 2 * 0.25)
  })
  it('ten tenths land on frame 1', () => expect(shownFrame(false, keyTime(m({ keys: [{ f: 0, v: 0.1 }, { f: 20, v: 0.1 }] }), 10))).toBe(1))
  it('keys round half up and map back to the timeline', () => {
    expect(keyFrameAt(m(0.5), 5)).toBe(3) // kt 2.5
    expect(timelineOfKey(m(0.5), 10, 3)).toBe(5)
    expect(timelineOfKey(m(0.5), 10, 9)).toBeNull()
    expect(timelineOfKey(m(-1, 20), 10, 15)).toBe(4)
  })
  it('speedLength equals the defining loop', () => {
    const ramp: Keyed = { keys: [{ f: 0, v: 1 }, { f: 30, v: 0.25 }, { f: 60, v: 4 }] }
    for (const s of [0.1, 0.3, 3, 16, -0.3, ramp]) for (const cut of [0, 7, -3]) for (const frames of [1, 2, 11, 100, 333]) expect(speedLength(m(s, 0, cut), frames), `${JSON.stringify(s)} cut ${cut} frames ${frames}`).toBe(brute(m(s, 0, cut), frames))
  })
  it('a key before the first or after the last shown frame is not on the timeline', () => {
    expect(timelineOfKey(m(2), 3, -1)).toBeNull()
    expect(timelineOfKey(m(2), 3, 1)).toBe(1) // kt 0, 2, 4: the first frame at or past 1 is frame 1
    expect(timelineOfKey(m(-1, 20), 4, 20)).toBeNull()
  })
  it('a ramp that starts after frame 0 holds its first rate before', () => {
    const ramp: Keyed = { keys: [{ f: 4, v: 2 }, { f: 8, v: 1 }] }
    expect(speedDist(ramp, 0)).toBe(0)
    expect(speedDist(ramp, 2)).toBe(4)
  })
  it('refuses keys that are not in order', () => {
    for (const keys of [[{ f: 5, v: 1 }, { f: 2, v: 2 }], [{ f: 5, v: 1 }, { f: 5, v: 2 }], [{ f: 0, v: 1 }, { f: 4, v: 2 }, { f: 3, v: 1 }]])
      expect(() => keyTime(m({ keys }), 5)).toThrow(/must be in order/)
  })
  it('refuses a ramp longer than the cap instead of building a huge table', () => {
    const long: Keyed = { keys: [{ f: 0, v: 1 }, { f: MAX_RAMP_SPAN + 1, v: 2 }] }
    expect(() => keyTime(m(long), 5)).toThrow(/at most .* frames/)
    expect(() => keyTime(m({ keys: [{ f: 0, v: 1 }, { f: MAX_RAMP_SPAN, v: 2 }] }), 5)).not.toThrow()
  })
})
