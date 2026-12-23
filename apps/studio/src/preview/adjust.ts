// An adjustment clip in the preview: its colour and washes as one SVG filter on what is beneath it (the page's own
// backdrop, scenes and captions included), and its moves as moves of every layer beneath it. The render puts the same
// numbers through ffmpeg (ovs-render compose/graph.rs `beneath_part`, compose/color.rs);
// crates/ovs-render/tests/adjust_parity.rs draws a chart both ways and compares them.
import { gradeTable, isTableNeutral } from '@ovs/project/grade'
import type { FrameValues } from '@ovs/project/values'
import { pickedOnly } from '../colour/pickFilter'
import type { LutPixels } from '@ovs/scene/grade-gl'
import { fitLut, lutFilter } from '../colour/lutFit'
import type { PlayerLayer } from './player'

/** One filter primitive: its element, its attributes and what is inside it. */
export type Primitive = { tag: string; at: Record<string, string>; inside?: Primitive[] }

const clamp = (n: number, lo = 0, hi = 1): number => Math.min(hi, Math.max(lo, n))
const num = (n: number): string => String(Math.round(n * 1e6) / 1e6)

/** libavfilter/vf_colortemperature.c `kelvin2rgb`, for the two temperatures the render mixes in (color.rs). */
function kelvin(k: number): [number, number, number] {
  const t = k / 100
  if (t <= 66) return [1, clamp(0.39008157876901960784 * Math.log(t) - 0.63184144378862745098), t >= 66 ? 1 : t <= 19 ? 0 : clamp(0.54320678911019607843 * Math.log(t - 10) - 1.19625408914)]
  return [clamp(1.29293618606274509804 * (t - 60) ** -0.1332047592), clamp(1.12989086089529411765 * (t - 60) ** -0.0755148492), 1]
}

const LEVELS = Array.from({ length: 256 }, (_, i) => i / 255)

/** A picture's channels each through its own curve, given as its value at every 8-bit level. */
function curves(of: (channel: 0 | 1 | 2, c: number) => number): Primitive {
  const table = (ch: 0 | 1 | 2) => LEVELS.map((c) => num(of(ch, c))).join(' ')
  return {
    tag: 'feComponentTransfer',
    at: {},
    inside: (['feFuncR', 'feFuncG', 'feFuncB'] as const).map((tag, i) => ({ tag, at: { type: 'table', tableValues: table(i as 0 | 1 | 2) } })),
  }
}

/** The same row for red, green and blue: a grey picture of one weighted sum. */
const grey = (r: number, g: number, b: number, plus = 0): string => `${`${num(r)} ${num(g)} ${num(b)} 0 ${num(plus)} `.repeat(3)}0 0 0 0 1`

/** `k1*a*b + k2*a + k3*b + k4` of two pictures. */
const mix = (a: string, b: string, k: [number, number, number, number], result: string): Primitive => ({
  tag: 'feComposite',
  at: { in: a, in2: b, operator: 'arithmetic', k1: num(k[0]), k2: num(k[1]), k3: num(k[2]), k4: num(k[3]), result },
})
const matrix = (from: string, values: string, result: string): Primitive => ({ tag: 'feColorMatrix', at: { in: from, type: 'matrix', values, result } })

/**
 * Vibrance (libavfilter/vf_vibrance.c, grade.frag): `luma + (c - luma) * k`, `k` following how colourful the pixel is.
 * A filter keeps 0..1 between its steps, so the two products are worked out scaled down and one of them upside down.
 */
function vibrance(i: number, from: string): Primitive[] {
  const one = (n: 0 | 1 | 2, to: string) => matrix(from, grey(n === 0 ? 1 : 0, n === 1 ? 1 : 0, n === 2 ? 1 : 0), to)
  const blend = (a: string, b: string, mode: string, result: string): Primitive => ({ tag: 'feBlend', at: { in: a, in2: b, mode, result } })
  // `plain` = 1 - (max - min): 1 for a grey, 0 for a full colour.
  const out: Primitive[] = [
    one(0, 'vr'), one(1, 'vg'), one(2, 'vb'),
    blend('vr', 'vg', 'lighten', 'vhi1'), blend('vhi1', 'vb', 'lighten', 'vhi'),
    blend('vr', 'vg', 'darken', 'vlo1'), blend('vlo1', 'vb', 'darken', 'vlo'),
    matrix('vhi', grey(-1, 0, 0, 1), 'vnot'),
    mix('vnot', 'vlo', [0, 1, 1, 0], 'plain'),
    matrix(from, grey(0.212656, 0.715158, 0.072186), 'luma'),
  ]
  if (i < 0) {
    // Towards the luma by d = -i * plain.
    out.push(matrix('plain', grey(i, 0, 0, 1), 'keep'), matrix('plain', grey(-i, 0, 0, 0), 'give'))
    out.push(mix(from, 'keep', [1, 0, 0, 0], 'kept'), mix('luma', 'give', [1, 0, 0, 0], 'given'), mix('kept', 'given', [0, 1, 1, 0], 'vibrance'))
  } else {
    // Away from it by d = i * (2 - plain), 0..2i: c*(1 + d)/s and 1 - luma*d/s, s = 1 + 2i the most (1 + d) can be.
    const s = 1 + 2 * i
    out.push(matrix('plain', grey(-i / s, 0, 0, 1), 'keep'), matrix('plain', grey(-i / s, 0, 0, (2 * i) / s), 'give'))
    // Upside down by a matrix of its own: `arithmetic` works on the alpha too, and 1 - a*b of two solid pictures is a
    // picture that is not there.
    out.push(mix(from, 'keep', [1, 0, 0, 0], 'kept'), mix('luma', 'give', [1, 0, 0, 0], 'taken'), matrix('taken', grey(-1, 0, 0, 1), 'given'))
    out.push(mix('kept', 'given', [0, s, s, -s], 'vibrance'))
  }
  return out
}

/** The filter that changes a picture as the render's colour filters and washes do with these values, in their order;
 *  empty when they change nothing. `lut`: the points of the LUT they name, once read. */
export function adjustFilter(v: FrameValues, lut?: LutPixels): Primitive[] {
  const out: Primitive[] = []
  let from = 'SourceGraphic'
  const add = (p: Primitive, result: string) => {
    out.push({ ...p, at: { in: from, ...p.at, result } })
    from = result
  }
  if (v.exposure !== 0 || v.contrast !== 0 || v.temperature !== 0) {
    const a = (1 + v.contrast) * 2 ** v.exposure
    const b = 0.5 * (1 - (1 + v.contrast))
    const warm = v.temperature === 0 ? [1, 1, 1] : kelvin(v.temperature > 0 ? 3500 : 12000).map((k) => 1 + (k - 1) * Math.min(1, Math.abs(v.temperature)))
    add(curves((ch, c) => clamp(clamp(a * c + b) * warm[ch]!)), 'light')
  }
  if (v.saturation !== 0) {
    const sat = 1 + clamp(v.saturation, -1, 1)
    const [r, g, b] = [0.333, 0.334, 0.333].map((w) => (1 - sat) * w) as [number, number, number]
    const row = (i: number) => [r, g, b].map((w, k) => num(w + (k === i ? sat : 0))).join(' ') + ' 0 0'
    add(matrix(from, `${row(0)} ${row(1)} ${row(2)} 0 0 0 1 0`, 'saturation'), 'saturation')
  }
  if (v.vibrance !== 0) {
    out.push(...vibrance(clamp(v.vibrance, -2, 2), from))
    from = 'vibrance'
  }
  // The wheels and curves are a table already.
  if (v.grade && !isTableNeutral(v.grade)) {
    const t = gradeTable(v.grade)
    add(curves((ch, c) => t[ch * 256 + Math.round(c * 255)]! / 255), 'graded')
  }
  // A LUT comes as near as filters can (lutFit.ts).
  if (lut && v.grade?.lut !== undefined && v.grade.lutStrength > 0) {
    out.push(...lutFilter(fitLut(lut), v.grade.lutStrength, from))
    from = 'lut'
  }
  // All of that near one colour only.
  if (v.pick && from !== 'SourceGraphic') {
    out.push(...pickedOnly(v.pick, from))
    from = 'picked'
  }
  const washes = v.washes.filter((w) => w.amount > 0)
  if (washes.length > 0) {
    const rgb = washes.map((w) => [1, 3, 5].map((i) => (/^#[0-9a-fA-F]{6}$/.test(w.color) ? parseInt(w.color.slice(i, i + 2), 16) / 255 : 1)))
    add(curves((ch, c) => washes.reduce((x, w, i) => x + (rgb[i]![ch]! - x) * clamp(w.amount), c)), 'washed')
  }
  return out
}

/** The filter as SVG text (the parity test's page is made of it). */
export function filterMarkup(ps: readonly Primitive[]): string {
  const attrs = (at: Record<string, string>) => Object.entries(at).map(([k, v]) => ` ${k}="${v}"`).join('')
  return ps.map((p) => `<${p.tag}${attrs(p.at)}>${p.inside ? filterMarkup(p.inside) : ''}</${p.tag}>`).join('')
}

/** Whether an adjustment moves or resizes the picture. One kept to drawn shapes changes the look there and moves
 *  nothing. */
export const moves = ({ values: v, shapes }: PlayerLayer): boolean => !shapes?.length && (v.x !== 0 || v.y !== 0 || v.scale !== 1)

/**
 * The layers with every adjustment's moves worked into the ones beneath it: the picture is scaled about the frame's
 * middle and shifted as a whole, which is each layer scaled and shifted the same way. (The elements cannot be put into
 * one box and that moved: a scene's page loads again when its frame changes place in the document.) `bounds`, what the
 * editor's boxes go by, stays where the layer itself is, but for a blur's: they are its picture.
 */
export function withAdjustments(layers: PlayerLayer[], W: number, H: number): PlayerLayer[] {
  if (!layers.some((l) => l.type === 'adjustment' && moves(l))) return layers
  const out = [...layers]
  layers.forEach((a, i) => {
    if (a.type !== 'adjustment' || !moves(a)) return
    const { x, y, scale } = a.values
    for (let k = 0; k < i; k++) {
      const l = out[k]!
      if (l.type === 'audio' || l.type === 'adjustment') continue
      // A transition's two sides are put together in the frame's own size, then moved as one picture.
      if (l.cut) {
        const was = l.cut.moved ?? { x: 0, y: 0, scale: 1 }
        out[k] = { ...l, cut: { ...l.cut, moved: { x: was.x * scale + x / W, y: was.y * scale + y / H, scale: was.scale * scale } } }
        continue
      }
      const values = { ...l.values, x: l.values.x * scale + x, y: l.values.y * scale + y, scale: l.values.scale * scale }
      if (l.type === 'blur') {
        const at = (n: number, side: number, by: number) => 0.5 + (n - 0.5) * scale + by / side
        const b = l.bounds
        out[k] = { ...l, values, strength: l.strength * scale, bounds: { x: at(b.x, W, x), y: at(b.y, H, y), w: b.w * scale, h: b.h * scale } }
      } else out[k] = { ...l, values }
    }
  })
  return out
}
