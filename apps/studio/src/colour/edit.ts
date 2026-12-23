// The Colour tab's arithmetic (pro editor, stage 4): a wheel's puck and its three numbers, copying a grade, resetting.
// Pure; every change ends as one `setItem` with a `color` patch, where null takes a value away.
import type { AdjustmentItem, ClipItem, Color, Keyed, Op, Sequence } from '@ovs/project'
import { CHANNELS, CURVE_KEYS, WHEEL_KEYS, type CurvePoint, type Wheel, type WheelKey } from '@ovs/project/grade'
import { isKeyed, valueAt } from '@ovs/project/keys'
import { PICK_KEYS } from '@ovs/project/pick'
import { editKeyed } from '../keyed'

export type ColorPatch = { [K in keyof Color]?: Color[K] | null }
export type Rgb = [number, number, number]

/** The five values above the wheels. */
export const BASIC_KEYS = ['exposure', 'contrast', 'saturation', 'temperature', 'vibrance'] as const
const LUT_KEYS = ['lut', 'lutStrength'] as const
export const COLOUR_KEYS: readonly (keyof Color)[] = [...BASIC_KEYS, ...WHEEL_KEYS, ...CURVE_KEYS, ...LUT_KEYS, ...PICK_KEYS]
/** What changes nothing by itself: how much of a LUT shows, and the one colour the rest is kept to. */
const HOW: readonly (keyof Color)[] = ['lutStrength', ...PICK_KEYS]

const limit = (v: number) => Math.min(1, Math.max(-1, v))
/** As the file keeps them: three places are finer than a level. */
export const tidy = (v: number): number => {
  const r = Math.round(limit(v) * 1000) / 1000
  return r === 0 ? 0 : r
}

// ---- the wheels ---------------------------------------------------------------------------------------------------

/** Where red, green and blue lie on a wheel (degrees, counter-clockwise from the right): as on the vectorscope, so the
 *  trace moves the way the puck does. */
export const HUES: Rgb = [103, 223, 343]
/** How far off the mean a channel is with the puck at the rim. */
export const RIM = 0.5
const AXES = HUES.map((a) => [Math.cos((a * Math.PI) / 180), Math.sin((a * Math.PI) / 180)] as const)

/** The puck of a wheel's three numbers: `x` right and `y` up, 1 at the rim, and `level`, their mean. */
export function puckOf(v: Rgb): { x: number; y: number; level: number } {
  const level = (v[0] + v[1] + v[2]) / 3
  let x = 0
  let y = 0
  v.forEach((n, i) => {
    x += ((n - level) * AXES[i]![0] * 2) / 3 / RIM
    y += ((n - level) * AXES[i]![1] * 2) / 3 / RIM
  })
  return { x, y, level }
}

/** The three numbers of a puck, held inside the wheel. */
export function valuesOf(x: number, y: number, level: number): Rgb {
  const r = Math.max(1, Math.hypot(x, y))
  return AXES.map(([ax, ay]) => tidy(level + ((x * ax + y * ay) / r) * RIM)) as Rgb
}

export const wheelKeys = (w: Wheel): [WheelKey, WheelKey, WheelKey] => CHANNELS.map((c) => `${w}${c}` as const) as [WheelKey, WheelKey, WheelKey]
/** A wheel's numbers at key time `k`. */
export const wheelAt = (c: Color | undefined, w: Wheel, k: number): Rgb => wheelKeys(w).map((n) => valueAt(c?.[n] ?? 0, k)) as Rgb

/** The patch that gives values at key time `k`: a keyed one gets a key there, a plain 0 goes. `same`: a value it has
 *  already is given too (the other chosen clips may have another). */
export function wheelPatch(c: Color | undefined, next: Partial<Record<WheelKey, number>>, k: number, same = false): ColorPatch {
  const out: ColorPatch = {}
  for (const n of WHEEL_KEYS) {
    const v = next[n]
    if (v === undefined) continue
    const had = c?.[n]
    if (!same && v === valueAt(had ?? 0, k)) continue
    const to = editKeyed(had ?? 0, k, v)
    out[n] = to === 0 ? null : to
  }
  return out
}

// ---- curves -------------------------------------------------------------------------------------------------------

export const STRAIGHT: CurvePoint[] = [
  [0, 0],
  [1, 1],
]
const GAP = 0.01
const unit = (v: number) => Math.round(Math.min(1, Math.max(0, v)) * 1000) / 1000
/** A curve as it is stored: a straight one is no curve. */
export const storedCurve = (p: CurvePoint[]): CurvePoint[] | null => (JSON.stringify(p) === JSON.stringify(STRAIGHT) ? null : p)
/** Point `i` moved to `x`, `y`, kept between its neighbours. */
export function movePoint(p: readonly CurvePoint[], i: number, x: number, y: number): CurvePoint[] {
  const lo = i > 0 ? p[i - 1]![0] + GAP : 0
  const hi = i < p.length - 1 ? p[i + 1]![0] - GAP : 1
  return p.map((q, n) => (n === i ? [unit(Math.min(hi, Math.max(lo, x))), unit(y)] : q))
}
/** A new point; null when there is no room beside another. */
export function addPoint(p: readonly CurvePoint[], x: number, y: number): { points: CurvePoint[]; at: number } | null {
  if (p.some((q) => Math.abs(q[0] - x) < GAP)) return null
  const at = p.filter((q) => q[0] < x).length
  return { points: [...p.slice(0, at), [unit(x), unit(y)], ...p.slice(at)], at }
}

// ---- whole grades -------------------------------------------------------------------------------------------------

/** Whether a clip's colour block changes nothing (or is not there). */
export const isPlain = (c: Color | undefined): boolean => !c || COLOUR_KEYS.every((k) => HOW.includes(k) || c[k] === undefined || c[k] === 0)

/** A clip's colour at key time `k` as plain values, to copy: keys belong to the clip they were made on. */
export function gradeCopy(c: Color | undefined, k: number): Color {
  const out: Record<string, unknown> = {}
  for (const n of COLOUR_KEYS) {
    const v = c?.[n]
    if (v === undefined) continue
    if (typeof v === 'string' || typeof v === 'boolean' || Array.isArray(v)) out[n] = v
    else {
      const plain = Math.round(valueAt(v as Keyed, k) * 1000) / 1000
      if (plain !== 0 || HOW.includes(n)) out[n] = plain
    }
  }
  return out as Color
}

/** The patch that makes a clip's colour `to` and nothing else. */
export function replaceColour(had: Color | undefined, to: Color): ColorPatch {
  const out: Record<string, unknown> = { ...to }
  for (const k of COLOUR_KEYS) if (to[k] === undefined && had?.[k] !== undefined) out[k] = null
  return out as ColorPatch
}

/** The ops that give clips `ids` of a sequence the colour `to`; locked tracks and clips without a picture are left. */
export function pasteOps(seq: Sequence, ids: readonly string[], to: Color, hasPicture: (c: ClipItem | AdjustmentItem) => boolean): Op[] {
  const out: Op[] = []
  for (const t of seq.tracks) {
    if (t.kind !== 'video' || t.locked) continue
    for (const i of t.items) {
      if ((i.type !== 'clip' && i.type !== 'adjustment') || !ids.includes(i.id) || !hasPicture(i)) continue
      const color = replaceColour(i.color, to)
      if (Object.keys(color).length) out.push({ op: 'setItem', sequence: seq.id, item: i.id, patch: { color }, expect: i.version } as Op)
    }
  }
  return out
}

/** Takes these values away: those that are there, or that another chosen clip has (`others`). */
export function clearPatch(c: Color | undefined, keys: readonly (keyof Color)[], others: readonly (Color | undefined)[] = []): ColorPatch {
  return Object.fromEntries(keys.filter((k) => c?.[k] !== undefined || others.some((o) => o?.[k] !== undefined)).map((k) => [k, null])) as ColorPatch
}
