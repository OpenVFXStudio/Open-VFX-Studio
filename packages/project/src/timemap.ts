// The time map of a clip with speed: from a timeline frame of the clip to the source time it shows.
//
// A contract in both languages: the Rust map (`ovs-project` timemap.rs) repeats every double operation in the same
// order, and both are pinned by conformance/keys/timemap.json. Only + - * / and floor/ceil/abs are used (no pow, sin or
// exp), and a ramp is a per-frame sum, never an integral. See "Clip speed" in the stage 2 spec and plan, in
// Open-VFX-Studio-dev (2026-12-17-effects-keyframes-speed-design, 2026-12-17-clip-speed).
// Runtime imports: keys.ts only.
import { isKeyed, valueAt, type Key, type Keyed } from './keys.js'

export const SPEED_MIN = 0.1
export const SPEED_MAX = 16

/** `speed` is in speed frames; `from` is the source frame where speed frame 0 starts (reverse: the exclusive end of the
 *  range); `cut` is the speed frames before the clip's first frame. */
export type SpeedMap = { speed: Keyed; from: number; cut: number }

/** A plain speed below 0, or keys whose first value is below 0 (a ramp never crosses 0). */
export function isReverse(speed: Keyed): boolean {
  if (!isKeyed(speed)) return speed < 0
  const first = speed.keys[0]
  return first !== undefined && first.v < 0
}

const rate = (speed: Keyed, i: number): number => Math.abs(valueAt(speed, i))

/** The longest ramp (first key to last) the table is built for: four hours at 240 fps. */
export const MAX_RAMP_SPAN = 4 * 3600 * 240

// Keyed values are copy-on-write everywhere (a key array is never edited in place), so a table cached per array stays right.
const tables = new WeakMap<Key[], Float64Array>()

const checked = new WeakSet<Key[]>()

/** Keys must have strictly increasing frames (a ramp is read left to right); checked once per keys array. */
function checkKeys(keys: Key[]): void {
  if (checked.has(keys)) return
  for (let i = 1; i < keys.length; i++)
    if (!((keys[i] as Key).f > (keys[i - 1] as Key).f)) throw new Error(`The keys of a speed ramp must be in order, each on a later frame than the one before, but frame ${(keys[i] as Key).f} comes after frame ${(keys[i - 1] as Key).f}.`)
  checked.add(keys)
}

/** P over a..=b: P(a) = 0, P(i + 1) = P(i) + r(i). Cached per keys array. */
function tableOf(speed: { keys: Key[] }, a: number, b: number): Float64Array {
  const hit = tables.get(speed.keys)
  const n = b - a + 1
  if (!(b - a <= MAX_RAMP_SPAN)) throw new Error(`A speed ramp can span at most ${MAX_RAMP_SPAN} frames (four hours at 240 fps), but this one spans ${b - a}.`)
  if (hit !== undefined && hit.length === n) return hit
  const p = new Float64Array(n)
  for (let j = 0; j + 1 < n; j++) p[j + 1] = (p[j] as number) + rate(speed, a + j)
  tables.set(speed.keys, p)
  return p
}

/** D(m): the source frames passed in `m` speed frames from speed frame 0 of the table's origin. */
function dist0(speed: Keyed, m: number): number {
  if (!isKeyed(speed)) return m * Math.abs(speed)
  checkKeys(speed.keys)
  const first = speed.keys[0]
  const last = speed.keys[speed.keys.length - 1]
  if (first === undefined || last === undefined) return 0
  const a = first.f
  const b = last.f
  const whole = (x: number): number => {
    if (x <= a) return (x - a) * rate(speed, a)
    if (x >= b) return (tableOf(speed, a, b)[b - a] as number) + (x - b) * rate(speed, b)
    return tableOf(speed, a, b)[x - a] as number
  }
  if (Number.isInteger(m)) return whole(m)
  const fl = Math.floor(m)
  return whole(fl) + (m - fl) * rate(speed, fl)
}

/** Source frames passed between speed frame 0 and speed frame `m` (fractional and negative allowed). */
export function speedDist(speed: Keyed, m: number): number {
  return dist0(speed, m) - dist0(speed, 0)
}

/** The source key time shown at timeline frame `t` of the clip (fractional allowed). */
export function keyTime(map: SpeedMap, t: number): number {
  const d = speedDist(map.speed, map.cut + t)
  return isReverse(map.speed) ? map.from - d - 1 : map.from + d
}

/** The source frame shown at key time `kt`. The guard keeps a sum like ten 0.1s on frame 1. */
export function shownFrame(reverse: boolean, kt: number): number {
  return reverse ? Math.ceil(kt - 1e-9) : Math.floor(kt + 1e-9)
}

/** The frame a source-time key at timeline frame `t` is stored on: the key time rounded half up. */
export function keyFrameAt(map: SpeedMap, t: number): number {
  return Math.floor(keyTime(map, t) + 0.5)
}

/** The smallest length (>= 1) that passes `frames` source frames. */
export function speedLength(map: SpeedMap, frames: number): number {
  const base = speedDist(map.speed, map.cut)
  const ok = (len: number): boolean => speedDist(map.speed, map.cut + len) - base >= frames - 1e-9
  if (ok(1)) return 1
  let hi = 2
  while (!ok(hi) && hi < 2 ** 31) hi *= 2
  let lo = hi / 2 // not ok
  while (hi - lo > 1) {
    const mid = lo + Math.floor((hi - lo) / 2)
    if (ok(mid)) hi = mid
    else lo = mid
  }
  return hi
}

/** The source range a clip of `len` frames shows: its first and last shown frame, `out` exclusive. */
export function shownRange(map: SpeedMap, len: number): { in: number; out: number } {
  const rev = isReverse(map.speed)
  const n = Math.max(len, 1)
  const first = shownFrame(rev, keyTime(map, 0))
  const last = shownFrame(rev, keyTime(map, n - 1))
  return rev ? { in: last, out: first + 1 } : { in: first, out: last + 1 }
}

/** The timeline frame (from the clip's start) of a source-time key stored on source frame `f`: the first frame whose
 *  rounded key time reaches it (forward `>= f`, reverse `<= f`), or null when `f` is outside what the clip shows. */
export function timelineOfKey(map: SpeedMap, len: number, f: number): number | null {
  if (len < 1) return null
  const rev = isReverse(map.speed)
  const k0 = keyFrameAt(map, 0)
  const k1 = keyFrameAt(map, len - 1)
  if (rev ? f > k0 || f < k1 : f < k0 || f > k1) return null
  const reaches = (t: number): boolean => (rev ? keyFrameAt(map, t) <= f : keyFrameAt(map, t) >= f)
  let lo = 0
  let hi = len - 1 // reaches(hi) is true
  while (lo < hi) {
    const mid = lo + Math.floor((hi - lo) / 2)
    if (reaches(mid)) hi = mid
    else lo = mid + 1
  }
  return lo
}
