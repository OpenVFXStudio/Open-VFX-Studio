// What a change of the project's size does to what is placed in the frame (op `setProject`; plan 2026-12-22-pro-workspace,
// "Project settings"). Pure. The Rust refit.rs repeats it operation for operation; conformance/ops/project-settings.json
// pins both. Distances are rounded to a thousandth of a pixel
// and scales to six decimals, so a change there and back ends where it began.
//
// - A picture that fills the frame goes on filling it (its sides are cut), with the same place of it in the middle as
//   far as the picture reaches.
// - A picture shown whole in the middle, up to the frame's edge, is shown whole again.
// - Any other picture keeps its size beside the frame's short side and its place between the frame's edges; it gets
//   smaller only where it would no longer fit.
// - A scene is drawn at the new size by itself; only what moved it is moved along.
// - A blur stays over the picture it covered.
// - Drawn masks stay where they are on their picture; a scene's and an adjustment clip's go with the frame's sides.
// - The words of captions stay as big beside the frame's short side.
// Nothing is stretched. Which rule holds is asked at each key, so a clip that goes from full to a corner does so again.
import { isKeyed, valueAt, type Key, type Keyed } from './keys.js'
import { itemKeyFrame } from './resolve.js'
import { freshDy } from './caption-fresh.js'
import { isPageEffect, itemEnd, type Asset, type BlurRegion, type CaptionLook, type ClipItem, type Item, type PresetEffect, type Sequence, type Shape, type Transform } from './schema.js'

export type FrameSize = { width: number; height: number }
/** The size a video is shown at, where its asset has another: files that are stored on their side (phones). */
export type PictureSizes = Record<string, [number, number]>

type Vec = [number, number]
const X = 0
const Y = 1

/** Rounded to `unit` parts of one; never -0. */
const round = (v: number, unit: number): number => Math.floor(v * unit + 0.5) / unit + 0
const SCALE = 1e6
const PIXEL = 1e3
/** How far short of the frame's edge still counts as at it, beside the frame's short side: a video model's 832x480 in a
 *  16:9 frame is meant to fill it, and a line that thin beside it would grow into a bar in another shape. */
const NEAR = 1 / 40
const dims = (s: FrameSize): Vec => [s.width, s.height]

type Values = { pos: Vec; scale: number; stretch: Vec; rotation: number; anchor: Vec; crop: [number, number, number, number] }

function valuesAt(t: Transform, f: number): Values {
  const at = (v: Keyed | undefined, d: number): number => valueAt(v ?? d, f)
  return {
    pos: [at(t.x, 0), at(t.y, 0)],
    scale: at(t.scale, 1),
    stretch: [at(t.scaleX, 1), at(t.scaleY, 1)],
    rotation: at(t.rotation, 0),
    anchor: [at(t.anchorX, 0), at(t.anchorY, 0)],
    crop: [at(t.cropLeft, 0), at(t.cropRight, 0), at(t.cropTop, 0), at(t.cropBottom, 0)],
  }
}

/** How far a picture of `pic` is scaled to lie whole in `frame`. */
const fitOf = (pic: Vec, frame: Vec): number => Math.min(frame[X] / pic[X], frame[Y] / pic[Y])

/** The cosine and sine of an angle in degrees, exact at the quarter turns, and which quarter turn it is (or null). */
function turnOf(deg: number): { c: number; s: number; quarter: number | null } {
  const d = deg - 360 * Math.floor(deg / 360)
  if (d === 0) return { c: 1, s: 0, quarter: 0 }
  if (d === 90) return { c: 0, s: 1, quarter: 1 }
  if (d === 180) return { c: -1, s: 0, quarter: 2 }
  if (d === 270) return { c: 0, s: -1, quarter: 3 }
  const a = (d * Math.PI) / 180
  return { c: Math.cos(a), s: Math.sin(a), quarter: null }
}

/** Where a picture lies: its drawn size along the frame's sides (unturned for a slanted one) and its middle, from the
 *  frame's middle; `arm` is the anchor turned and scaled (as the render's `place` does it). */
type Place = { size: Vec; at: Vec; arm: Vec }

function placeOf(v: Values, box: Vec): Place {
  const { c, s, quarter } = turnOf(v.rotation)
  const m: Vec = [v.scale * v.stretch[X], v.scale * v.stretch[Y]]
  const arm: Vec = [m[X] * (v.anchor[X] * c - v.anchor[Y] * s), m[Y] * (v.anchor[X] * s + v.anchor[Y] * c)]
  const own: Vec = quarter === 1 || quarter === 3 ? [box[Y], box[X]] : box
  return {
    size: [own[X] * Math.abs(m[X]), own[Y] * Math.abs(m[Y])],
    at: [v.pos[X] + v.anchor[X] - arm[X], v.pos[Y] + v.anchor[Y] - arm[Y]],
    arm,
  }
}

/** Whether the picture (without what is cropped off) covers the whole frame, give or take `NEAR` of its short side. */
function covers(v: Values, box: Vec, p: Place, frame: Vec): boolean {
  const m: Vec = [v.scale * v.stretch[X], v.scale * v.stretch[Y]]
  if (m[X] === 0 || m[Y] === 0) return false
  const { c, s } = turnOf(v.rotation)
  const slack = Math.min(frame[X], frame[Y]) * NEAR
  for (const cx of [-0.5, 0.5])
    for (const cy of [-0.5, 0.5]) {
      const dx = (cx * frame[X] - p.at[X]) / m[X]
      const dy = (cy * frame[Y] - p.at[Y]) / m[Y]
      const u = dx * c + dy * s
      const w = dy * c - dx * s
      const su = slack / Math.min(Math.abs(m[X]), Math.abs(m[Y]))
      if (u < -box[X] / 2 + v.crop[0] * box[X] - su || u > box[X] / 2 - v.crop[1] * box[X] + su) return false
      if (w < -box[Y] / 2 + v.crop[2] * box[Y] - su || w > box[Y] / 2 - v.crop[3] * box[Y] + su) return false
    }
  return true
}

type Kind = 'fill' | 'whole' | 'placed'

/** One clip's picture in the old and the new frame. */
type Refit = { from: Vec; to: Vec; box: Vec; next: Vec; /** New fitted size / old fitted size. */ fit: number }

function refitOf(pic: Vec | null, from: Vec, to: Vec): Refit {
  const p = pic ?? from
  const k0 = fitOf(p, from)
  const k1 = fitOf(p, to)
  return { from, to, box: [p[X] * k0, p[Y] * k0], next: [p[X] * k1, p[Y] * k1], fit: k1 / k0 }
}

/** What the picture is at a key time, and how much bigger it is drawn in the new frame. */
function sizing(r: Refit, v: Values): { kind: Kind; ratio: number; plain: boolean; place: Place } {
  const place = placeOf(v, r.box)
  const { from, to } = r
  const plain = turnOf(v.rotation).quarter !== null && v.crop.every((c) => c === 0)
  const [w, h] = place.size
  if (covers(v, r.box, place, from)) {
    if (!plain) return { kind: 'fill', ratio: Math.max(to[X] / from[X], to[Y] / from[Y]), plain, place }
    // Sized by how much bigger it was than it had to be.
    const was = Math.max(from[X] / w, from[Y] / h)
    return { kind: 'fill', ratio: Math.max(to[X] / w, to[Y] / h) / Math.min(was, 1), plain, place }
  }
  const slack = Math.min(from[X], from[Y]) * NEAR
  if (Math.abs(place.at[X]) < 0.5 && Math.abs(place.at[Y]) < 0.5 && (w >= from[X] - slack || h >= from[Y] - slack)) {
    // As it lies (turned on its side, say), no bigger than fills the frame when it reached over one edge.
    const whole = fitOf([w, h], to) / fitOf([w, h], from)
    const over = w > from[X] + slack || h > from[Y] + slack
    return { kind: 'whole', ratio: over ? Math.min(whole, Math.max(to[X] / w, to[Y] / h)) : whole, plain, place }
  }
  let ratio = Math.min(to[X], to[Y]) / Math.min(from[X], from[Y])
  if (w > 0 && w <= from[X] + slack) ratio = Math.min(ratio, to[X] / w)
  if (h > 0 && h <= from[Y] + slack) ratio = Math.min(ratio, to[Y] / h)
  return { kind: 'placed', ratio, plain, place }
}

/** The new distance from the middle, along one side, of a placed picture: the same share of the room it has there; one
 *  that lay outside the frame lies outside again. */
function placed(at: number, from: number, to: number, w0: number, w1: number): number {
  const a = Math.abs(at)
  const room0 = Math.max(0, (from - w0) / 2)
  const room1 = Math.max(0, (to - w1) / 2)
  const share = room0 > 0 ? Math.min(room1 / room0, (2 * to) / from) : 0
  let out: number
  if (a <= room0) out = a * share
  else {
    out = room0 * share + (a - room0) * (w0 > 0 ? w1 / w0 : to / from)
    if (a >= (from + w0) / 2 - 0.5) out = Math.max(out, (to + w1) / 2)
  }
  return at < 0 ? -out : out
}

const KEYED_FIELDS = ['x', 'y', 'scale', 'scaleX', 'scaleY', 'rotation', 'anchorX', 'anchorY', 'cropLeft', 'cropRight', 'cropTop', 'cropBottom'] as const

/** The key times the picture is looked at: `start` and every key. */
function timesOf(t: Transform, start: number): number[] {
  const out = new Set([start])
  for (const k of KEYED_FIELDS) {
    const v = t[k]
    if (v !== undefined && isKeyed(v)) for (const key of v.keys) out.add(key.f)
  }
  return [...out].sort((a, b) => a - b)
}

/** `v` with each value (and its handles) worked out by `make(value, key time)`; a plain number is made at `still`.
 *  A value that stays (to a hundredth of the unit) keeps every digit it had. */
function mapKeyed(v: Keyed, still: number, unit: number, make: (v: number, f: number) => { v: number; by: number }): Keyed {
  const fine = (n: number, old: number): number => (Math.abs(n - old) * unit < 0.01 ? old : round(n, unit))
  if (!isKeyed(v)) return fine(make(v, still).v, v)
  return {
    keys: v.keys.map((k): Key => {
      const n = make(k.v, k.f)
      const out: Key = { ...k, v: fine(n.v, k.v) }
      if (k.in) out.in = { x: k.in.x, v: fine(k.in.v * n.by, k.in.v) }
      if (k.out) out.out = { x: k.out.x, v: fine(k.out.v * n.by, k.out.v) }
      return out
    }),
  }
}

/** A clip's transform in the new frame. */
function clipTransform(t: Transform, r: Refit, start: number): Transform {
  const times = timesOf(t, start)
  const looks = times.map((f) => ({ f, ...sizing(r, valuesAt(t, f)) }))
  // What a number without keys goes by: the first time the picture fills the frame, else its first frame.
  const still = (looks.find((l) => l.kind === 'fill') ?? looks.find((l) => l.f === start)!).f
  const at = (f: number) => looks.find((l) => l.f === f)!
  const next: Transform = { ...t }
  next.scale = mapKeyed(t.scale, still, SCALE, (v, f) => {
    const by = at(f).ratio / r.fit
    return { v: v * by, by }
  })
  for (const k of ['anchorX', 'anchorY'] as const) {
    const v = t[k]
    if (v !== undefined) next[k] = mapKeyed(v, still, PIXEL, (a) => ({ v: a * r.fit, by: r.fit }))
  }
  // The room a picture that fills the frame has to each side, in its new size: the least of them for a place without keys.
  const roomAt = (f: number, side: 0 | 1): number => {
    const p = placeOf(valuesAt(next, f), r.next)
    return Math.max(0, (p.size[side] - r.to[side]) / 2)
  }
  const least = ([X, Y] as const).map((side) => Math.min(...looks.filter((l) => l.kind === 'fill' && l.plain).map((l) => roomAt(l.f, side)))) as Vec
  const along = (side: 0 | 1, keyed: boolean) => (v: number, f: number): { v: number; by: number } => {
    const was = at(f)
    const now = placeOf(valuesAt(next, f), r.next)
    const w0 = was.place.size[side]
    const w1 = now.size[side]
    const ratio = w0 > 0 ? w1 / w0 : was.ratio
    let c: number
    if (was.kind === 'fill') {
      c = was.place.at[side] * ratio
      if (was.plain) {
        const room = keyed ? roomAt(f, side) : least[side]
        c = Math.min(room, Math.max(-room, c))
      }
    } else if (was.kind === 'whole') c = was.place.at[side] * ratio
    else c = placed(was.place.at[side], r.from[side], r.to[side], w0, w1)
    const n = c - valuesAt(next, f).anchor[side] + now.arm[side]
    return { v: n, by: v !== 0 ? n / v : ratio }
  }
  next.x = mapKeyed(t.x, still, PIXEL, along(X, isKeyed(t.x)))
  next.y = mapKeyed(t.y, still, PIXEL, along(Y, isKeyed(t.y)))
  return next
}

/** A scene's transform: its page is the whole frame, so only its distances are measured by the new sides. */
function sceneTransform(t: Transform, from: Vec, to: Vec): Transform {
  const by: Vec = [to[X] / from[X], to[Y] / from[Y]]
  const next: Transform = { ...t }
  for (const [k, side] of [['x', X], ['y', Y], ['anchorX', X], ['anchorY', Y]] as const) {
    const v = t[k]
    if (v !== undefined) next[k] = mapKeyed(v, 0, PIXEL, (n) => ({ v: n * by[side], by: by[side] }))
  }
  return next
}

/** A preset that moves the picture by pixels (shake): as strong beside the frame as it was. */
function presetBy(e: PresetEffect, by: number): PresetEffect {
  const { x, y } = e.channels
  if (by === 1 || (x === undefined && y === undefined)) return e
  const keys = (ks: Key[]) => (mapKeyed({ keys: ks }, 0, PIXEL, (v) => ({ v: v * by, by })) as { keys: Key[] }).keys
  return {
    ...e,
    settings: { ...e.settings, strength: round(Math.min(200, Math.max(1, e.settings.strength * by)), PIXEL) },
    channels: { ...e.channels, ...(x ? { x: keys(x) } : {}), ...(y ? { y: keys(y) } : {}) },
  }
}

/** Drawn masks, their places and sizes `by` along each side and their soft edges `soft`. */
function shapesBy(shapes: Shape[], by: Vec, soft: number): Shape[] {
  const go = (v: Keyed, by: number, max = Infinity) => mapKeyed(v, 0, PIXEL, (n) => ({ v: Math.min(max, n * by), by }))
  return shapes.map((s) => ({
    ...s,
    x: go(s.x, by[X]),
    y: go(s.y, by[Y]),
    w: go(s.w, by[X]),
    h: go(s.h, by[Y]),
    ...(s.feather === undefined ? {} : { feather: go(s.feather, soft, 1000) }),
  }))
}

/** The pixels in a caption's look, whole and within its limits. */
function lookBy(look: CaptionLook, by: number): CaptionLook {
  const next: CaptionLook = { ...look }
  for (const [k, min, max] of [['size', 8, 400], ['outline', 0, 40], ['dx', -8000, 8000], ['dy', -8000, 8000]] as const) {
    const v = look[k]
    if (v !== undefined) next[k] = Math.min(max, Math.max(min, round(v * by, 1)))
  }
  return next
}

/** The caption tracks whose look changes with the frame, as `refitItems` for the items. Words that stand where new ones do
 *  go on doing so when the frame gets tall, or is no longer: above the buttons of the apps. The Rust `refit_looks`. */
export function refitLooks(sequences: Iterable<Sequence>, from: FrameSize, to: FrameSize): { sequence: string; track: string; look: CaptionLook }[] {
  const by = Math.min(to.width, to.height) / Math.min(from.width, from.height)
  const [was, now] = [freshDy('bottom', from), freshDy('bottom', to)]
  const out: { sequence: string; track: string; look: CaptionLook }[] = []
  for (const s of sequences)
    for (const t of s.tracks) {
      if (!t.look) continue
      const look = lookBy(t.look, by)
      if ((was === 0) !== (now === 0) && (t.look.place ?? 'bottom') === 'bottom' && (t.look.dy ?? 0) === was) {
        if (now) look.dy = now
        else delete look.dy
      }
      if (!same(look, t.look)) out.push({ sequence: s.id, track: t.id, look })
    }
  return out
}

const same = (a: unknown, b: unknown): boolean => JSON.stringify(a) === JSON.stringify(b)

/** Every item that changes when the frame goes from `from` to `to`, by sequence and in the order of its tracks. Versions
 *  are left as they are. `pictures`: see PictureSizes. */
export function refitItems(sequences: ReadonlyMap<string, Sequence>, assets: Readonly<Record<string, Asset>>, from: FrameSize, to: FrameSize, pictures: PictureSizes = {}): { sequence: string; item: Item }[] {
  const a = dims(from)
  const b = dims(to)
  const short = Math.min(b[X], b[Y]) / Math.min(a[X], a[Y])
  const refit = (c: ClipItem): Refit => {
    const s = assets[c.asset]
    const own = pictures[c.asset]
    const pic: Vec | null = own ?? (s && s.width !== null && s.height !== null && s.width > 0 && s.height > 0 ? [s.width, s.height] : null)
    return refitOf(pic, a, b)
  }
  const moved = new Map<ClipItem, Transform>()
  const transformOf = (c: ClipItem): Transform => {
    let t = moved.get(c)
    if (!t) moved.set(c, (t = clipTransform(c.transform, refit(c), itemKeyFrame(c))))
    return t
  }

  type Box = [number, number, number, number]
  /** Where what was in `box` (from the frame's middle) is now, for each picture under `track` in the frames [start, end). */
  const under = (seq: Sequence, track: number, start: number, end: number, box: Box, depth: number): { box: Box; by: number }[] => {
    const out: { box: Box; by: number }[] = []
    seq.tracks.slice(0, track).forEach((t) => {
      if (t.kind !== 'video') return
      for (const it of t.items) {
        const s = Math.max(start, it.start)
        const e = Math.min(end, itemEnd(it))
        if (e <= s) continue
        if (it.type === 'scene') out.push({ box: [(box[0] * b[X]) / a[X], (box[1] * b[Y]) / a[Y], (box[2] * b[X]) / a[X], (box[3] * b[Y]) / a[Y]], by: short })
        else if (it.type === 'sequence') {
          const child = sequences.get(it.sequence)
          if (child && depth < 8) out.push(...under(child, child.tracks.length, it.in + (s - it.start), it.in + (e - it.start), box, depth + 1))
        } else if (it.type === 'clip') {
          const r = refit(it)
          for (const f of s === e - 1 ? [s] : [s, e - 1]) {
            const k = itemKeyFrame(it, f - it.start)
            const was = placeOf(valuesAt(it.transform, k), r.box)
            const now = placeOf(valuesAt(transformOf(it), k), r.next)
            const reach: Vec = turnOf(valuesAt(it.transform, k).rotation).quarter === null ? [Math.max(...was.size), Math.max(...was.size)] : was.size
            if (was.size[X] <= 0 || was.size[Y] <= 0) continue
            if (box[2] < was.at[X] - reach[X] / 2 || box[0] > was.at[X] + reach[X] / 2 || box[3] < was.at[Y] - reach[Y] / 2 || box[1] > was.at[Y] + reach[Y] / 2) continue
            const by = now.size[X] / was.size[X]
            const go = (p: number, side: 0 | 1): number => now.at[side] + (p - was.at[side]) * by
            out.push({ box: [go(box[0], X), go(box[1], Y), go(box[2], X), go(box[3], Y)], by })
          }
        }
      }
    })
    return out
  }
  const blurRegion = (seq: Sequence, track: number, start: number, end: number, q: BlurRegion): { region: BlurRegion; by: number } => {
    const box: Box = [q.x - a[X] / 2, q.y - a[Y] / 2, q.x + q.w - a[X] / 2, q.y + q.h - a[Y] / 2]
    const all = under(seq, track, start, end, box, 0)
    const any = all.length > 0 ? all : [{ box: [(box[0] * b[X]) / a[X], (box[1] * b[Y]) / a[Y], (box[2] * b[X]) / a[X], (box[3] * b[Y]) / a[Y]] as Box, by: short }]
    // Over pictures that moved apart it covers all their places: it may hide more than it did, never less.
    const x0 = Math.floor(round(Math.min(...any.map((m) => m.box[0])) + b[X] / 2, PIXEL)) + 0
    const y0 = Math.floor(round(Math.min(...any.map((m) => m.box[1])) + b[Y] / 2, PIXEL)) + 0
    const x1 = Math.ceil(round(Math.max(...any.map((m) => m.box[2])) + b[X] / 2, PIXEL))
    const y1 = Math.ceil(round(Math.max(...any.map((m) => m.box[3])) + b[Y] / 2, PIXEL))
    return { region: { x: x0, y: y0, w: Math.max(1, x1 - x0), h: Math.max(1, y1 - y0) }, by: Math.max(...any.map((m) => m.by)) }
  }

  const presets = <T extends { effects?: ClipItem['effects'] | PresetEffect[] | undefined }>(it: T): T =>
    it.effects ? { ...it, effects: it.effects.map((e) => (isPageEffect(e) ? e : presetBy(e, short))) } : it

  const sides: Vec = [b[X] / a[X], b[Y] / a[Y]]
  const masks = <T extends { shapes?: Shape[] | undefined }>(it: T, by: Vec, soft: number): T => (it.shapes ? { ...it, shapes: shapesBy(it.shapes, by, soft) } : it)

  const out: { sequence: string; item: Item }[] = []
  for (const seq of sequences.values())
    seq.tracks.forEach((track, ti) => {
      if (track.kind === 'audio') return
      for (const it of track.items) {
        let next: Item = it
        if (it.type === 'clip') {
          const { fit } = refit(it)
          next = masks(presets({ ...it, transform: transformOf(it) }), [fit, fit], fit)
        } else if (it.type === 'scene') next = masks({ ...it, transform: sceneTransform(it.transform, a, b) }, sides, short)
        else if (it.type === 'adjustment') next = masks(presets(it), sides, short)
        else if (it.type === 'caption' && it.look) next = { ...it, look: lookBy(it.look, short) }
        else if (it.type === 'blur') {
          const m = blurRegion(seq, ti, it.start, itemEnd(it), it.region)
          next = { ...it, region: m.region, strength: round(Math.min(100, Math.max(1, it.strength * m.by)), PIXEL) }
        }
        if (next !== it && !same(next, it)) out.push({ sequence: seq.id, item: next })
      }
    })
  return out
}

/** A length in frames counted again at another rate, never past the end of what it measures: `frames` was rounded, so it
 *  may stand for up to half a frame less. The Rust `recount`. */
export function recount(frames: number, from: number, to: number): number {
  if (frames <= 0) return frames
  const n = to > from ? Math.floor(((frames - 0.5) * to) / from) : Math.floor((frames * to) / from + 0.5)
  return Math.max(1, n)
}

export type ProjectPatch = { width?: number; height?: number; fps?: number }
/**
 * What `setProject` takes. `pictures`: the size a video is shown at where its asset has another (the core fills it in).
 * Written by inverses only: `asIs` sets the size and leaves what is placed alone (the items go back by themselves), and
 * `durations` gives files the length in frames they had at the rate.
 */
export type ProjectEdit = { patch: ProjectPatch; pictures?: PictureSizes; asIs?: true; durations?: Record<string, number> }

/** The sizes and rates a project can be given. One that has another already (made by an agent) keeps working. */
export const SIDE = { min: 16, max: 8192 } as const
export const FPS_MAX = 240

const isObj = (o: unknown): o is Record<string, unknown> => typeof o === 'object' && o !== null && !Array.isArray(o)
const isSide = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v) && v > 0

/** What is wrong with a side of a frame, or null. `asIs`: it had this one, whatever it is. */
export function sideIssue(k: string, v: unknown, asIs = false): string | null {
  const [min, max] = asIs ? [1, Number.MAX_SAFE_INTEGER] : [SIDE.min, SIDE.max]
  return typeof v !== 'number' || !Number.isInteger(v) || v < min || v > max ? `${k} must be a whole number from ${SIDE.min} to ${SIDE.max}` : null
}

export const picturesIssue = (pictures: unknown): string | null =>
  pictures !== undefined && (!isObj(pictures) || !Object.values(pictures).every((p) => Array.isArray(p) && p.length === 2 && p.every(isSide))) ? 'pictures must give a width and a height for each asset' : null

/** What is wrong with a `setProject`, or null. */
export function projectEditIssue(op: Record<string, unknown>): string | null {
  const { patch, pictures, asIs, durations } = op
  if (!isObj(patch)) return 'setProject needs a patch: width, height or fps'
  const given = Object.entries(patch).filter(([, v]) => v !== undefined)
  if (given.length === 0) return 'setProject needs a patch: width, height or fps'
  if (asIs !== undefined && typeof asIs !== 'boolean') return 'asIs must be true or false'
  for (const [k, v] of given) {
    if (k === 'width' || k === 'height') {
      const issue = sideIssue(k, v, asIs === true)
      if (issue) return issue
    } else if (k === 'fps') {
      if (!isSide(v) || (durations === undefined && v > FPS_MAX)) return `fps must be above 0 and at most ${FPS_MAX}`
    } else return `${k} cannot be set on the project`
  }
  const issue = picturesIssue(pictures)
  if (issue) return issue
  if (durations !== undefined && (!isObj(durations) || !Object.values(durations).every((n) => typeof n === 'number' && Number.isInteger(n) && n >= 0))) return 'durations must give a number of frames for each asset'
  return null
}

/** Whether nothing stands at a frame yet: only then can the frame rate change, since every position is a frame number. */
export const nothingPlaced = (sequences: Iterable<Sequence>): boolean => {
  for (const s of sequences) if (s.markers.length > 0 || s.comments.length > 0 || s.tracks.some((t) => t.items.length > 0)) return false
  return true
}
