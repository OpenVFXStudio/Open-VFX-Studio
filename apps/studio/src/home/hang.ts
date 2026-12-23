// How a project's picture hangs on the wall: as bright as it is, up to where the cream letters of the name still stand
// out before it; a little out of focus when it is full of small things (writing, code, a table).

export type Hung = {
  /** What its brightness is multiplied with (0–1). */
  dim: number
  /** How far out of focus, as a part of its height. */
  soft: number
  /** How light it is behind the name (linear, 0–1). */
  light: number
}

const linear = Float32Array.from({ length: 256 }, (_, v) => ((v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4))
const smooth = (x: number) => ((x = Math.min(1, Math.max(0, x))), x * x * (3 - 2 * x))
/** Under this light cream letters have 3:1, large as they are. */
const LIGHT = 0.235

/** Measured where the name is, on a small copy of the picture (RGBA). */
export function hang(px: ArrayLike<number>, w: number, h: number): Hung {
  const at = (x: number, y: number) => {
    const i = (y * w + x) * 4
    return 0.2126 * linear[px[i]!]! + 0.7152 * linear[px[i + 1]!]! + 0.0722 * linear[px[i + 2]!]!
  }
  const all: number[] = []
  let sum = 0
  let busy = 0
  for (let y = Math.round(h * 0.2); y < h * 0.7; y++)
    for (let x = Math.round(w * 0.18); x < w * 0.82; x++) {
      const l = at(x, y)
      const v = Math.sqrt(l)
      all.push(l)
      sum += l
      busy += Math.abs(v - Math.sqrt(at(x + 1, y))) + Math.abs(v - Math.sqrt(at(x, y + 1)))
    }
  all.sort((a, b) => a - b)
  const light = (sum / all.length) * 0.45 + all[Math.floor(all.length * 0.85)]! * 0.55
  return { dim: Math.min(1, (LIGHT / Math.max(light, 0.01)) ** (1 / 2.2)), soft: smooth((busy / all.length - 0.06) / 0.05) * 0.0065, light }
}

/** Hangs a loaded picture; as it is when it cannot be read. */
export function hangImage(img: CanvasImageSource): Hung {
  try {
    const c = Object.assign(document.createElement('canvas'), { width: 128, height: 72 })
    const x = c.getContext('2d', { willReadFrequently: true })
    if (x) {
      x.drawImage(img, 0, 0, 128, 72)
      return hang(x.getImageData(0, 0, 128, 72).data, 128, 72)
    }
  } catch {
    /* no canvas, or a picture that did not load */
  }
  return { dim: 0.7, soft: 0, light: 0.3 }
}
