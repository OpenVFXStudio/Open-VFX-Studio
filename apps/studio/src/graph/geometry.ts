// The keyframe graph's measures: a value's place on the scale, how far a scale reaches, its lines, and what lies under
// the pointer. Times go through the timeline's own view (hitTest.ts), so a key stands under its frame up there.
import { valueAt, type Handle } from '@ovs/project'
import { frameAt, xOf, type View } from '../timeline/hitTest'
import { handlesAt, isPicked, keysOf, type Picked, type Side } from './plan'
import type { Line } from './values'

/** The stored values at the bottom and the top of the graph, shown units. */
export interface Span {
  lo: number
  hi: number
}
export type Spans = Readonly<Record<string, Span>>

/** Room above the highest and under the lowest value, in pixels. */
export const PAD_PX = 16
/** How near the pointer picks a key, a handle, a curve. */
export const REACH_PX = 7

/** The span that shows every key, handle and curve of the lines (they share a scale), in shown units. */
export function fitSpan(lines: readonly Line[]): Span {
  let [lo, hi] = [Infinity, -Infinity]
  for (const l of lines) {
    const see = (v: number) => {
      lo = Math.min(lo, v * l.factor)
      hi = Math.max(hi, v * l.factor)
    }
    const keys = keysOf(l)
    if (!keys.length && typeof l.keyed === 'number') see(l.keyed)
    keys.forEach((k, i) => {
      see(k.v)
      const next = keys[i + 1]
      if (next && k.ease === 'bezier') for (let n = 1; n < 16; n++) see(valueAt(l.keyed, k.f + ((next.f - k.f) * n) / 16))
    })
  }
  if (lo > hi) return { lo: 0, hi: 1 }
  // One value alone, or all the same: some room around it, more for bigger numbers.
  const least = Math.max((lines[0]?.step ?? 1) * 10, Math.abs(hi) * 0.1)
  if (hi - lo < least) {
    const mid = (hi + lo) / 2
    return { lo: mid - least / 2, hi: mid + least / 2 }
  }
  return { lo, hi }
}
export function fitSpans(lines: readonly Line[]): Spans {
  const out: Record<string, Span> = {}
  for (const l of lines) out[l.scale] ??= fitSpan(lines.filter((x) => x.scale === l.scale))
  return out
}

/** The place of a shown value, and the value of a place. */
export const yOf = (s: Span, h: number, shown: number): number => PAD_PX + ((s.hi - shown) / (s.hi - s.lo)) * Math.max(1, h - 2 * PAD_PX)
export const shownAt = (s: Span, h: number, y: number): number => s.hi - ((y - PAD_PX) / Math.max(1, h - 2 * PAD_PX)) * (s.hi - s.lo)

/** A span moved by `dy` pixels, and one `times` closer around the place `y`. */
export const scrolled = (s: Span, h: number, dy: number): Span => {
  const d = (dy / Math.max(1, h - 2 * PAD_PX)) * (s.hi - s.lo)
  return { lo: s.lo - d, hi: s.hi - d }
}
export const zoomed = (s: Span, h: number, times: number, y: number): Span => {
  const v = shownAt(s, h, y)
  const size = (s.hi - s.lo) / times
  return size < 1e-6 || size > 1e9 ? s : { lo: v - (v - s.lo) / times, hi: v + (s.hi - v) / times }
}

/** Round numbers across the graph's height, no closer than `gap` pixels. */
export function ticks(s: Span, h: number, gap = 34): { v: number; y: number; decimals: number }[] {
  const lo = shownAt(s, h, h)
  const hi = shownAt(s, h, 0)
  const raw = ((hi - lo) * gap) / Math.max(1, h)
  const ten = 10 ** Math.floor(Math.log10(raw))
  const step = [1, 2, 5, 10].map((n) => n * ten).find((n) => n >= raw * 0.999) ?? ten * 10
  const decimals = Math.max(0, -Math.floor(Math.log10(step) + 1e-9))
  const out = []
  for (let n = Math.ceil(lo / step); n * step <= hi; n++) out.push({ v: n * step || 0, y: yOf(s, h, n * step), decimals })
  return out
}

export interface Plot {
  view: View
  w: number
  h: number
  spans: Spans
}
export const spanOf = (p: Plot, l: Line): Span => p.spans[l.scale] ?? fitSpan([l])
/** Where a stored value at timeline frame `t` is. */
export const place = (p: Plot, l: Line, t: number, v: number) => ({ x: xOf(p.view, t), y: yOf(spanOf(p, l), p.h, v * l.factor) })

export interface KeyDot {
  line: string
  f: number
  t: number
  v: number
  x: number
  y: number
}
/** The keys a line shows, those a little beside the screen too. */
export function dots(p: Plot, l: Line): KeyDot[] {
  return keysOf(l).flatMap((k) => {
    const t = l.at(k.f)
    if (t === null) return []
    const at = place(p, l, t, k.v)
    return at.x < -REACH_PX || at.x > p.w + REACH_PX ? [] : [{ line: l.id, f: k.f, t, v: k.v, ...at }]
  })
}

export interface Grip {
  line: string
  f: number
  side: Side
  /** The key's place and the handle's end. */
  x0: number
  y0: number
  x: number
  y: number
}
/** The handles of the picked keys. A clip played at another speed has none on screen where it never shows the key. */
export function grips(p: Plot, l: Line, picked: Picked): Grip[] {
  return dots(p, l).flatMap((d) =>
    !isPicked(picked, l.id, d.f)
      ? []
      : handlesAt(l, d.f).map(({ side, handle, span }) => {
          const reach = handle.x * span * (side === 'out' ? 1 : -1)
          const end = place(p, l, d.t + (l.at(d.f + reach) ?? d.t + reach) - (l.at(d.f) ?? d.t), d.v + handle.v)
          return { line: l.id, f: d.f, side, x0: d.x, y0: d.y, ...end }
        }),
  )
}
/** The handle whose end is at the pointer: the other way round. */
export function handleAt(p: Plot, l: Line, f: number, side: Side, x: number, y: number): Handle | null {
  const g = handlesAt(l, f).find((h) => h.side === side)
  const t = l.at(f)
  const k = keysOf(l).find((n) => n.f === f)
  if (!g || t === null || !k) return null
  // A pixel is worth the same number of key times all along a segment: its own pace, both ends measured.
  const other = l.at(side === 'out' ? f + g.span : f - g.span)
  const pace = other === null || other === t ? 1 : g.span / Math.abs(other - t)
  const far = Math.abs(frameAt(p.view, x) - t) * pace
  const forward = (other ?? (side === 'out' ? t + 1 : t - 1)) > t
  const inside = forward ? frameAt(p.view, x) > t : frameAt(p.view, x) < t
  return { x: inside ? Math.min(1, far / g.span) : 0, v: shownAt(spanOf(p, l), p.h, y) / l.factor - k.v }
}

const near = (a: { x: number; y: number }, x: number, y: number): number => Math.max(Math.abs(a.x - x), Math.abs(a.y - y))
export function nearest<T extends { x: number; y: number }>(list: readonly T[], x: number, y: number): T | null {
  let best: T | null = null
  for (const d of list) if (near(d, x, y) <= REACH_PX && (!best || near(d, x, y) < near(best, x, y))) best = d
  return best
}
/** The line whose curve runs under the pointer. */
export function lineAt(p: Plot, lines: readonly Line[], x: number, y: number): Line | null {
  let best: { l: Line; d: number } | null = null
  for (const l of lines) {
    let d = Infinity
    let last: number | null = null
    // A steep curve is beside the pointer, not above or under it.
    for (let n = -REACH_PX; n <= REACH_PX; n++) {
      const at = yOf(spanOf(p, l), p.h, valueAt(l.keyed, l.key(frameAt(p.view, x + n))) * l.factor)
      if (last !== null && (last - y) * (at - y) <= 0) d = Math.min(d, Math.abs(n))
      d = Math.min(d, Math.max(Math.abs(at - y), Math.abs(n)))
      last = at
    }
    if (d <= REACH_PX && (!best || d < best.d)) best = { l, d }
  }
  return best?.l ?? null
}
/** The keys inside a box. */
export function boxed(p: Plot, lines: readonly Line[], a: { x: number; y: number }, b: { x: number; y: number }): Picked {
  const [x0, x1, y0, y1] = [Math.min(a.x, b.x), Math.max(a.x, b.x), Math.min(a.y, b.y), Math.max(a.y, b.y)]
  const out: Record<string, readonly number[]> = {}
  for (const l of lines) {
    const inside = dots(p, l).filter((d) => d.x >= x0 && d.x <= x1 && d.y >= y0 && d.y <= y1)
    if (inside.length) out[l.id] = inside.map((d) => d.f)
  }
  return out
}

/** A line's curve as an SVG path, over the screen and a little beside it. */
export function curvePath(p: Plot, l: Line): string {
  const s = spanOf(p, l)
  const n = (v: number) => Math.round(v * 100) / 100
  const at = (x: number) => n(yOf(s, p.h, valueAt(l.keyed, l.key(frameAt(p.view, x))) * l.factor))
  const keys = keysOf(l)
  if (keys.length < 2) return `M0 ${at(0)}H${n(p.w)}`
  // Samples a pixel and a half apart, and one on either side of every key so that corners and steps are sharp.
  const xs: number[] = []
  for (let x = 0; x <= p.w + 1; x += 1.5) xs.push(x)
  for (const d of dots(p, l)) xs.push(d.x - 0.01, d.x)
  xs.sort((a, b) => a - b)
  return xs.map((x, i) => `${i ? 'L' : 'M'}${n(x)} ${at(x)}`).join('')
}
