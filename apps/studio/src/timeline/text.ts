// Text on the canvas: cut to its room with an ellipsis, never squeezed. Measuring is remembered, since the same names
// are drawn on every frame of a scroll.
const LIMIT = 4000
const widths = new Map<string, number>()
const cuts = new Map<string, string>()

type Measurer = Pick<CanvasRenderingContext2D, 'measureText' | 'font'>

/** Forget every measurement (a font that has just loaded changes them). */
export function forgetText(): void {
  widths.clear()
  cuts.clear()
}

export function textWidth(ctx: Measurer, text: string): number {
  const key = `${ctx.font}\n${text}`
  const have = widths.get(key)
  if (have !== undefined) return have
  if (widths.size >= LIMIT) widths.clear()
  const w = ctx.measureText(text).width
  widths.set(key, w)
  return w
}

/** `text`, or as much of its beginning as fits in `room` pixels with "…" after it; '' when not even one letter does. */
export function fitText(ctx: Measurer, text: string, room: number): string {
  if (textWidth(ctx, text) <= room) return text
  const whole = Math.floor(room)
  const key = `${ctx.font}\n${whole}\n${text}`
  const have = cuts.get(key)
  if (have !== undefined) return have
  // By code point, so a letter outside the basic plane is never cut in half. No room is wider than a few hundred letters.
  const letters = Array.from(text.slice(0, 600))
  let lo = 0
  let hi = letters.length
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1
    if (ctx.measureText(`${letters.slice(0, mid).join('').trimEnd()}…`).width <= whole) lo = mid
    else hi = mid - 1
  }
  const cut = lo ? `${letters.slice(0, lo).join('').trimEnd()}…` : ''
  if (cuts.size >= LIMIT) cuts.clear()
  cuts.set(key, cut)
  return cut
}
