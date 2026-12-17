// Plain numbers per frame for a resolved layer: its own keyed values, plus what its preset effects add.
// Pure. The Rust `values_at` (ovs-render compose/values.rs) repeats this operation for operation and both are
// pinned by conformance/keys/values.json. Spec: stage 1 in Open-VFX-Studio-dev (2026-12-17-effects-keyframes-speed-design).
import { valueAt, type Keyed } from './keys.js'
import { itemKeyFrame, type Layer } from './resolve.js'
import type { ClipItem } from './schema.js'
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

/** The layer's values at timeline `frame` (may be fractional, for audio): keys are read at `keyFrom + (frame - start)`,
 *  or for a layer with speed at the key time its map gives there (`keyTime(speed, frame - start)`). */
export function layerValuesAt(layer: Pick<Layer, 'start' | 'keyFrom' | 'speed' | 'transform' | 'color' | 'volumeDb' | 'effects'>, frame: number): FrameValues {
  const k = layer.speed ? keyTime(layer.speed, frame - layer.start) : (layer.keyFrom ?? 0) + (frame - layer.start)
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
  for (const e of layer.effects ?? []) {
    const ch = e.channels
    // An empty key list contributes nothing (it is skipped, not read as 0).
    if (ch.x && ch.x.length > 0) out.x = out.x + valueAt({ keys: ch.x }, k)
    if (ch.y && ch.y.length > 0) out.y = out.y + valueAt({ keys: ch.y }, k)
    if (ch.scale && ch.scale.length > 0) out.scale = out.scale * valueAt({ keys: ch.scale }, k)
    if (e.effect === 'flash' && ch.wash && ch.wash.length > 0) out.washes.push({ color: e.settings.color ?? '#ffffff', amount: valueAt({ keys: ch.wash }, k) })
  }
  return out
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
    effects: (item.effects ?? []).filter((e) => e.on),
  }, frame)
}
