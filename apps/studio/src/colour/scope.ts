// The scopes' pictures (pro editor, stage 4), worked out from the pixels of the picture shown. Pure: red, green, blue,
// alpha in, the same out. A trace is brighter the more pixels lie on it, as on a hardware scope.
export const SCOPES = ['waveform', 'parade', 'vectorscope', 'histogram'] as const
export type Scope = (typeof SCOPES)[number]
/** A picture: `data` is red, green, blue, alpha, row by row. */
export type Pixels = { width: number; height: number; data: Uint8ClampedArray | Uint8Array }

/** The size of a scope's own picture. */
export const SCOPE_W = 384
export const SCOPE_H = 192

/** Rec. 709 luma, and the two colour differences as -0.5..0.5. */
export const lumaOf = (r: number, g: number, b: number): number => 0.2126 * r + 0.7152 * g + 0.0722 * b
export function chromaOf(r: number, g: number, b: number): { u: number; v: number } {
  const y = lumaOf(r, g, b)
  return { u: (b - y) / 1.8556 / 255, v: (r - y) / 1.5748 / 255 }
}

/** The traces' colours: bright enough on the dark ground, blue lifted so it can be seen. */
const TRACE = { all: [225, 228, 226], r: [255, 92, 92], g: [96, 224, 128], b: [104, 150, 255] } as const

/** How much of the vectorscope's half height a full colour difference (0.5) takes. */
const VECTOR_REACH = 0.94
/** Where a colour lies on the vectorscope, in the scope's own pixels. */
export function vectorPoint(r: number, g: number, b: number): { x: number; y: number } {
  const { u, v } = chromaOf(r, g, b)
  const k = (SCOPE_H / 2) * VECTOR_REACH * 2
  return { x: SCOPE_W / 2 + u * k, y: SCOPE_H / 2 - v * k }
}

/** The picture of one scope. */
export function drawScope(kind: Scope, p: Pixels): Uint8ClampedArray<ArrayBuffer> {
  const out = new Uint8ClampedArray(SCOPE_W * SCOPE_H * 4)
  if (p.width < 1 || p.height < 1) return out
  if (kind === 'histogram') histogram(p, out)
  else if (kind === 'vectorscope') vector(p, out)
  else if (kind === 'waveform') waves(p, out, [{ from: 0, to: SCOPE_W, of: (r, g, b) => lumaOf(r, g, b), ink: TRACE.all }])
  else {
    const w = SCOPE_W / 3
    waves(p, out, [
      { from: 0, to: w - 2, of: (r) => r, ink: TRACE.r },
      { from: w + 1, to: 2 * w - 1, of: (_r, g) => g, ink: TRACE.g },
      { from: 2 * w + 2, to: SCOPE_W, of: (_r, _g, b) => b, ink: TRACE.b },
    ])
  }
  return out
}

type Ink = readonly [number, number, number]
/** Lights the counts of a field up: `per` is the count that reads as about two thirds bright. */
function light(counts: Float32Array, per: number, out: Uint8ClampedArray, ink: Ink): void {
  for (let i = 0; i < counts.length; i++) {
    const n = counts[i]!
    if (n === 0) continue
    out[i * 4] = ink[0]
    out[i * 4 + 1] = ink[1]
    out[i * 4 + 2] = ink[2]
    out[i * 4 + 3] = 255 * (0.12 + 0.88 * (1 - Math.exp(-n / per)))
  }
}

type Wave = { from: number; to: number; of: (r: number, g: number, b: number) => number; ink: Ink }
/** Level (up) over the place across the picture. */
function waves(p: Pixels, out: Uint8ClampedArray, parts: Wave[]): void {
  for (const w of parts) {
    const counts = new Float32Array(SCOPE_W * SCOPE_H)
    const span = w.to - w.from
    // Every column of the scope is drawn, whatever the picture's own width.
    for (let sx = 0; sx < span; sx++) {
      const x = Math.min(p.width - 1, Math.floor(((sx + 0.5) * p.width) / span))
      for (let y = 0; y < p.height; y++) {
        const i = (y * p.width + x) * 4
        const level = w.of(p.data[i]!, p.data[i + 1]!, p.data[i + 2]!)
        counts[Math.round((1 - level / 255) * (SCOPE_H - 1)) * SCOPE_W + w.from + sx]!++
      }
    }
    light(counts, p.height / 24, out, w.ink)
  }
}

/** Colour around the middle: how far out is how saturated, the direction is the hue. The trace has its own colour. */
function vector(p: Pixels, out: Uint8ClampedArray): void {
  const counts = new Float32Array(SCOPE_W * SCOPE_H)
  const rgb = new Float32Array(SCOPE_W * SCOPE_H * 3)
  for (let i = 0; i < p.width * p.height * 4; i += 4) {
    const r = p.data[i]!
    const g = p.data[i + 1]!
    const b = p.data[i + 2]!
    const at = vectorPoint(r, g, b)
    const n = Math.round(at.y) * SCOPE_W + Math.round(at.x)
    counts[n]!++
    rgb[n * 3]! += r
    rgb[n * 3 + 1]! += g
    rgb[n * 3 + 2]! += b
  }
  const per = (p.width * p.height) / 3000
  for (let i = 0; i < counts.length; i++) {
    const n = counts[i]!
    if (n === 0) continue
    // The colour itself, brought up to a level that shows on the ground.
    const c = [rgb[i * 3]! / n, rgb[i * 3 + 1]! / n, rgb[i * 3 + 2]! / n]
    const up = 200 - Math.max(...c)
    for (let k = 0; k < 3; k++) out[i * 4 + k] = c[k]! + Math.max(0, up)
    out[i * 4 + 3] = 255 * (0.25 + 0.75 * (1 - Math.exp(-n / per)))
  }
}

/** How many pixels have each level, dark at the left; the channels over one another, as lights add. */
function histogram(p: Pixels, out: Uint8ClampedArray): void {
  const counts = [0, 1, 2].map(() => new Float32Array(256))
  for (let i = 0; i < p.width * p.height * 4; i += 4) for (let c = 0; c < 3; c++) counts[c]![p.data[i + c]!]!++
  // The ends hold whole black bars and blown skies: they do not set the height.
  let top = 1
  for (const c of counts) for (let v = 2; v < 254; v++) top = Math.max(top, c[v]!)
  const inks = [TRACE.r, TRACE.g, TRACE.b]
  for (let x = 0; x < SCOPE_W; x++) {
    const v = Math.min(255, Math.floor((x * 256) / SCOPE_W))
    const h = counts.map((c) => Math.min(1, Math.sqrt(c[v]! / top)) * SCOPE_H)
    for (let y = 0; y < SCOPE_H; y++) {
      const i = (y * SCOPE_W + x) * 4
      let on = 0
      for (let c = 0; c < 3; c++) {
        if (SCOPE_H - y > h[c]!) continue
        on++
        for (let k = 0; k < 3; k++) out[i + k] = out[i + k]! + inks[c]![k]! * 0.62
      }
      if (on) out[i + 3] = 235
    }
  }
}
