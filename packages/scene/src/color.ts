// interpolateColors: blend CSS colours (hex, rgb(), hsl(), a few names) along input stops; writes rgba().
type RGBA = [number, number, number, number]

const NAMES: Record<string, string> = {
  black: '#000', white: '#fff', red: '#f00', green: '#008000', blue: '#00f', yellow: '#ff0', transparent: '#0000',
}

function hslToRgb(h: number, s: number, l: number): [number, number, number] {
  h = ((h % 360) + 360) % 360
  const c = (1 - Math.abs(2 * l - 1)) * s
  const x = c * (1 - Math.abs(((h / 60) % 2) - 1))
  const m = l - c / 2
  const [r, g, b] =
    h < 60 ? [c, x, 0] : h < 120 ? [x, c, 0] : h < 180 ? [0, c, x] : h < 240 ? [0, x, c] : h < 300 ? [x, 0, c] : [c, 0, x]
  return [(r + m) * 255, (g + m) * 255, (b + m) * 255]
}

export function parseColor(input: string): RGBA {
  const s = (NAMES[input.trim().toLowerCase()] ?? input).trim().toLowerCase()
  const hex = s.match(/^#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/)
  if (hex) {
    let h = hex[1]!
    if (h.length <= 4) h = [...h].map((c) => c + c).join('')
    const n = (i: number) => parseInt(h.slice(i, i + 2), 16)
    return [n(0), n(2), n(4), h.length === 8 ? n(6) / 255 : 1]
  }
  const fn = s.match(/^(rgba?|hsla?)\(([^)]*)\)$/)
  if (fn) {
    const parts = fn[2]!.split(/[\s,/]+/).filter(Boolean)
    const num = (p: string | undefined, scale: number) =>
      p === undefined ? NaN : p.endsWith('%') ? (parseFloat(p) / 100) * scale : parseFloat(p)
    const alpha = parts[3] === undefined ? 1 : num(parts[3], 1)
    let rgb: [number, number, number]
    if (fn[1]!.startsWith('rgb')) rgb = [num(parts[0], 255), num(parts[1], 255), num(parts[2], 255)]
    else rgb = hslToRgb(parseFloat(parts[0] ?? ''), num(parts[1], 1), num(parts[2], 1))
    const out: RGBA = [...rgb, alpha]
    if (parts.length >= 3 && out.every((v) => Number.isFinite(v))) return out
  }
  throw new Error(`interpolateColors: cannot read the colour "${input}" (use #hex, rgb(), rgba(), hsl() or hsla())`)
}

/** Colour at `value` along `input` stops (strictly increasing), clamped at the ends. */
export function interpolateColors(value: number, input: number[], colors: string[]): string {
  if (input.length !== colors.length || input.length < 2) {
    throw new Error('interpolateColors: input and colors must have the same length (>= 2)')
  }
  const rgba = colors.map(parseColor)
  const last = input.length - 1
  let i = 0
  while (i < last - 1 && value > input[i + 1]!) i++
  const t = Math.min(1, Math.max(0, (value - input[i]!) / (input[i + 1]! - input[i]!)))
  const a = rgba[i]!, b = rgba[i + 1]!
  const mix = (k: number) => a[k]! + (b[k]! - a[k]!) * t
  const alpha = Math.round(mix(3) * 1000) / 1000
  return `rgba(${Math.round(mix(0))}, ${Math.round(mix(1))}, ${Math.round(mix(2))}, ${alpha})`
}
