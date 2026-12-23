// Moving, scaling and turning a clip or a title by hand on the preview's picture, as plain functions: the box around what
// is seen of it, and what its transform becomes when that box is dragged. Places are project pixels from the frame's
// middle; how a transform puts a picture on the frame is `onFrame` (cut/shapes.ts), as for the drawn masks.
//
// What is seen may be moved by more than the item's own transform (a preset effect, an adjustment clip, a transition).
// `Grab.place` has all of that, `Grab.base` only what the item itself says; `c` is how far the picture goes on the frame
// for one of the item's own pixels. The base is only ever changed by differences, so the rest stays what it was.
import { isKeyed, type Keyed } from '@ovs/project/keys'
import { onFrame, onPicture, type Place, type Pt } from '../cut/shapes'
import { editKeyed, toggleKey } from '../keyed'

export type { Place, Pt } from '../cut/shapes'
type Size = { w: number; h: number }
export type Rect = { x: number; y: number; w: number; h: number }
/** A part of a picture, from the picture's middle. */
export type Box = { l: number; t: number; r: number; b: number }
/** What a drag on the picture changes of a transform. */
export type Lie = { x: number; y: number; scale: number; rotation: number }
export const LIE = ['x', 'y', 'scale', 'rotation'] as const
type Crop = { cropLeft: number; cropRight: number; cropTop: number; cropBottom: number }

export interface Grab {
  place: Place
  box: Box
  base: Lie
  c: number
  /** What stays where it is while it is scaled or turned. */
  about: 'middle' | 'anchor'
  W: number
  H: number
}

const within01 = (n: number): number => Math.min(1, Math.max(0, n))
const sound = (b: Box): boolean => b.r > b.l && b.b > b.t

/** What is seen of a picture `size` large (fitted to the frame): all but its crop. `parts`: where a scene's page has
 *  something on it, in the page's pixels; the box is then as large as those. */
export function seenBox(size: Size, crop: Crop, parts?: readonly Rect[]): Box {
  const { w, h } = size
  const whole: Box = { l: -w / 2, t: -h / 2, r: w / 2, b: h / 2 }
  const cut: Box = { l: whole.l + within01(crop.cropLeft) * w, t: whole.t + within01(crop.cropTop) * h, r: whole.r - within01(crop.cropRight) * w, b: whole.b - within01(crop.cropBottom) * h }
  const box = sound(cut) ? cut : whole
  if (!parts?.length) return box
  const on: Box = {
    l: Math.max(box.l, Math.min(...parts.map((p) => p.x)) - w / 2),
    t: Math.max(box.t, Math.min(...parts.map((p) => p.y)) - h / 2),
    r: Math.min(box.r, Math.max(...parts.map((p) => p.x + p.w)) - w / 2),
    b: Math.min(box.b, Math.max(...parts.map((p) => p.y + p.h)) - h / 2),
  }
  return sound(on) ? on : box
}

/** The corners on the frame: top left, top right, bottom right, bottom left of the picture. */
export const cornersOf = (place: Place, b: Box): Pt[] => [{ x: b.l, y: b.t }, { x: b.r, y: b.t }, { x: b.r, y: b.b }, { x: b.l, y: b.b }].map((q) => onFrame(place, q))

export function isIn(place: Place, b: Box, p: Pt): boolean {
  const q = onPicture(place, p)
  return q !== null && q.x >= b.l && q.x <= b.r && q.y >= b.t && q.y <= b.b
}

/** The upright box around some places. */
export function extentOf(points: readonly Pt[]): Box {
  const xs = points.map((p) => p.x)
  const ys = points.map((p) => p.y)
  return { l: Math.min(...xs), t: Math.min(...ys), r: Math.max(...xs), b: Math.max(...ys) }
}

/** A place on a frame that is itself scaled by `s` and moved (a transition's side). */
export const stagePlace = (p: Place, o: { x: number; y: number; s: number }): Place => ({ ...p, x: o.s * (p.x + p.anchorX) + o.x - p.anchorX, y: o.s * (p.y + p.anchorY) + o.y - p.anchorY, scale: p.scale * o.s })

/** What the item's own numbers do to a place they are part of. */
export const carriedTo = <P extends Place>(place: P, base: Lie, to: Lie, c: number): P => ({
  ...place,
  x: place.x + (to.x - base.x) * c,
  y: place.y + (to.y - base.y) * c,
  scale: base.scale === 0 ? place.scale : place.scale * (to.scale / base.scale),
  rotation: place.rotation + to.rotation - base.rotation,
})

// Snapping: the frame's edges, its middle and the safe areas (ViewerHead.tsx `SafeAreas`: 2.5 % and 5 % in).
const LINES = [-0.5, -0.475, -0.45, 0, 0.45, 0.475, 0.5]
const linesOf = (side: number): number[] => LINES.map((s) => s * side)

/** How far to go so that an edge, or the middle, lies on a line at most `within` away; null: none is near. */
function caught(lo: number, hi: number, side: number, within: number): number | null {
  if (within <= 0) return null
  let best: number | null = null
  for (const d of [-(lo + hi) / 2, ...linesOf(side).flatMap((at) => [at - lo, at - hi])]) if (Math.abs(d) <= within && (best === null || Math.abs(d) < Math.abs(best))) best = d
  return best
}

export interface Guides {
  x: number[]
  y: number[]
}
/** The lines the box lies on; `middle`: its middle counts too (moving, where that catches). */
export const guidesOf = (g: Grab, to: Lie, middle = true): Guides => linesUnder(extentOf(cornersOf(carriedTo(g.place, g.base, to, g.c), g.box)), g, middle)
function linesUnder(e: Box, g: { W: number; H: number }, middle: boolean): Guides {
  const on = (lo: number, hi: number, side: number) => linesOf(side).filter((at) => [lo, hi, ...(at === 0 && middle ? [(lo + hi) / 2] : [])].some((v) => Math.abs(v - at) < 0.05))
  return { x: on(e.l, e.r, g.W), y: on(e.t, e.b, g.H) }
}

/** Rounded, and never -0. */
const round = (n: number, digits: number): number => Math.round(n * 10 ** digits) / 10 ** digits + 0

/** `within`: from how far lines catch, in project pixels (0: they do not). */
type How = { within: number }

export function moveTo(g: Grab, from: Pt, now: Pt, how: How & { axis?: boolean }): Lie {
  const by = { x: now.x - from.x, y: now.y - from.y }
  const still = how.axis ? (Math.abs(by.x) > Math.abs(by.y) ? 'y' : 'x') : null
  const e = extentOf(cornersOf(g.place, g.box))
  const one = (d: number, lo: number, hi: number, side: number, base: number): number => {
    const more = caught(lo + d, hi + d, side, how.within)
    return more === null ? round(base + d / g.c, 0) : round(base + (d + more) / g.c, 2)
  }
  return {
    ...g.base,
    x: still === 'x' ? g.base.x : one(by.x, e.l, e.r, g.W, g.base.x),
    y: still === 'y' ? g.base.y : one(by.y, e.t, e.b, g.H, g.base.y),
  }
}

const middleOf = (b: Box): Pt => ({ x: (b.l + b.r) / 2, y: (b.t + b.b) / 2 })
/** What stays: a place on the frame, and what of the picture lies there. */
export function pivotOf(g: Grab): { p: Pt; q: Pt } {
  const q = g.about === 'anchor' ? { x: g.place.anchorX, y: g.place.anchorY } : middleOf(g.box)
  return { p: onFrame(g.place, q), q }
}
/** `to` with the place that keeps the pivot where it is, or takes it to `p`. */
function held(g: Grab, to: Lie, p: Pt = pivotOf(g).p): Lie {
  const { q } = pivotOf(g)
  const now = onFrame(carriedTo(g.place, g.base, to, g.c), q)
  const fix = (have: number, off: number) => (Math.abs(off) < 0.005 ? have : round(have + off / g.c, 2))
  return { ...to, x: fix(to.x, p.x - now.x), y: fix(to.y, p.y - now.y) }
}

export const MIN_SCALE = 0.01
/** How much larger a box `e` gets about `p` when its corner goes from `from` to `now`; `on`: it caught a line. */
function grownBy(e: Box, p: Pt, from: Pt, now: Pt, g: { W: number; H: number }, how: How): { k: number; on: boolean } {
  const arm = { x: from.x - p.x, y: from.y - p.y }
  const long = arm.x ** 2 + arm.y ** 2
  if (long === 0) return { k: 1, on: false }
  const k = Math.max(0, ((now.x - p.x) * arm.x + (now.y - p.y) * arm.y) / long)
  // Each side of the box lies on a line at some size: the nearest of those.
  const sides: [number, number, number][] = [[e.l, p.x, g.W], [e.r, p.x, g.W], [e.t, p.y, g.H], [e.b, p.y, g.H]]
  let best: { k: number; off: number } | null = null
  if (how.within > 0)
    for (const [at, still, side] of sides) {
      if (Math.abs(at - still) < 1) continue
      for (const line of linesOf(side)) {
        const want = (line - still) / (at - still)
        const off = Math.abs(line - (still + k * (at - still)))
        if (want > 0 && off <= how.within && (!best || off < best.off)) best = { k: want, off }
      }
    }
  return { k: best?.k ?? k, on: best !== null }
}
/** A corner taken from `from` to `now`: it goes along the line from what stays. */
export function scaleTo(g: Grab, from: Pt, now: Pt, how: How): Lie {
  const { k, on } = grownBy(extentOf(cornersOf(g.place, g.box)), pivotOf(g).p, from, now, g, how)
  return k === 1 ? g.base : held(g, { ...g.base, scale: Math.max(MIN_SCALE, round(g.base.scale * k, on ? 5 : 3)) })
}

/** How near a quarter turn catches, in degrees. */
const TURN_CATCH = 2
const angle = (p: Pt, at: Pt): number => (Math.atan2(at.y - p.y, at.x - p.x) * 180) / Math.PI
/** `raw` degrees with whole turns added so that it is next to `last`, in steps or caught by a quarter turn. */
function turned(raw: number, last: number, how: How & { steps?: boolean }): number {
  const deg = raw + 360 * Math.round((last - raw) / 360)
  const quarter = Math.round(deg / 90) * 90
  return round(how.steps ? Math.round(deg / 15) * 15 : how.within > 0 && Math.abs(deg - quarter) <= TURN_CATCH ? quarter : deg, 1)
}
/** Turned by the pointer going from `from` to `now` around what stays. `last`: how it was turned before this, so that it
 *  goes on past half a turn and does not jump back. */
export function turnTo(g: Grab, from: Pt, now: Pt, last: number, how: How & { steps?: boolean }): Lie {
  const { p } = pivotOf(g)
  return held(g, { ...g.base, rotation: turned(g.base.rotation + angle(p, now) - angle(p, from), last, how) })
}

// Several at once: one upright box round all that is seen of them, and one thing done to it as a whole.
/** Turned and scaled about `p`, then moved. */
export interface Carry {
  p: Pt
  k: number
  deg: number
  by: Pt
}
export const roundAll = (gs: readonly Pick<Grab, 'place' | 'box'>[]): Box => extentOf(gs.flatMap((g) => cornersOf(g.place, g.box)))
const still = (gs: readonly Grab[]): Carry => ({ p: middleOf(roundAll(gs)), k: 1, deg: 0, by: { x: 0, y: 0 } })
/** Where a place of the frame goes with it. */
export function carriedBy(c: Carry, at: Pt): Pt {
  const a = (c.deg * Math.PI) / 180
  const [x, y] = [(at.x - c.p.x) * c.k, (at.y - c.p.y) * c.k]
  return { x: c.p.x + x * Math.cos(a) - y * Math.sin(a) + c.by.x, y: c.p.y + x * Math.sin(a) + y * Math.cos(a) + c.by.y }
}
/** The corners of the box round all of them, where they have gone: it turns with them. */
export const cornersOfAll = (gs: readonly Grab[], c: Carry = still(gs)): Pt[] => {
  const b = roundAll(gs)
  return [{ x: b.l, y: b.t }, { x: b.r, y: b.t }, { x: b.r, y: b.b }, { x: b.l, y: b.b }].map((p) => carriedBy(c, p))
}
export const guidesOfAll = (gs: readonly Grab[], c: Carry, middle = true): Guides => linesUnder(extentOf(cornersOfAll(gs, c)), gs[0]!, middle)

export function moveAll(gs: readonly Grab[], from: Pt, now: Pt, how: How & { axis?: boolean }): Carry {
  const by = { x: now.x - from.x, y: now.y - from.y }
  const axis = how.axis ? (Math.abs(by.x) > Math.abs(by.y) ? 'y' : 'x') : null
  const e = roundAll(gs)
  const one = (d: number, lo: number, hi: number, side: number): number => {
    const more = caught(lo + d, hi + d, side, how.within)
    return more === null ? round(d, 0) : round(d + more, 2)
  }
  const { W, H } = gs[0]!
  return { ...still(gs), by: { x: axis === 'x' ? 0 : one(by.x, e.l, e.r, W), y: axis === 'y' ? 0 : one(by.y, e.t, e.b, H) } }
}
export function scaleAll(gs: readonly Grab[], from: Pt, now: Pt, how: How): Carry {
  const was = still(gs)
  const least = Math.max(0, ...gs.filter((g) => g.base.scale > 0).map((g) => MIN_SCALE / g.base.scale))
  return { ...was, k: Math.max(least, grownBy(roundAll(gs), was.p, from, now, gs[0]!, how).k) }
}
/** `last`: how far they were turned before this. */
export function turnAll(gs: readonly Grab[], from: Pt, now: Pt, last: number, how: How & { steps?: boolean }): Carry {
  const was = still(gs)
  return { ...was, deg: turned(angle(was.p, now) - angle(was.p, from), last, how) }
}
/** One of them, gone with the rest. */
export function goneWith(g: Grab, c: Carry): Lie {
  return held(g, { ...g.base, scale: c.k === 1 ? g.base.scale : round(g.base.scale * c.k, 4), rotation: c.deg === 0 ? g.base.rotation : round(g.base.rotation + c.deg, 1) }, carriedBy(c, pivotOf(g).p))
}

const ARROWS: Record<string, readonly [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }
/** One press of an arrow key; null for any other key. */
export function nudged(base: Lie, key: string, far: boolean): Lie | null {
  const by = ARROWS[key]
  const n = far ? 10 : 1
  return by ? { ...base, x: round(base.x + by[0] * n, 2), y: round(base.y + by[1] * n, 2) } : null
}

type Stored = Partial<Record<keyof Lie, Keyed>>
const stored = (t: Stored, k: keyof Lie): Keyed => t[k] ?? (k === 'scale' ? 1 : 0)
/**
 * The change of a transform that `to` is, at key time `f`: as the inspector's fields write it, a plain number stays
 * plain, a keyed one gets a key there. A place that is keyed on both sides gets both, so a later change does not reach
 * back through this moment. Null: nothing changed.
 */
export function placePatch(t: Stored, f: number, from: Lie, to: Lie): Stored | null {
  const out: Stored = {}
  for (const k of LIE) if (to[k] !== from[k]) out[k] = editKeyed(stored(t, k), f, to[k])
  for (const [a, b] of [['x', 'y'], ['y', 'x']] as const) {
    const v = stored(t, b)
    if (out[a] !== undefined && out[b] === undefined && isKeyed(out[a]) && isKeyed(v) && !v.keys.some((q) => q.f === f)) out[b] = toggleKey(v, f)
  }
  return Object.keys(out).length ? out : null
}

/** What stays while it is scaled or turned: the middle of what is seen, as long as that writes no more than is wanted.
 *  An anchor someone set is what they want; and with keys on some of these numbers only, keeping the middle would move
 *  the item at every other moment too. */
export function aboutOf(t: Stored & { anchorX?: Keyed; anchorY?: Keyed }, k: 'scale' | 'rotation'): Grab['about'] {
  const set = (v: Keyed | undefined) => v !== undefined && v !== 0
  if (set(t.anchorX) || set(t.anchorY)) return 'anchor'
  const keys = (['x', 'y', k] as const).filter((n) => isKeyed(stored(t, n))).length
  return keys === 0 || keys === 3 ? 'middle' : 'anchor'
}
