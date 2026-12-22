// Plain numbers per frame for a resolved layer: its own keyed values, plus what its preset effects add; and the props
// its page effects get (stage 3).
// Pure. The Rust `values_at` (ovs-render compose/values.rs) repeats this operation for operation and both are
// pinned by conformance/keys/values.json. Spec: stage 1 in Open-VFX-Studio-dev (2026-12-17-effects-keyframes-speed-design).
import { cutPageProps, cutScale, isCutKind, rampOpacity } from './cuts.js'
import { gradeAt, type GradeValues } from './grade.js'
import { valueAt, type Keyed } from './keys.js'
import { pickAt, type PickValues } from './pick.js'
import { itemKeyFrame, type Layer } from './resolve.js'
import { isPageEffect, type ClipItem, type PageEffect, type PresetEffect, type Shape } from './schema.js'
import { clipSpeedMap, keyTime } from './timemap.js'

export type Wash = { color: string; amount: number }

export type FrameValues = {
  x: number
  y: number
  scale: number
  scaleX: number
  scaleY: number
  rotation: number
  opacity: number
  anchorX: number
  anchorY: number
  cropLeft: number
  cropRight: number
  cropTop: number
  cropBottom: number
  exposure: number
  contrast: number
  saturation: number
  temperature: number
  vibrance: number
  volumeDb: number
  washes: Wash[]
  /** The wheels, curves and LUT of its colour block (grade.ts); absent when it uses none of them. */
  grade?: GradeValues
  /** The one colour its colour block is kept to (pick.ts); absent without one. */
  pick?: PickValues
}

export const NEUTRAL: FrameValues = {
  x: 0,
  y: 0,
  scale: 1,
  scaleX: 1,
  scaleY: 1,
  rotation: 0,
  opacity: 1,
  anchorX: 0,
  anchorY: 0,
  cropLeft: 0,
  cropRight: 0,
  cropTop: 0,
  cropBottom: 0,
  exposure: 0,
  contrast: 0,
  saturation: 0,
  temperature: 0,
  vibrance: 0,
  volumeDb: 0,
  washes: [],
}

/** The key time a layer reads its keys at on timeline `frame`: `keyFrom + (frame - start)`, or for a layer with speed
 *  the key time its map gives there (`keyTime(speed, frame - start)`). */
function layerKeyTime(layer: Pick<Layer, 'start' | 'keyFrom' | 'speed'>, frame: number): number {
  return layer.speed ? keyTime(layer.speed, frame - layer.start) : (layer.keyFrom ?? 0) + (frame - layer.start)
}

/** The layer's values at timeline `frame` (may be fractional, for audio): keys are read at `keyFrom + (frame - start)`,
 *  or for a layer with speed at the key time its map gives there (`keyTime(speed, frame - start)`). */
export function layerValuesAt(layer: Pick<Layer, 'start' | 'keyFrom' | 'speed' | 'transform' | 'color' | 'volumeDb' | 'effects' | 'cut' | 'ramps'>, frame: number): FrameValues {
  const k = layerKeyTime(layer, frame)
  const t = layer.transform
  const c = layer.color
  const at = (v: Keyed | undefined, d: number): number => valueAt(v ?? d, k)
  const out: FrameValues = {
    x: at(t.x, 0),
    y: at(t.y, 0),
    scale: at(t.scale, 1),
    scaleX: at(t.scaleX, 1),
    scaleY: at(t.scaleY, 1),
    rotation: at(t.rotation, 0),
    opacity: at(t.opacity, 1),
    anchorX: at(t.anchorX, 0),
    anchorY: at(t.anchorY, 0),
    cropLeft: at(t.cropLeft, 0),
    cropRight: at(t.cropRight, 0),
    cropTop: at(t.cropTop, 0),
    cropBottom: at(t.cropBottom, 0),
    exposure: at(c?.exposure, 0),
    contrast: at(c?.contrast, 0),
    saturation: at(c?.saturation, 0),
    temperature: at(c?.temperature, 0),
    vibrance: at(c?.vibrance, 0),
    volumeDb: at(layer.volumeDb, 0),
    washes: [],
  }
  const grade = gradeAt(c, k)
  if (grade) out.grade = grade
  const pick = pickAt(c, k)
  if (pick) out.pick = pick
  for (const e of layer.effects ?? []) {
    const ch = e.channels
    // An empty key list contributes nothing (it is skipped, not read as 0).
    if (ch.x && ch.x.length > 0) out.x = out.x + valueAt({ keys: ch.x }, k)
    if (ch.y && ch.y.length > 0) out.y = out.y + valueAt({ keys: ch.y }, k)
    if (ch.scale && ch.scale.length > 0) out.scale = out.scale * valueAt({ keys: ch.scale }, k)
    if (e.effect === 'flash' && ch.wash && ch.wash.length > 0) out.washes.push({ color: e.settings.color ?? '#ffffff', amount: valueAt({ keys: ch.wash }, k) })
  }
  // A fade, and a zoom transition about the middle of the frame (scaling itself goes about the anchor).
  if (layer.ramps) out.opacity = out.opacity * rampOpacity(layer.ramps, frame)
  if (layer.cut) {
    const k = cutScale(layer.cut, frame)
    if (k !== 1) {
      out.x = out.x * k + out.anchorX * (k - 1)
      out.y = out.y * k + out.anchorY * (k - 1)
      out.scale = out.scale * k
    }
  }
  return out
}

/** A drawn mask at one frame. */
export type ShapeAt = { id: string; kind: Shape['kind']; x: number; y: number; w: number; h: number; rotation: number; feather: number; invert: boolean; points?: Shape['points'] }

/** The layer's drawn masks at timeline `frame`, their keys read as `layerValuesAt` reads the others. The Rust
 *  `shapes_at`. */
export function layerShapesAt(layer: Pick<Layer, 'start' | 'keyFrom' | 'speed' | 'shapes'>, frame: number): ShapeAt[] {
  return layer.shapes ? shapesAt(layer.shapes, layerKeyTime(layer, frame)) : []
}

/** Drawn masks at key time `k`. */
export function shapesAt(shapes: readonly Shape[], k: number): ShapeAt[] {
  return shapes.map((s) => ({
    id: s.id,
    kind: s.kind,
    x: valueAt(s.x, k),
    y: valueAt(s.y, k),
    w: Math.max(0, valueAt(s.w, k)),
    h: Math.max(0, valueAt(s.h, k)),
    rotation: valueAt(s.rotation ?? 0, k),
    feather: Math.max(0, valueAt(s.feather ?? 0, k)),
    invert: s.invert === true,
    ...(s.points ? { points: s.points } : {}),
  }))
}

/** A clip's values at `frame` of the sequence it is in, as its layer carries them: keys read at its own key time
 *  (`itemKeyFrame`, or through its time map when it has speed), the effects that are on. The Rust `clip_values_at`;
 *  the preview's picking places a clip with it. */
export function clipValuesAt(item: ClipItem, frame: number): FrameValues {
  const speed = clipSpeedMap(item)
  return layerValuesAt({
    start: item.start,
    ...(speed ? { speed } : { keyFrom: itemKeyFrame(item) }),
    transform: item.transform,
    volumeDb: item.volumeDb,
    ...(item.color ? { color: item.color } : {}),
    effects: (item.effects ?? []).filter((e): e is PresetEffect => e.on && !isPageEffect(e)),
  }, frame)
}

/** A page effect's settings at a frame: what its page gets as `ovs.props` (stage 3). */
export type PageProps = Record<string, number | string | boolean>

/** A page effect's settings at key time `keyTime` (source frames, as `layerValuesAt` reads keys): numbers through
 *  their keys (`valueAt`), text and flags as they are. A setting absent from the clip is absent here: the effect host
 *  fills the header's defaults. The Rust `page_props_at`. */
export function pagePropsAt(e: PageEffect, keyTime: number): PageProps {
  const out: PageProps = {}
  for (const [name, v] of Object.entries(e.settings)) out[name] = typeof v === 'string' || typeof v === 'boolean' ? v : valueAt(v, keyTime)
  return out
}

/** The props of each of the layer's page effects at timeline `frame`, in order (empty when it has none), read at the
 *  key time `layerValuesAt` reads its keys at. The Rust `page_props_at_layer`. */
export function layerPagePropsAt(layer: Pick<Layer, 'start' | 'keyFrom' | 'speed' | 'pages' | 'cut'>, frame: number): PageProps[] {
  const pages = layer.pages ?? []
  if (pages.length === 0) return []
  const k = layerKeyTime(layer, frame)
  const props = pages.map((e) => pagePropsAt(e, k))
  // The last page is the transition's own.
  if (layer.cut && !isCutKind(layer.cut.kind)) Object.assign(props[props.length - 1]!, cutPageProps(layer.cut, frame))
  return props
}
