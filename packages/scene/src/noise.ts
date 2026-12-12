// Seeded, smooth value noise and a camera-shake helper. Same seed and input, same output, on every page.
export type Seed = number | string

function seedHash(seed: Seed): number {
  const s = String(seed)
  let h = 0x811c9dc5
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i)
    h = Math.imul(h, 0x01000193)
  }
  return h >>> 0
}

function mix(a: number, b: number): number {
  let h = (a ^ Math.imul(b | 0, 0x27d4eb2d)) | 0
  h = Math.imul(h ^ (h >>> 15), 0x85ebca6b)
  h = Math.imul(h ^ (h >>> 13), 0xc2b2ae35)
  return (h ^ (h >>> 16)) >>> 0
}

const unit = (h: number) => (h / 4294967295) * 2 - 1
const fade = (t: number) => t * t * t * (t * (t * 6 - 15) + 10)

/** Smooth noise in [-1, 1] along x. */
export function noise(seed: Seed, x: number): number {
  const s = seedHash(seed)
  const i = Math.floor(x)
  const u = fade(x - i)
  const a = unit(mix(s, i)), b = unit(mix(s, i + 1))
  return a + (b - a) * u
}

/** Smooth noise in [-1, 1] over the plane. */
export function noise2(seed: Seed, x: number, y: number): number {
  const s = seedHash(seed)
  const i = Math.floor(x), j = Math.floor(y)
  const u = fade(x - i), v = fade(y - j)
  const at = (di: number, dj: number) => unit(mix(mix(s, i + di), j + dj))
  const top = at(0, 0) + (at(1, 0) - at(0, 0)) * u
  const bottom = at(0, 1) + (at(1, 1) - at(0, 1)) * u
  return top + (bottom - top) * v
}

export interface WiggleOptions {
  fps?: number
  /** Wiggles per second. Default 2. */
  freq?: number
  /** Pixels. Default 10. */
  amp?: number
  /** Degrees of rotation shake. Default 0. */
  rotate?: number
  seed?: Seed
}

/** Camera shake / wiggle at a frame: an offset in pixels and a rotation in degrees. */
export function wiggle(frame: number, opts: WiggleOptions = {}): { x: number; y: number; rotate: number } {
  const { fps = 30, freq = 2, amp = 10, rotate = 0, seed = 0 } = opts
  const t = (frame / fps) * freq
  return {
    x: noise(`${seed}:x`, t) * amp,
    y: noise(`${seed}:y`, t) * amp,
    rotate: noise(`${seed}:r`, t) * rotate,
  }
}
