// A LUT as SVG filters can draw it. The backdrop of an adjustment clip takes nothing else, and they have no table over
// three channels: so the LUT is brought down to a curve for each channel, a matrix with an offset and curves again,
// fitted to its points by least squares. Most looks (contrast, tints, split tones, less or more colour) come within a
// level or two; one that turns single hues does not, and `off` says by how much. The render draws the LUT itself, and so
// does the preview on a clip of its own (grade.frag).
import type { LutPixels } from '@ovs/scene/grade-gl'

type Rgb = [number, number, number]
/** Curves have their knots at equal steps over 0..1 and straight lines between them, as `tableValues` do. */
export type LutFit = {
  before: [number[], number[], number[]]
  /** For red, green and blue: the shares of red, green and blue, and what is added. */
  matrix: [number, number, number, number][]
  after: [number[], number[], number[]]
  /** How far it is from the LUT in 8-bit levels, on average over the colours a picture has most (those near grey). */
  off: number
}

const clamp = (n: number): number => Math.min(1, Math.max(0, n))

/** The LUT at a colour, between its points as `lut3d` works it out (tetrahedra). */
export function lutAt(l: LutPixels, rgb: Rgb): Rgb {
  const n = l.size
  const half = (l.height / 2) * l.width * 4
  const at = rgb.map((v) => clamp(v) * (n - 1))
  const lo = at.map((v) => Math.min(n - 2, Math.floor(v)))
  const f = at.map((v, i) => v - lo[i]!)
  const point = (p: number[]): Rgb => {
    const i = (((p[2]! >> 3) * n + p[1]!) * l.width + (p[2]! % 8) * n + p[0]!) * 4
    return [0, 1, 2].map((c) => (l.data[i + c]! * 256 + l.data[half + i + c]!) / 65535) as Rgb
  }
  // From the low corner to the high one, along the channel that is furthest first.
  const order = [0, 1, 2].sort((a, b) => f[b]! - f[a]!)
  const p = [...lo]
  let out = point(p).map((v) => v * (1 - f[order[0]!]!)) as Rgb
  order.forEach((axis, i) => {
    p[axis]!++
    const share = f[axis]! - (i < 2 ? f[order[i + 1]!]! : 0)
    const v = point(p)
    out = out.map((o, c) => o + v[c]! * share) as Rgb
  })
  return out
}

const KNOTS = 13
const STEPS = 9
/** Parameters in order: the curves before (3 × KNOTS), the matrix (3 × 4), the curves after (3 × KNOTS). */
const MATRIX = 3 * KNOTS
const AFTER = MATRIX + 12
const COUNT = AFTER + 3 * KNOTS
/** What a bend of a curve costs, so knots no colour reaches lie on a line with the others. */
const BEND = 0.02

/** Where `x` lies among the knots: the one before it and the way to the next. */
const place = (x: number): [number, number] => {
  const at = clamp(x) * (KNOTS - 1)
  const i = Math.min(KNOTS - 2, Math.floor(at))
  return [i, at - i]
}
const curveAt = (p: ArrayLike<number>, from: number, x: number): number => {
  const [i, t] = place(x)
  return p[from + i]! * (1 - t) + p[from + i + 1]! * t
}
/** The three steps with their limits, as the filters have them. */
function through(p: ArrayLike<number>, rgb: Rgb): Rgb {
  const x = rgb.map((v, c) => clamp(curveAt(p, c * KNOTS, v)))
  return [0, 1, 2].map((o) => {
    const m = MATRIX + o * 4
    return clamp(curveAt(p, AFTER + o * KNOTS, p[m]! * x[0]! + p[m + 1]! * x[1]! + p[m + 2]! * x[2]! + p[m + 3]!))
  }) as Rgb
}

const known = new WeakMap<LutPixels, LutFit>()

/** The fit of a LUT, worked out once (a few tens of milliseconds). */
export function fitLut(l: LutPixels): LutFit {
  const had = known.get(l)
  if (had) return had
  const made = fit((c) => lutAt(l, c))
  known.set(l, made)
  return made
}

export function fit(lut: (c: Rgb) => Rgb): LutFit {
  const samples: { rgb: Rgb; to: Rgb; weight: number }[] = []
  for (let b = 0; b < STEPS; b++)
    for (let g = 0; g < STEPS; g++)
      for (let r = 0; r < STEPS; r++) {
        const rgb = [r, g, b].map((v) => v / (STEPS - 1)) as Rgb
        // Pictures are mostly muted colours; a full red in the LUT's corner counts for little.
        const colourful = Math.max(...rgb) - Math.min(...rgb)
        samples.push({ rgb, to: lut(rgb), weight: 0.08 + Math.exp(-3 * colourful) })
      }
  const total = samples.reduce((s, x) => s + x.weight, 0)
  const apart = (p: ArrayLike<number>, power: 1 | 2): number =>
    samples.reduce((s, x) => {
      const y = through(p, x.rgb)
      return s + (x.weight / total) * y.reduce((d, v, c) => d + Math.abs(v - x.to[c]!) ** power, 0)
    }, 0)
  const bends = (visit: (i: number) => void) => {
    for (const from of [0, KNOTS, 2 * KNOTS, AFTER, AFTER + KNOTS, AFTER + 2 * KNOTS]) for (let i = 1; i < KNOTS - 1; i++) visit(from + i)
  }
  const cost = (p: Float64Array): number => {
    let c = apart(p, 2)
    bends((i) => (c += (BEND * (p[i - 1]! - 2 * p[i]! + p[i + 1]!)) ** 2))
    return c
  }

  // It starts as no change at all.
  let p = new Float64Array(COUNT)
  for (let c = 0; c < 3; c++) {
    for (let i = 0; i < KNOTS; i++) p[c * KNOTS + i] = p[AFTER + c * KNOTS + i] = i / (KNOTS - 1)
    p[MATRIX + c * 5] = 1
  }
  let now = cost(p)
  let damp = 1e-3
  for (let round = 0; round < 40 && now > 1e-7; round++) {
    // Levenberg-Marquardt: the slopes of every colour by the few parameters it touches.
    const a = Array.from({ length: COUNT }, () => new Float64Array(COUNT + 1))
    const add = (row: [number, number][], off: number, weight: number) => {
      for (const [i, x] of row) {
        for (const [k, y] of row) a[i]![k]! += weight * x * y
        a[i]![COUNT]! -= weight * x * off
      }
    }
    for (const s of samples) {
      const x = s.rgb.map((v, c) => clamp(curveAt(p, c * KNOTS, v)))
      for (let o = 0; o < 3; o++) {
        const m = MATRIX + o * 4
        const u = p[m]! * x[0]! + p[m + 1]! * x[1]! + p[m + 2]! * x[2]! + p[m + 3]!
        const [i, t] = place(u)
        const at = AFTER + o * KNOTS + i
        const slope = (p[at + 1]! - p[at]!) * (KNOTS - 1)
        const row: [number, number][] = [[at, 1 - t], [at + 1, t], [m + 3, slope]]
        for (let c = 0; c < 3; c++) {
          row.push([m + c, slope * x[c]!])
          const [k, w] = place(s.rgb[c]!)
          row.push([c * KNOTS + k, slope * p[m + c]! * (1 - w)], [c * KNOTS + k + 1, slope * p[m + c]! * w])
        }
        add(row, clamp(p[at]! * (1 - t) + p[at + 1]! * t) - s.to[o]!, s.weight / total)
      }
    }
    bends((i) => add([[i - 1, 1], [i, -2], [i + 1, 1]], p[i - 1]! - 2 * p[i]! + p[i + 1]!, BEND ** 2))
    const was = now
    for (; damp < 1e8; damp *= 5) {
      const step = solve(a, damp)
      const q = p.map((v, i) => v + step[i]!)
      const c = cost(q)
      if (c < now) {
        p = q
        now = c
        damp = Math.max(1e-7, damp * 0.2)
        break
      }
    }
    if (was - now < was * 1e-4) break
  }
  const curves = (from: number) => [0, 1, 2].map((c) => Array.from(p.slice(from + c * KNOTS, from + (c + 1) * KNOTS), clamp)) as LutFit['before']
  return {
    before: curves(0),
    matrix: [0, 1, 2].map((o) => Array.from(p.slice(MATRIX + o * 4, MATRIX + o * 4 + 4)) as LutFit['matrix'][number]),
    after: curves(AFTER),
    off: (apart(p, 1) / 3) * 255,
  }
}

/** Gauss elimination of `a` (its last column the right side) with its diagonal raised by `damp`. */
function solve(a: Float64Array[], damp: number): Float64Array {
  const n = a.length
  const m = a.map((row, i) => {
    const r = row.slice()
    // Nothing depends on some knots: they stay where they are.
    r[i] = r[i]! * (1 + damp) + 1e-9
    return r
  })
  for (let i = 0; i < n; i++) {
    const row = m[i]!
    for (let k = i + 1; k < n; k++) {
      const f = m[k]![i]! / row[i]!
      if (f === 0) continue
      for (let c = i; c <= n; c++) m[k]![c]! -= f * row[c]!
    }
  }
  const out = new Float64Array(n)
  for (let i = n - 1; i >= 0; i--) {
    let v = m[i]![n]!
    for (let k = i + 1; k < n; k++) v -= m[i]![k]! * out[k]!
    out[i] = v / m[i]![i]!
  }
  return out
}

/** A colour through the fit. */
export const fitAt = (f: LutFit, rgb: Rgb): Rgb => through([...f.before.flat(), ...f.matrix.flat(), ...f.after.flat()], rgb)

/** One SVG filter primitive (the shape of adjust.ts's). */
type Primitive = { tag: string; at: Record<string, string>; inside?: Primitive[] }
const num = (n: number): string => String(Math.round(n * 1e6) / 1e6)

/** The LUT on the picture `from`, mixed by its strength (0..1); the result is called `result`. */
export function lutFilter(f: LutFit, strength: number, from: string, result = 'lut'): Primitive[] {
  const s = clamp(strength)
  if (s === 0) return []
  const curves = (of: LutFit['before'], source: string, to: string): Primitive => ({
    tag: 'feComponentTransfer',
    at: { in: source, result: to },
    inside: (['feFuncR', 'feFuncG', 'feFuncB'] as const).map((tag, i) => ({ tag, at: { type: 'table', tableValues: of[i]!.map(num).join(' ') } })),
  })
  const rows = f.matrix.map(([r, g, b, plus]) => `${num(r)} ${num(g)} ${num(b)} 0 ${num(plus)}`).join(' ')
  const out: Primitive[] = [
    curves(f.before, from, `${result}-1`),
    { tag: 'feColorMatrix', at: { in: `${result}-1`, type: 'matrix', values: `${rows} 0 0 0 1 0`, result: `${result}-2` } },
    curves(f.after, `${result}-2`, s === 1 ? result : `${result}-3`),
  ]
  if (s < 1) out.push({ tag: 'feComposite', at: { in: from, in2: `${result}-3`, operator: 'arithmetic', k1: '0', k2: num(1 - s), k3: num(s), k4: '0', result } })
  return out
}
