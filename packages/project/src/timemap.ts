// The time map of a clip with speed: from a timeline frame of the clip to the source time it shows.
//
// A contract in both languages: the Rust map (`ovs-project` timemap.rs) repeats every double operation in the same
// order, and both are pinned by conformance/keys/timemap.json. Only + - * / and floor/ceil/abs are used (no pow, sin or
// exp), and a ramp is a per-frame sum, never an integral. See "Clip speed" in the stage 2 spec and plan, in
// Open-VFX-Studio-dev (2026-12-17-effects-keyframes-speed-design, 2026-12-17-clip-speed).
// Runtime imports: keys.ts only (schema.ts for types).
import { isKeyed, valueAt, type Key, type Keyed } from './keys.js'
import type { ClipItem } from './schema.js'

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

/** The speed's size at speed frame `i`. Between keys within range only a `bezier` curve can leave it (or cross 0): it is
 *  held to the range there. A plain number, or keys out of range (which the schema refuses), are taken as they are. */
export function rate(speed: Keyed, i: number): number {
  const v = valueAt(speed, i)
  if (!isKeyed(speed) || !speed.keys.some((k) => k.ease === 'bezier')) return Math.abs(v)
  return Math.min(SPEED_MAX, Math.max(SPEED_MIN, isReverse(speed) ? -v : v))
}

/** The longest ramp (first key to last) the table is built for: four hours at 240 fps. */
export const MAX_RAMP_SPAN = 4 * 3600 * 240
/** The longest clip with speed (its `duration`): four hours at 240 fps too, so a hand-made file cannot make the render
 *  plan or the speed sound for a length nobody can play. */
export const DURATION_MAX = MAX_RAMP_SPAN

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
  // `+ 0`: never a minus zero.
  return rev ? { in: last + 0, out: first + 1 } : { in: first + 0, out: last + 1 }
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

/** The largest frame number (either sign) a speed key, `speedFrom` or `speedCut` may hold: beyond it a double loses
 *  whole frames, and Rust's i64 sums could overflow. */
export const FRAME_LIMIT = 2 ** 53

export const SPEED_RANGE_MESSAGE = `speed must be ${SPEED_MIN} to ${SPEED_MAX} in size (negative plays backwards)`

/** Why a speed cannot be used, as zod-style issues under the clip's `speed` (`path` relative to it): a size outside
 *  SPEED_MIN..SPEED_MAX, a key frame beyond FRAME_LIMIT, a ramp across 0, a ramp longer than MAX_RAMP_SPAN (so a
 *  checked clip's map never throws).
 *  Keyed's own checks (keys non-empty, frames strictly increasing) are not repeated. The Rust `speed_issues`. */
export function speedIssues(speed: Keyed): { path: (string | number)[]; message: string }[] {
  const out: { path: (string | number)[]; message: string }[] = []
  const ok = (v: number): boolean => Math.abs(v) >= SPEED_MIN && Math.abs(v) <= SPEED_MAX
  if (!isKeyed(speed)) {
    if (!ok(speed)) out.push({ path: [], message: SPEED_RANGE_MESSAGE })
    return out
  }
  const keys = speed.keys
  keys.forEach((k, i) => {
    if (k.f < -FRAME_LIMIT) out.push({ path: ['keys', i, 'f'], message: `Number must be greater than or equal to ${-FRAME_LIMIT}` })
    if (k.f > FRAME_LIMIT) out.push({ path: ['keys', i, 'f'], message: `Number must be less than or equal to ${FRAME_LIMIT}` })
    if (!ok(k.v)) out.push({ path: ['keys', i, 'v'], message: SPEED_RANGE_MESSAGE })
  })
  if (keys.some((k) => k.v > 0) && keys.some((k) => k.v < 0)) out.push({ path: ['keys'], message: 'a speed ramp cannot cross 0' })
  const first = keys[0]
  const last = keys[keys.length - 1]
  if (first !== undefined && last !== undefined && last.f - first.f > MAX_RAMP_SPAN)
    out.push({ path: ['keys'], message: `a speed ramp can span at most ${MAX_RAMP_SPAN} frames (four hours at 240 fps)` })
  return out
}

/** A clip's time map (`speedCut` absent = 0), or null for a clip without speed. */
export function clipSpeedMap(c: ClipItem): SpeedMap | null {
  if (c.speed === undefined || c.speedFrom === undefined) return null
  return { speed: c.speed, from: c.speedFrom, cut: c.speedCut ?? 0 }
}

/** A clip's length on the timeline: its `duration` when it has speed, else its source range. */
export function clipLength(c: ClipItem): number {
  return c.duration ?? c.out - c.in
}

/** The clip with `in`/`out` set to the source range its map shows; a clip without speed (or with a map the schema
 *  refuses) comes back unchanged. */
export function withShownRange(c: ClipItem): ClipItem {
  const map = clipSpeedMap(c)
  if (map === null) return c
  let range: { in: number; out: number }
  try {
    range = shownRange(map, clipLength(c))
  } catch {
    return c
  }
  return { ...c, in: range.in, out: range.out }
}

/** The clip without its four speed fields. */
function withoutSpeed(c: ClipItem): ClipItem {
  const { speed: _speed, speedFrom: _from, speedCut: _cut, duration: _duration, ...rest } = c
  return rest
}

/** The clip at a new speed (`room`: frames from `c.start` to the next item on its track, null for none). Its length
 *  becomes what passes its source range (`out - in`) at that speed, cut to the room; `in`/`out` become the range it
 *  shows (a fast speed drops frames it never shows, and they do not come back). A ramp edited into another ramp in the
 *  same direction keeps the map's start (`speedFrom`, `speedCut`), so editing a ramp key does not move the picture.
 *  Anything else (a constant speed before or after, a first speed, a switch of direction) starts the map again at the
 *  range (`speedFrom` = `in`, or `out` when
 *  reversed), its keys moved by the old `-speedCut` so they stay on their timeline frames. A plain 1 removes all of
 *  them, `smooth` too. Throws for a speed the schema refuses. See "Calls made in this plan" in Open-VFX-Studio-dev
 *  (plans/2026-12-17-clip-speed). The Rust `ClipItem::with_speed`. */
export function withSpeed(c: ClipItem, speed: Keyed, room: number | null): ClipItem {
  const bad = speedIssues(speed)
  if (bad.length > 0) throw new Error(bad.map((i) => i.message).join('; '))
  if (isKeyed(speed) && speed.keys.length === 0) throw new Error('a speed ramp needs at least one key')
  const frames = c.out - c.in
  const fit = (len: number): number => Math.max(1, room === null ? len : Math.min(len, room))
  const plain = withoutSpeed(c)
  if (!isKeyed(speed) && speed === 1) {
    const { smooth: _smooth, ...whole } = plain
    return { ...whole, out: plain.in + fit(frames) }
  }
  const old = clipSpeedMap(c)
  const rev = isReverse(speed)
  let map: SpeedMap
  if (old !== null && isKeyed(old.speed) && isKeyed(speed) && isReverse(old.speed) === rev) map = { speed, from: old.from, cut: old.cut }
  else {
    const cut = old?.cut ?? 0
    const moved = isKeyed(speed) && cut !== 0 ? { keys: speed.keys.map((k) => ({ ...k, f: k.f - cut })) } : speed
    map = { speed: moved, from: rev ? c.out : c.in, cut: 0 }
  }
  const duration = fit(speedLength(map, frames))
  const range = shownRange(map, duration)
  return { ...plain, in: range.in, out: range.out, speed: map.speed, speedFrom: map.from, ...(map.cut !== 0 ? { speedCut: map.cut } : {}), duration }
}
