// Layout: broadcast safe areas and fitting text into a box.
const r6 = (v: number) => Math.round(v * 1e6) / 1e6

/** The title-safe (90%) or action-safe (93%) rectangle of a frame. */
export function safeArea(width: number, height: number, kind: 'title' | 'action' = 'title') {
  const m = kind === 'title' ? 0.05 : 0.035
  const x = r6(width * m), y = r6(height * m)
  return { x, y, width: r6(width - 2 * x), height: r6(height - 2 * y) }
}

export interface FitFont {
  family: string
  weight?: number | string
  minSize?: number
  maxSize?: number
  lineHeight?: number
}

type Measure = (text: string, font: string) => number

let canvas: CanvasRenderingContext2D | null | undefined
const canvasMeasure: Measure = (text, font) => {
  if (canvas === undefined) canvas = typeof document !== 'undefined' ? document.createElement('canvas').getContext('2d') : null
  if (!canvas) throw new Error('fitText: no canvas to measure text with')
  canvas.font = font
  return canvas.measureText(text).width
}

/** The largest font size (px, one decimal) at which `text` fits on one line in the box. */
export function fitText(text: string, box: { width: number; height?: number }, font: FitFont, measure: Measure = canvasMeasure): number {
  const at100 = measure(text, `${font.weight ?? 700} 100px ${font.family}`)
  let size = at100 > 0 ? (100 * box.width) / at100 : (font.maxSize ?? 1000)
  if (box.height !== undefined) size = Math.min(size, box.height / (font.lineHeight ?? 1.2))
  if (font.maxSize !== undefined) size = Math.min(size, font.maxSize)
  size = Math.max(size, font.minSize ?? 1)
  return Math.floor(size * 10 + 1e-9) / 10
}
