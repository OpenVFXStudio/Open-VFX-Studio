import { describe, expect, it } from 'vitest'
import { valueAt, type Keyed } from '../src/keys.js'
import type { ClipItem } from '../src/schema.js'
import { MAX_RAMP_SPAN, clipLength, clipSpeedMap, isReverse, keyFrameAt, keyTime, shownFrame, shownRange, speedDist, speedLength, timelineOfKey, withShownRange, withSpeed, type SpeedMap } from '../src/timemap.js'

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

describe('clip speed', () => {
  const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
  const clip = (over: Partial<ClipItem> = {}): ClipItem => ({ type: 'clip', id: 'c1', start: 0, version: 1, asset: 'a1', in: 0, out: 30, volumeDb: 0, transform: T, ...over })
  const speedFields = (c: ClipItem) => ({ speed: c.speed, speedFrom: c.speedFrom, speedCut: c.speedCut, duration: c.duration })

  it('a clip without speed has no map and its source range as its length', () => {
    expect(clipSpeedMap(clip())).toBeNull()
    expect(clipLength(clip({ in: 5, out: 20 }))).toBe(15)
    expect(withShownRange(clip({ in: 5, out: 20 }))).toEqual(clip({ in: 5, out: 20 }))
  })
  it('a clip with speed has its map (cut absent = 0) and its duration as its length', () => {
    const c = clip({ speed: 0.5, speedFrom: 4, duration: 60 })
    expect(clipSpeedMap(c)).toEqual({ speed: 0.5, from: 4, cut: 0 })
    expect(clipSpeedMap({ ...c, speedCut: -3 })).toEqual({ speed: 0.5, from: 4, cut: -3 })
    expect(clipLength(c)).toBe(60)
    expect(withShownRange({ ...c, in: 0, out: 1 })).toEqual({ ...c, in: 4, out: 34 })
  })
  it('half speed doubles the length and keeps the range', () => {
    const c = withSpeed(clip(), 0.5, null)
    expect(c).toEqual({ ...clip(), speed: 0.5, speedFrom: 0, duration: 60 })
    expect('speedCut' in c).toBe(false)
  })
  it('withSpeed stops at the room', () => {
    expect(withSpeed(clip(), 0.5, 40)).toEqual({ ...clip(), speed: 0.5, speedFrom: 0, duration: 40, in: 0, out: 20 })
  })
  it('reverse starts its map at the end of the range', () => {
    expect(withSpeed(clip({ in: 10, out: 20 }), -1, null)).toEqual({ ...clip({ in: 10, out: 20 }), speed: -1, speedFrom: 20, duration: 10 })
  })
  it('fast speed drops the frames it never shows', () => {
    expect(withSpeed(clip({ out: 11 }), 3, null)).toMatchObject({ duration: 4, in: 0, out: 10 })
    expect(withSpeed(clip({ out: 11 }), 2, null)).toMatchObject({ duration: 6, in: 0, out: 11 })
  })
  it('smooth stays with another speed and goes with a plain 100 %', () => {
    const slow = { ...withSpeed(clip(), 0.5, null), smooth: true as const }
    expect(withSpeed(slow, 0.25, null)).toMatchObject({ speed: 0.25, smooth: true })
    expect(withSpeed(slow, 1, null)).toEqual(clip())
  })
  it('back to a plain 100 % removes all four fields', () => {
    const slow = withSpeed(clip(), 0.5, null)
    expect(slow.duration).toBe(60)
    const back = withSpeed({ ...slow, speedCut: 4 }, 1, null)
    expect(back).toEqual(clip())
    expect(Object.keys(back)).toEqual(Object.keys(clip()))
  })
  it('a key edit on a ramp keeps speedFrom and speedCut', () => {
    const ramp = { keys: [{ f: 0, v: 1 }, { f: 40, v: 0.5 }] }
    const c = clip({ in: 12, out: 30, speed: ramp, speedFrom: 2, speedCut: 10, duration: 24 })
    const edited = withSpeed(c, { keys: [{ f: 0, v: 1 }, { f: 40, v: 0.25 }] }, null)
    expect(speedFields(edited)).toMatchObject({ speedFrom: 2, speedCut: 10, speed: { keys: [{ f: 0, v: 1 }, { f: 40, v: 0.25 }] } })
    const map = clipSpeedMap(edited)!
    expect(edited.duration).toBe(speedLength(map, 18))
    expect(withShownRange(edited)).toEqual(edited)
  })
  it('switching direction starts the map again and moves keys by -speedCut', () => {
    const c = clip({ in: 12, out: 30, speed: { keys: [{ f: 10, v: 1 }, { f: 40, v: 0.5 }] }, speedFrom: 2, speedCut: 10, duration: 24 })
    const rev = withSpeed(c, { keys: [{ f: 10, v: -1 }, { f: 40, v: -0.5 }] }, null)
    expect(rev.speed).toEqual({ keys: [{ f: 0, v: -1 }, { f: 30, v: -0.5 }] })
    expect(rev.speedFrom).toBe(30)
    expect('speedCut' in rev).toBe(false)
    expect(withShownRange(rev)).toEqual(rev)
  })
  it('a constant speed after a start trim starts the map again at in (the first frame stays)', () => {
    const trimmed = clip({ in: 5, out: 30, speed: 0.5, speedFrom: 0, speedCut: 10, duration: 50 })
    expect(withSpeed(trimmed, 0.25, null)).toEqual({ ...clip({ in: 5, out: 30 }), speed: 0.25, speedFrom: 5, duration: 100 })
  })
  it('a ramp after a constant speed starts the map again at in, its keys moved by -speedCut', () => {
    const trimmed = clip({ in: 5, out: 30, speed: 0.5, speedFrom: 0, speedCut: 10, duration: 50 })
    const r = withSpeed(trimmed, { keys: [{ f: 10, v: 0.5 }, { f: 40, v: 0.25 }] }, null)
    expect(speedFields(r)).toEqual({ speed: { keys: [{ f: 0, v: 0.5 }, { f: 30, v: 0.25 }] }, speedFrom: 5, speedCut: undefined, duration: r.duration })
    expect(r.in).toBe(5)
  })
  it('refuses key frames beyond 2^53 instead of losing them', () => {
    expect(() => withSpeed(clip(), { keys: [{ f: -9e18, v: 1 }, { f: 9e18, v: 2 }] }, null)).toThrow(/9007199254740992/)
  })
  it('refuses a speed the schema refuses', () => {
    expect(() => withSpeed(clip(), 0, null)).toThrow(/0.1 to 16/)
    expect(() => withSpeed(clip(), { keys: [{ f: 0, v: 1 }, { f: 5, v: -1 }] }, null)).toThrow(/cannot cross 0/)
    expect(() => withSpeed(clip(), { keys: [{ f: 5, v: 1 }, { f: 2, v: 2 }] }, null)).toThrow(/must be in order/)
  })
})
