// The light a picture throws on what hangs before it: the film and the letters take its colour, as they would in its room.

/** Its strongest colour (hue in degrees, how strong) and how light it is, in OKLCH. */
export type Mood = { L: number; C: number; h: number }
type Three = [number, number, number]
export type Light = { key: Three; amb: Three; low: Three; sky: Three; floor: Three; side: Three; faint: number }

const lin = (v: number) => ((v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)

/** From a small copy of the picture (RGBA). */
export function mood(px: ArrayLike<number>): Mood {
  const weight = new Float64Array(24)
  const a = new Float64Array(24)
  const b = new Float64Array(24)
  let L = 0
  for (let i = 0; i < px.length; i += 4) {
    const [r, g, bl] = [lin(px[i]!), lin(px[i + 1]!), lin(px[i + 2]!)]
    const l = Math.cbrt(0.4122 * r + 0.5363 * g + 0.0815 * bl)
    const m = Math.cbrt(0.2119 * r + 0.6807 * g + 0.1074 * bl)
    const s = Math.cbrt(0.0883 * r + 0.2817 * g + 0.63 * bl)
    const x = 1.978 * l - 2.4286 * m + 0.4506 * s
    const y = 0.0259 * l + 0.7828 * m - 0.8087 * s
    const C = Math.hypot(x, y)
    const k = Math.floor(((Math.atan2(y, x) / (2 * Math.PI) + 1) % 1) * 24)
    L += 0.2105 * l + 0.7936 * m - 0.0041 * s
    weight[k]! += C * C
    a[k]! += C * x * C
    b[k]! += C * y * C
  }
  const two = (v: Float64Array, k: number) => v[k]! + v[(k + 1) % 24]!
  let best = 0
  for (let k = 1; k < 24; k++) if (two(weight, k) > two(weight, best)) best = k
  const w = two(weight, best) || 1
  const [x, y] = [two(a, best) / w, two(b, best) / w]
  return { L: L / (px.length / 4), C: Math.hypot(x, y), h: ((Math.atan2(y, x) * 180) / Math.PI + 360) % 360 }
}

/** The studio's own light, on the green screen. */
export const STUDIO: Light = { key: [1.42, 1.42, 1.38], amb: [0.36, 0.38, 0.36], low: [0.2, 0.26, 0.22], sky: [0.5, 0.52, 0.5], floor: [0.05, 0.2, 0.13], side: [0.62, 0.9, 0.74], faint: 0.34 }

/** The light of a picture. `behind`: how light it is behind the name (home/hang.ts); the lighter, the more the film there shows. */
export function lightOf(m: Mood, behind: number): Light {
  const mix = (p: number, q: number, k: number) => p + (q - p) * k
  const a = (m.h * Math.PI) / 180
  const C = Math.min(m.C, 0.16)
  const dark = Math.min(1, Math.max(0, 1 - m.L * 1.3))
  const b = mix(1.2, 2, dark)
  const t: Three = [1 + b * C * Math.cos(a), 1 - 0.35 * b * C * Math.cos(a), 1 - 1.1 * b * C * Math.sin(a)]
  const of = (f: (v: number) => number) => t.map(f) as Three
  const k = Math.min(1, behind / 0.24)
  return {
    key: of((v) => v * mix(1.4, 0.72, dark)),
    amb: of((v) => v * v * mix(0.4, 0.2, dark)),
    low: of((v) => v ** 3 * mix(0.2, 0.08, dark)),
    sky: of((v) => v * v * 0.5),
    floor: of((v) => v * v * 0.12),
    side: [0.8, 0.8, 0.8],
    faint: mix(0.45, 0.14, k * k * (3 - 2 * k)),
  }
}
