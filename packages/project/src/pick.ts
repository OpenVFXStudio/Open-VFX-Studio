// "One colour only": the part of a picture a clip's colour block changes (its `pick`, a colour, with a range and a soft
// edge). How far a pixel's colour is from the picked one goes by the ratios of its levels (their logarithm), so a red
// coat is one colour from its lit side to its shadow; another hue is far, a paler one of the same hue half as far (a grey
// is always another), and brightness counts little, unless the picked colour is a grey, where it is all there is.
//
// The distance is a table (`pickTable`) which the preview's shader and the render (ffmpeg's `lut3d`) read alike;
// `pickLevel` makes it a share by range and edge. The Rust twin is `ovs-project` pick.rs, operation for operation; both
// are pinned by conformance/grade/pick.json. Pure.
import { valueAt, type Keyed } from './keys.js'

/** The pick at one frame, plain numbers. */
export type PickValues = { color: string; range: number; edge: number; invert: boolean }

/** What a colour block holds of it. */
export type PickFields = { pick?: string; pickRange?: Keyed; pickEdge?: Keyed; pickInvert?: boolean }
export const PICK_KEYS = ['pick', 'pickRange', 'pickEdge', 'pickInvert'] as const
export const PICK_DEFAULTS = { range: 0.2, edge: 0.1 } as const

/** The pick of a colour block at key time `k`; undefined when it has none. */
export function pickAt(c: PickFields | undefined, k: number): PickValues | undefined {
  if (c?.pick === undefined) return undefined
  return { color: c.pick, range: valueAt(c.pickRange ?? PICK_DEFAULTS.range, k), edge: valueAt(c.pickEdge ?? PICK_DEFAULTS.edge, k), invert: c.pickInvert === true }
}

/** Points a side of the table. */
export const PICK_SIZE = 33
/** The logarithm's foot: what keeps the noise of near black from being a strong colour. */
const FOOT = 1 / 16
const WHOLE = Math.log2((1 + FOOT) / FOOT)
/** The distance shown as 1: further is as far. */
const FAR = 0.6
/** How far any grey is from a colour that is none, however dull it is: a new pick stops before that. */
const GREY = 0.35

/** A level 0..1 on the scale the distance is measured on, 0..1. */
export const pickScale = (c: number): number => Math.log2((c + FOOT) / FOOT) / WHOLE

/** The distance as three sums: with `s` the `pickScale` of a colour's red, green and blue, it is the length of
 *  `rows[i]·s - at[i]`. */
export type PickAxes = { rows: [number, number, number][]; at: [number, number, number] }

export function pickAxes(color: string): PickAxes {
  const s = [1, 3, 5].map((i) => pickScale(parseInt(color.slice(i, i + 2), 16) / 255)) as [number, number, number]
  const [r6, r2] = [Math.sqrt(6), Math.sqrt(2)]
  // How far from grey, two ways, and how bright.
  const a: [number, number, number] = [2 / r6, -1 / r6, -1 / r6]
  const b: [number, number, number] = [0, 1 / r2, -1 / r2]
  const dot = (w: readonly number[]): number => w[0]! * s[0] + w[1]! * s[1] + w[2]! * s[2]
  const [a0, b0] = [dot(a), dot(b)]
  const far = Math.sqrt(a0 * a0 + b0 * b0)
  // 0 for a grey, 1 for a plain colour.
  const plain = Math.min(1, far / 0.15)
  const [x, y] = far > 0 ? [a0 / far, b0 / far] : [1, 0]
  const paler = (1 - 0.5 * plain) / FAR
  // A dull colour lies near the greys, so its hue is looked at closer; not that of a grey, which is noise.
  const hued = Math.min(1, Math.max(0, (far - 0.02) / 0.04))
  const closer = far > 0 ? 1 + hued * (Math.max(1, GREY / (paler * far)) - 1) : 1
  const along = closer * paler
  const across = closer / FAR
  const bright = (0.6 - 0.45 * plain) / FAR / 3
  const rows = [
    [0, 1, 2].map((i) => along * (x * a[i]! + y * b[i]!)),
    [0, 1, 2].map((i) => across * (x * b[i]! - y * a[i]!)),
    [bright, bright, bright],
  ] as [number, number, number][]
  return { rows, at: rows.map(dot) as [number, number, number] }
}

/** The distance of `PICK_SIZE`³ colours from the picked one, 0..255 (255: as far or further), red fastest. */
export function pickTable(color: string): Uint8Array {
  const { rows, at } = pickAxes(color)
  const s = Array.from({ length: PICK_SIZE }, (_, i) => pickScale(i / (PICK_SIZE - 1)))
  const out = new Uint8Array(PICK_SIZE ** 3)
  let n = 0
  for (const b of s)
    for (const g of s)
      for (const r of s) {
        let sum = 0
        for (let i = 0; i < 3; i++) {
          const d = rows[i]![0] * r + rows[i]![1] * g + rows[i]![2] * b - at[i]!
          sum += d * d
        }
        out[n++] = Math.floor(Math.min(1, Math.sqrt(sum)) * 255 + 0.5)
      }
  return out
}

/** How much of a pixel at distance `d` (0..255) is picked, 0..255: all of it up to `range`, none from `range + edge` on. */
export function pickLevel(d: number, v: Pick<PickValues, 'range' | 'edge' | 'invert'>): number {
  const far = (v.range + v.edge) * 255
  const on = v.edge > 0 ? Math.floor(Math.min(1, Math.max(0, (far - d) / (v.edge * 255))) * 255 + 0.5) : d <= far ? 255 : 0
  return v.invert ? 255 - on : on
}
