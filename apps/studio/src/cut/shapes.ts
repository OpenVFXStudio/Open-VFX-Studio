// Drawn masks as plain functions: where a shape lies on the frame (its item's transform carries it), new shapes, and a
// change of one at the playhead (its keyed numbers get a key there, as any row of the Properties does).
import { newId, type Keyed, type Op, type Sequence, type Shape, type ShapePoint } from '@ovs/project'
import { itemKeyFrame } from '@ovs/project/resolve'
import { clipValuesAt, layerValuesAt, shapesAt, type FrameValues, type ShapeAt } from '@ovs/project/values'
import { editKeyed, toggleKey } from '../keyed'
import type { KeyedItem } from '../graph/values'
import type { Messages } from '../i18n'

export type ShapeKind = Shape['kind']
export type Pt = { x: number; y: number }
/** The numbers of a shape that can have keys. */
export const SHAPE_NUMBERS = ['x', 'y', 'w', 'h', 'rotation', 'feather'] as const
export type ShapeNumber = (typeof SHAPE_NUMBERS)[number]
export const numberOf = (s: Shape, k: ShapeNumber): Keyed => s[k] ?? 0

export type Place = Pick<FrameValues, 'x' | 'y' | 'scale' | 'scaleX' | 'scaleY' | 'rotation' | 'anchorX' | 'anchorY'>
const STILL: Place = { x: 0, y: 0, scale: 1, scaleX: 1, scaleY: 1, rotation: 0, anchorX: 0, anchorY: 0 }

/** The item's transform at a timeline frame (an adjustment clip has none). */
export function placeOf(item: KeyedItem, frame: number): Place {
  if (item.type === 'adjustment') return STILL
  return item.type === 'clip' ? clipValuesAt(item, frame) : layerValuesAt({ start: item.start, keyFrom: itemKeyFrame(item), transform: item.transform, volumeDb: 0 }, frame)
}
const turn = (p: Pt, deg: number): Pt => {
  const a = (deg * Math.PI) / 180
  return { x: p.x * Math.cos(a) - p.y * Math.sin(a), y: p.x * Math.sin(a) + p.y * Math.cos(a) }
}
/** A place on the item's picture before its transform, on the frame: both in project pixels from the frame's middle.
 *  (`placeStyle`, chain.rs `place`.) */
export function onFrame(v: Place, q: Pt): Pt {
  const r = turn({ x: q.x - v.anchorX, y: q.y - v.anchorY }, v.rotation)
  return { x: v.x + v.anchorX + v.scale * v.scaleX * r.x, y: v.y + v.anchorY + v.scale * v.scaleY * r.y }
}
/** The other way round; null for an item drawn at no size. */
export function onPicture(v: Place, p: Pt): Pt | null {
  const [sx, sy] = [v.scale * v.scaleX, v.scale * v.scaleY]
  if (sx === 0 || sy === 0) return null
  const r = turn({ x: (p.x - v.x - v.anchorX) / sx, y: (p.y - v.y - v.anchorY) / sy }, -v.rotation)
  return { x: r.x + v.anchorX, y: r.y + v.anchorY }
}

/** A place in a shape's own box (its middle at 0,0, not turned), on the item's picture, and back. */
export const fromBox = (s: Pick<ShapeAt, 'x' | 'y' | 'rotation'>, b: Pt): Pt => {
  const r = turn(b, s.rotation)
  return { x: s.x + r.x, y: s.y + r.y }
}
export const intoBox = (s: Pick<ShapeAt, 'x' | 'y' | 'rotation'>, q: Pt): Pt => turn({ x: q.x - s.x, y: q.y - s.y }, -s.rotation)

const MIN_SIDE = 4
export type Corner = 'nw' | 'ne' | 'sw' | 'se'
/** A corner taken to `q`, the one across from it staying where it is; `even` keeps the shape's proportions. */
export function resized(s: ShapeAt, corner: Corner, q: Pt, even = false): Pick<ShapeAt, 'x' | 'y' | 'w' | 'h'> {
  const [cx, cy] = [corner.endsWith('e') ? 1 : -1, corner.startsWith('s') ? 1 : -1]
  const still = { x: (-cx * s.w) / 2, y: (-cy * s.h) / 2 }
  const b = intoBox(s, q)
  let w = Math.max(MIN_SIDE, (b.x - still.x) * cx)
  let h = Math.max(MIN_SIDE, (b.y - still.y) * cy)
  if (even && s.w > 0 && s.h > 0) {
    const k = Math.max(w / s.w, h / s.h)
    ;[w, h] = [s.w * k, s.h * k]
  }
  const mid = fromBox(s, { x: still.x + (cx * w) / 2, y: still.y + (cy * h) / 2 })
  return { x: mid.x, y: mid.y, w, h }
}

// The + 0 makes a -0 a plain 0.
const r2 = (n: number): number => Math.round(n * 100) / 100 + 0
const r5 = (n: number): number => Math.round(n * 1e5) / 1e5 + 0

export function newShape(kind: 'rect' | 'ellipse', a: Pt, b: Pt): Shape {
  return { id: newId('s'), kind, x: r2((a.x + b.x) / 2), y: r2((a.y + b.y) / 2), w: r2(Math.max(MIN_SIDE, Math.abs(b.x - a.x))), h: r2(Math.max(MIN_SIDE, Math.abs(b.y - a.y))) }
}
/** A pen shape from its points on the picture (their handles as offsets): its box is the one around the points. */
export function newPen(points: readonly ShapePoint[]): Shape {
  const [xs, ys] = [points.map((p) => p.x), points.map((p) => p.y)]
  const [x0, x1, y0, y1] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)]
  const box = { x: r2((x0 + x1) / 2), y: r2((y0 + y1) / 2), w: r2(Math.max(MIN_SIDE, x1 - x0)), h: r2(Math.max(MIN_SIDE, y1 - y0)) }
  const off = (h: Pt | undefined) => h && { x: r5(h.x / box.w), y: r5(h.y / box.h) }
  return {
    id: newId('s'),
    kind: 'pen',
    ...box,
    points: points.map((p) => ({ x: r5((p.x - box.x) / box.w), y: r5((p.y - box.y) / box.h), ...(p.in ? { in: off(p.in)! } : {}), ...(p.out ? { out: off(p.out)! } : {}) })),
  }
}

/** Where the shape lies and how it is turned: what following something by hand keys together. */
const LIE = ['x', 'y', 'w', 'h', 'rotation'] as const
const keyAt = (v: Keyed, f: number): boolean => typeof v !== 'number' && v.keys.some((q) => q.f === f)

/** The shape with these numbers at key time `f`, as a drag on the picture leaves it: a plain one becomes them, a keyed
 *  one gets a key there, and so does all else that is keyed of where it lies, so that a later change does not reach
 *  back through this moment. */
export function changed(s: Shape, f: number, to: Partial<Record<ShapeNumber, number>>): Shape {
  const out: Shape = { ...s }
  // A pen's point moved alone changes no number.
  const moved = LIE.some((k) => to[k] !== undefined)
  for (const k of LIE) {
    const v = numberOf(s, k)
    if (moved && typeof v !== 'number' && !keyAt(v, f)) out[k] = toggleKey(v, f)
  }
  for (const k of SHAPE_NUMBERS) {
    const v = to[k]
    if (v !== undefined) out[k] = editKeyed(numberOf(s, k), f, k === 'w' || k === 'h' || k === 'feather' ? Math.max(0, r2(v)) : r2(v))
  }
  return out
}

export const hasKeyAt = (s: Shape, f: number): boolean => LIE.some((k) => keyAt(numberOf(s, k), f))
/** Keys on its place, size and turn at `f`, or those taken away. */
export function toggleLie(s: Shape, f: number): Shape {
  const has = hasKeyAt(s, f)
  const out: Shape = { ...s }
  for (const k of LIE) {
    const v = numberOf(s, k)
    if (keyAt(v, f) === has) out[k] = toggleKey(v, f)
  }
  return out
}

/** The shapes of an item at a timeline frame. */
export const shapesNow = (item: KeyedItem, frame: number, shapes = item.shapes): ShapeAt[] => shapesAt(shapes ?? [], itemKeyFrame(item, frame - item.start))

/** "Rectangle 1": a shape is told by its kind and its place in the list. */
export const shapeName = (shapes: readonly Pick<Shape, 'id' | 'kind'>[], id: string, m: Messages): string => {
  const i = shapes.findIndex((s) => s.id === id)
  return i < 0 ? '' : m.cut.shapeName(m.cut.kind[shapes[i]!.kind], i + 1)
}

/** The one edit that gives an item these shapes (none: no masks). */
export const shapesOp = (seq: Sequence, item: KeyedItem, shapes: readonly Shape[]): Op => ({ op: 'setItem', sequence: seq.id, item: item.id, patch: { shapes: shapes.length ? [...shapes] : null }, expect: item.version }) as Op
