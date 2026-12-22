// What the keyframe graph does to keys, as plain functions: a value's keys in, its new keys out. Nothing here knows the
// screen; frames of a gesture are the timeline's, and each line says how its own key times lie on it.
import { addKeyAt, curveAt, FLAT_HANDLE, handlesOf, isKeyed, isReverse, removeKeyAt, valueAt, withCurve, type Curve, type Ease, type Handle, type Key, type Keyed } from '@ovs/project'
import type { Line } from './values'

/** The chosen keys: key times by line id. */
export type Picked = Readonly<Record<string, readonly number[]>>
export type Changes = Map<string, Keyed>
export interface Planned {
  changes: Changes
  picked: Picked
}

export const keysOf = (l: Pick<Line, 'keyed'>): readonly Key[] => (isKeyed(l.keyed) ? l.keyed.keys : [])
export const pickedCount = (p: Picked): number => Object.values(p).reduce((n, f) => n + f.length, 0)
export const isPicked = (p: Picked, id: string, f: number): boolean => p[id]?.includes(f) ?? false
/** The picked keys that are (still) there. */
export function present(lines: readonly Line[], p: Picked): Picked {
  const out: Record<string, readonly number[]> = {}
  for (const l of lines) {
    const has = p[l.id]?.filter((f) => keysOf(l).some((k) => k.f === f)) ?? []
    if (has.length) out[l.id] = has
  }
  return out
}
export function togglePick(p: Picked, id: string, f: number): Picked {
  const was = p[id] ?? []
  const next = was.includes(f) ? was.filter((x) => x !== f) : [...was, f]
  const { [id]: _was, ...rest } = p
  return next.length ? { ...rest, [id]: next } : rest
}
export const mergePicks = (a: Picked, b: Picked): Picked => {
  const out: Record<string, readonly number[]> = { ...a }
  for (const [id, f] of Object.entries(b)) out[id] = [...new Set([...(out[id] ?? []), ...f])]
  return out
}

const clamp = (v: number, lo: number, hi: number): number => Math.min(hi, Math.max(lo, v))

/** Handles end inside what the value may be, so the curve between them does too. */
function tame(k: Key, l: Pick<Line, 'lo' | 'hi'>): Key {
  const held = (h: Handle | undefined): Handle | undefined => h && { x: clamp(h.x, 0, 1), v: clamp(h.v, l.lo - k.v, l.hi - k.v) }
  const [i, o] = [held(k.in), held(k.out)]
  return { ...k, ...(i ? { in: i } : {}), ...(o ? { out: o } : {}) }
}

/** How far the picked keys may go together, in timeline frames: a key never passes, or lands on, one that stays. */
export function room(lines: readonly Line[], picked: Picked): { min: number; max: number } {
  let [min, max] = [-Infinity, Infinity]
  for (const l of lines) {
    const mine = picked[l.id]
    if (!mine?.length) continue
    const keys = keysOf(l)
    keys.forEach((k, i) => {
      const t = mine.includes(k.f) ? l.at(k.f) : null
      if (t === null) return
      for (const n of [keys[i - 1], keys[i + 1]]) {
        const tn = n && !mine.includes(n.f) ? l.at(n.f) : null
        if (tn === null || tn === undefined) continue
        if (tn < t) min = Math.max(min, tn + 1 - t)
        else max = Math.min(max, tn - 1 - t)
      }
    })
  }
  return { min: Math.min(0, min), max: Math.max(0, max) }
}

/** The picked keys `frames` later on the timeline and `by(line)` higher (as stored), as far as they can go together. */
export function moveKeys(lines: readonly Line[], picked: Picked, frames: number, by: (l: Line) => number = () => 0): Planned {
  const { min, max } = room(lines, picked)
  let delta = clamp(Math.round(frames), min, max)
  const mine = lines.filter((l) => picked[l.id]?.length)
  // A slowed or reversed clip has several timeline frames for one key time (or none): the step that keeps every line's
  // keys apart and in order is looked for towards where they were.
  let moved = mine.map((l) => shifted(l, picked[l.id]!, delta))
  while (delta !== 0 && moved.some((x) => x === null)) {
    delta -= Math.sign(delta)
    moved = mine.map((l) => shifted(l, picked[l.id]!, delta))
  }
  const changes: Changes = new Map()
  const now: Record<string, readonly number[]> = { ...picked }
  mine.forEach((l, n) => {
    const frames = moved[n] ?? new Map(picked[l.id]!.map((f) => [f, f]))
    const own = keysOf(l).filter((k) => frames.has(k.f))
    if (!own.length) return
    const v = clamp(by(l), Math.max(...own.map((k) => l.lo - k.v)), Math.min(...own.map((k) => l.hi - k.v)))
    if (v === 0 && own.every((k) => frames.get(k.f) === k.f)) return
    changes.set(l.id, { keys: keysOf(l).map((k) => (frames.has(k.f) ? tame({ ...k, f: frames.get(k.f)!, v: k.v + v }, l) : { ...k })) })
    now[l.id] = own.map((k) => frames.get(k.f)!)
  })
  return { changes, picked: now }
}

/** The key times of `fs` moved by `delta` timeline frames (old to new), or null when the keys would meet or cross. */
function shifted(l: Line, fs: readonly number[], delta: number): Map<number, number> | null {
  const to = new Map<number, number>()
  for (const f of fs) {
    const t = delta === 0 ? null : l.at(f)
    to.set(f, t === null ? f : Math.round(l.key(t + delta)))
  }
  const all = keysOf(l).map((k) => to.get(k.f) ?? k.f)
  return all.every((f, i) => i === 0 || f > all[i - 1]!) ? to : null
}

/** The picked keys gone. A value whose last key goes keeps that key's number. */
export function deleteKeys(lines: readonly Line[], picked: Picked): Planned {
  const changes: Changes = new Map()
  for (const l of lines) {
    const fs = picked[l.id]
    if (fs?.length) changes.set(l.id, fs.reduce<Keyed>((k, f) => removeKeyAt(k, f), l.keyed))
  }
  return { changes, picked: {} }
}

/** A key at timeline frame `t`: on the curve as it is, or at the value `v`. */
export function addKey(l: Line, t: number, v?: number): Planned {
  const f = Math.round(l.key(t))
  let keyed = addKeyAt(l.keyed, f)
  if (v !== undefined && isKeyed(keyed)) keyed = { keys: keyed.keys.map((k) => (k.f === f ? tame({ ...k, v: clamp(v, l.lo, l.hi) }, l) : k)) }
  return { changes: new Map([[l.id, keyed]]), picked: { [l.id]: [f] } }
}

/** The picked keys all at the value `v` (as stored). */
export function setValue(lines: readonly Line[], picked: Picked, v: number): Planned {
  const changes: Changes = new Map()
  for (const l of lines) if (picked[l.id]?.length) changes.set(l.id, { keys: keysOf(l).map((k) => (isPicked(picked, l.id, k.f) ? tame({ ...k, v: clamp(v, l.lo, l.hi) }, l) : k)) })
  return { changes, picked }
}

// Curves and handles -----------------------------------------------------------------------------------------------

/** The segments (by the index of the key they start at) that a curve is chosen for: those between picked keys; else
 *  those that start at a picked key (its last one: the one that ends there); with no key picked, the one at `f`. */
export function segmentsFor(l: Line, picks: readonly number[] | undefined, f: number | null): number[] {
  const keys = keysOf(l)
  if (keys.length < 2) return []
  const on = keys.flatMap((k, i) => (picks?.includes(k.f) ? [i] : []))
  if (!on.length) {
    if (f === null || picks?.length) return []
    const i = keys.findIndex((k) => k.f > f) - 1
    return i >= 0 ? [i] : []
  }
  const between = on.filter((i) => on.includes(i + 1))
  if (between.length) return between
  return [...new Set(on.map((i) => Math.min(i, keys.length - 2)))]
}
/** `f(line)`: the key time at the playhead (null: not on the clip). */
export function setCurve(lines: readonly Line[], picked: Picked, curve: Curve, f: (l: Line) => number | null): Planned {
  const changes: Changes = new Map()
  for (const l of lines) {
    const at = segmentsFor(l, picked[l.id], pickedCount(picked) ? null : f(l))
    if (!at.length) continue
    const next = at.reduce<Keyed>((k, i) => withCurve(k, i, curve), l.keyed)
    changes.set(l.id, isKeyed(next) ? { keys: next.keys.map((k) => tame(k, l)) } : next)
  }
  return { changes, picked }
}
/** The curve those segments have: its name, `custom` (one without a name, or several), null when there is none. */
export function curveShown(lines: readonly Line[], picked: Picked, f: (l: Line) => number | null): Curve | 'custom' | null {
  let found: Curve | 'custom' | null = null
  for (const l of lines) {
    for (const i of segmentsFor(l, picked[l.id], pickedCount(picked) ? null : f(l))) {
      const c = curveAt(l.keyed, i)
      if (found !== null && c !== found) return 'custom'
      found = c
    }
  }
  return found
}

export type Side = 'in' | 'out'
/** The handles a key shows: one for each segment beside it that is a curve or could be bent (not a held one). */
export function handlesAt(l: Line, f: number): { side: Side; handle: Handle; span: number }[] {
  const keys = keysOf(l)
  const i = keys.findIndex((k) => k.f === f)
  const k = keys[i]
  if (!k) return []
  const [a, b] = [keys[i - 1], keys[i + 1]]
  const before = a && handlesOf(a, k)
  const after = b && handlesOf(k, b)
  return [...(a && before ? [{ side: 'in' as const, handle: before.in, span: k.f - a.f }] : []), ...(b && after ? [{ side: 'out' as const, handle: after.out, span: b.f - k.f }] : [])]
}

/** How steep a handle is, in values a frame (null: it has no length). */
const slope = (side: Side, h: Handle, span: number): number | null => (h.x * span < 1e-9 ? null : (side === 'out' ? h.v : -h.v) / (h.x * span))

/** A handle put somewhere: its segment becomes a curve of its own. Where the key's other handle lay in one line with it,
 *  it turns along (the motion goes through the key without a corner), unless `alone`. */
export function setHandle(l: Line, f: number, side: Side, to: Handle, alone = false): Planned {
  const keys = keysOf(l).map((k) => ({ ...k }))
  const i = keys.findIndex((k) => k.f === f)
  const bend = (n: number) => {
    const [a, b] = [keys[n], keys[n + 1]]
    if (!a || !b) return
    const h = handlesOf(a, b) ?? { out: FLAT_HANDLE, in: FLAT_HANDLE }
    keys[n] = { ...a, ease: 'bezier', out: h.out }
    keys[n + 1] = { ...b, in: h.in }
  }
  const spans = { in: i > 0 ? keys[i]!.f - keys[i - 1]!.f : 0, out: keys[i + 1] ? keys[i + 1]!.f - keys[i]!.f : 0 }
  if (i < 0 || !spans[side]) return { changes: new Map(), picked: { [l.id]: [f] } }
  const other: Side = side === 'in' ? 'out' : 'in'
  const curved = keys[other === 'in' ? i - 1 : i]?.ease === 'bezier' && spans[other] > 0
  bend(side === 'in' ? i - 1 : i)
  const was = slope(side, keys[i]![side]!, spans[side])
  const opposite = keys[i]![other] ?? FLAT_HANDLE
  const against = slope(other, opposite, spans[other])
  keys[i] = { ...keys[i]!, [side]: to }
  const now = slope(side, to, spans[side])
  if (!alone && curved && was !== null && against !== null && now !== null && Math.abs(was - against) <= 1e-6 * Math.max(1, Math.abs(was), Math.abs(against))) {
    const v = now * opposite.x * spans[other]
    keys[i] = { ...keys[i]!, [other]: { x: opposite.x, v: other === 'out' ? v : -v } }
  }
  return { changes: new Map([[l.id, { keys: keys.map((k, n) => (n === i ? tame(k, l) : k)) }]]), picked: { [l.id]: [f] } }
}

/** How fast a value changes at key time `f`, as stored, a frame. */
export function speedAt(k: Keyed, f: number): number {
  return isKeyed(k) ? (valueAt(k, f + 0.05) - valueAt(k, f - 0.05)) / 0.1 : 0
}

// Copying ----------------------------------------------------------------------------------------------------------

/** Copied keys: `from` is how far after the clip's start the first one lay; each key's `t` counts from that one. */
export interface KeyClip {
  from: number
  lines: { id: string; effect?: string; setting?: string; keys: { t: number; key: Omit<Key, 'f'> }[] }[]
}

type Copied = { t: number; key: Omit<Key, 'f'> }
const TURNED: Partial<Record<Ease, Ease>> = { in: 'out', out: 'in' }
/** Keys in timeline order, told the other way round: on a reversed clip the key that starts a segment is the later one
 *  on the timeline. `step`: where a segment's ease goes, one key on (1) or one back (-1). */
function turned(keys: readonly Copied[], step: 1 | -1): Copied[] {
  return keys.map(({ t, key }, i) => {
    const { ease: _e, in: i0, out, ...plain } = key
    const ease = keys[i - step]?.key.ease
    return { t, key: { ...plain, ...(ease ? { ease: TURNED[ease] ?? ease } : {}), ...(out ? { in: out } : {}), ...(i0 ? { out: i0 } : {}) } }
  })
}
/** Later on the timeline is an earlier key time (a reversed clip's; its speed keys run forward). */
const backwards = (l: Line, a: number, b: number): boolean => l.key(a) > l.key(b)

/** The picked keys (all of them without `picked`) of an item that starts at `start`; null for none that it shows. */
export function copyKeys(lines: readonly Line[], start: number, picked?: Picked): KeyClip | null {
  const found = lines.flatMap((l) => {
    const keys = keysOf(l).flatMap(({ f, ...key }) => {
      const t = !picked || isPicked(picked, l.id, f) ? l.at(f) : null
      return t === null ? [] : [{ t, key }]
    })
    keys.sort((a, b) => a.t - b.t)
    return keys.length ? [{ l, keys: backwards(l, keys[0]!.t, keys[keys.length - 1]!.t) ? turned(keys, -1) : keys }] : []
  })
  if (!found.length) return null
  const first = Math.min(...found.map((x) => x.keys[0]!.t))
  return {
    from: first - start,
    lines: found.map(({ l, keys }) => ({
      id: l.id,
      ...(l.effect ? { effect: l.effect, setting: l.setting! } : {}),
      keys: keys.map((k, i) => {
        // What led to the first one and on from the last one is not copied.
        const { in: i0, out, ease, ...plain } = k.key
        const key = { ...plain, ...(ease && i < keys.length - 1 ? { ease } : {}), ...(i0 && i > 0 ? { in: i0 } : {}), ...(out && i < keys.length - 1 ? { out } : {}) }
        return { t: k.t - first, key: l.id === 'speed' ? { ...key, v: Math.abs(key.v) } : key }
      }),
    })),
  }
}

/** The copied keys on another item (or the same one), the first at timeline frame `at`: they take the place of the keys
 *  between their first and their last. A value the item does not have is left out. */
export function pasteKeys(lines: readonly Line[], clip: KeyClip, at: number): Planned {
  const changes: Changes = new Map()
  const picked: Record<string, readonly number[]> = {}
  for (const c of clip.lines) {
    const l = lines.find((x) => (c.effect ? x.effect === c.effect && x.setting === c.setting : x.id === c.id))
    if (!l) continue
    const back = l.id === 'speed' && isReverse(l.keyed)
    const put = new Map<number, Key>()
    const keys = backwards(l, at, at + c.keys[c.keys.length - 1]!.t) ? turned(c.keys, 1) : c.keys
    for (const { t, key } of keys) {
      const f = Math.round(l.key(at + t))
      put.set(f, tame({ ...key, f, v: clamp(back ? -key.v : key.v, l.lo, l.hi) }, l))
    }
    const fs = [...put.keys()].sort((a, b) => a - b)
    const [lo, hi] = [fs[0]!, fs[fs.length - 1]!]
    const kept = keysOf(l).filter((k) => k.f < lo || k.f > hi)
    changes.set(l.id, { keys: [...kept, ...put.values()].sort((a, b) => a.f - b.f) })
    picked[l.id] = fs
  }
  return { changes, picked }
}
