// The grade after a clip's five basic values: lift, gamma and gain per channel, curves and a LUT (pro editor, stage 4).
//
// A function of a picture, not of a clip: `gradeAt` reads a colour block at a frame, `gradeTable` turns the wheels and
// curves into one table per channel (0..255 in, 0..255 out), and the LUT follows it. The preview's shader reads the
// table; the render writes the same arithmetic out for ffmpeg's `lutrgb` (compose/color.rs). The Rust twin is
// `ovs-project` grade.rs, operation for operation; both are pinned by conformance/grade/tables.json.
// Pure. Plan: Open-VFX-Studio-dev docs/superpowers/plans/2026-12-22-pro-colour.md.
import { valueAt, type Keyed } from './keys.js'

/** A point of a curve: input and output, 0..1. */
export type CurvePoint = [number, number]

export const CHANNELS = ['R', 'G', 'B'] as const
export type Channel = (typeof CHANNELS)[number]
export const WHEELS = ['lift', 'gamma', 'gain'] as const
export type Wheel = (typeof WHEELS)[number]
export type WheelKey = `${Wheel}${Channel}`
export type CurveKey = 'curve' | `curve${Channel}`

/** The keyable fields of the grade, in the file's order: the nine wheel numbers and the LUT's strength. */
export const WHEEL_KEYS: readonly WheelKey[] = WHEELS.flatMap((w) => CHANNELS.map((c) => `${w}${c}` as const))
export const CURVE_KEYS: readonly CurveKey[] = ['curve', 'curveR', 'curveG', 'curveB']

/** Most points a curve holds. */
export const CURVE_POINTS_MAX = 16

/** The part of a colour block the grade reads. */
export type GradeFields = Partial<Record<WheelKey, Keyed>> & Partial<Record<CurveKey, CurvePoint[]>> & { lut?: string; lutStrength?: Keyed }

/** The grade at one frame, plain numbers: each wheel as red, green, blue (0 neutral). */
export type GradeValues = {
  lift: [number, number, number]
  gamma: [number, number, number]
  gain: [number, number, number]
  /** For every channel, after its own. */
  curve?: CurvePoint[]
  curveR?: CurvePoint[]
  curveG?: CurvePoint[]
  curveB?: CurvePoint[]
  /** The project path of a `.cube`, and how much of it shows (0..1). */
  lut?: string
  lutStrength: number
}

/** Whether a colour block uses a wheel, a curve or a LUT (at any value). */
export const hasGrade = (c: GradeFields): boolean => c.lut !== undefined || WHEEL_KEYS.some((w) => c[w] !== undefined) || CURVE_KEYS.some((n) => c[n] !== undefined)

/** The grade of a colour block at key time `k`; undefined when it uses none of these fields. */
export function gradeAt(c: GradeFields | undefined, k: number): GradeValues | undefined {
  if (!c || !hasGrade(c)) return undefined
  const wheel = (w: Wheel) => CHANNELS.map((ch) => valueAt(c[`${w}${ch}`] ?? 0, k)) as [number, number, number]
  const out: GradeValues = { lift: wheel('lift'), gamma: wheel('gamma'), gain: wheel('gain'), lutStrength: c.lut === undefined ? 0 : valueAt(c.lutStrength ?? 1, k) }
  for (const n of CURVE_KEYS) if (c[n] !== undefined) out[n] = c[n]
  if (c.lut !== undefined) out.lut = c.lut
  return out
}

/** One piece of a curve: from `x` on, `y + t*(m + t*(c2 + t*c3))` with `t` the way past `x`. */
export type CurvePiece = { x: number; y: number; m: number; c2: number; c3: number }

/** A curve's pieces: monotone cubics (Fritsch-Carlson), so it never rises above or falls below its points. Two points
 *  are a straight line. */
export function curvePieces(points: readonly CurvePoint[]): CurvePiece[] {
  const n = points.length
  const h: number[] = []
  const d: number[] = []
  for (let i = 0; i + 1 < n; i++) {
    const [x0, y0] = points[i]!
    const [x1, y1] = points[i + 1]!
    h.push(x1 - x0)
    d.push((y1 - y0) / (x1 - x0))
  }
  const m: number[] = []
  for (let i = 0; i < n; i++) {
    if (i === 0) m.push(d[0]!)
    else if (i === n - 1) m.push(d[n - 2]!)
    else if (d[i - 1]! * d[i]! <= 0) m.push(0)
    else {
      const w1 = 2 * h[i]! + h[i - 1]!
      const w2 = h[i]! + 2 * h[i - 1]!
      m.push((w1 + w2) / (w1 / d[i - 1]! + w2 / d[i]!))
    }
  }
  return h.map((hi, i) => ({
    x: points[i]![0],
    y: points[i]![1],
    m: m[i]!,
    c2: (3 * d[i]! - 2 * m[i]! - m[i + 1]!) / hi,
    c3: (m[i]! + m[i + 1]! - 2 * d[i]!) / (hi * hi),
  }))
}

/** A curve at `x`: held at its first and last point outside them. */
export function curveLevel(points: readonly CurvePoint[], x: number): number {
  const first = points[0]!
  const last = points[points.length - 1]!
  if (x < first[0]) return first[1]
  if (x >= last[0]) return last[1]
  return pieceAt(curvePieces(points), x)
}

/** `curveLevel` with the pieces worked out once. */
function curveFn(points: readonly CurvePoint[]): (x: number) => number {
  const first = points[0]!
  const last = points[points.length - 1]!
  const pieces = curvePieces(points)
  return (x) => (x < first[0] ? first[1] : x >= last[0] ? last[1] : pieceAt(pieces, x))
}

function pieceAt(pieces: readonly CurvePiece[], x: number): number {
  let i = 0
  while (i + 1 < pieces.length && pieces[i + 1]!.x <= x) i++
  const p = pieces[i]!
  const t = x - p.x
  return p.y + t * (p.m + t * (p.c2 + t * p.c3))
}

const clip01 = (v: number) => Math.min(Math.max(v, 0), 1)

/** The wheels of one channel on a level `x` (0..1): lift raises the dark end and leaves white, gain multiplies, gamma
 *  bends the middle (each -1..1, 0 neutral). */
export function wheelsAt(x: number, lift: number, gamma: number, gain: number): number {
  const l = 0.5 * lift
  return Math.pow(clip01((x + l * (1 - x)) * (1 + gain)), Math.pow(2, -gamma))
}

/** Whether the wheels and curves change nothing. */
export function isTableNeutral(g: GradeValues): boolean {
  return [...g.lift, ...g.gamma, ...g.gain].every((v) => v === 0) && CURVE_KEYS.every((n) => g[n] === undefined)
}

/** The table of the wheels and curves: 256 levels of red, then green, then blue. */
export function gradeTable(g: GradeValues): Uint8Array {
  const out = new Uint8Array(768)
  CHANNELS.forEach((ch, c) => {
    const curves = [g[`curve${ch}`], g.curve].filter((p): p is CurvePoint[] => p !== undefined).map(curveFn)
    for (let i = 0; i < 256; i++) {
      let v = wheelsAt(i / 255, g.lift[c]!, g.gamma[c]!, g.gain[c]!)
      for (const at of curves) v = at(v)
      out[c * 256 + i] = Math.floor(clip01(v) * 255 + 0.5)
    }
  })
  return out
}

/** The project path of a LUT: a `.cube` file directly under `luts/`, no `..`, `\`, `:` or control character. The Rust
 *  `is_lut_path`. */
export function isLutPath(p: string): boolean {
  if (!p.startsWith('luts/') || p.includes('..') || /[\\:\p{Cc}]/u.test(p)) return false
  const name = p.slice('luts/'.length)
  return !name.includes('/') && name.length > '.cube'.length && name.toLowerCase().endsWith('.cube')
}
