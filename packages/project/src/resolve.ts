// Pure module: no node imports (R5). The browser preview imports it via `@ovs/project/resolve`.
import { isKeyed, type Keyed } from './keys.js'
import { isPageEffect, trackHeard, type BlurRegion, type ClipItem, type Color, type Item, type PageEffect, type PresetEffect, type Project, type Sequence, type Transform } from './schema.js'
import { clipLength, clipSpeedMap, isReverse, keyFrameAt, keyTime, shownFrame, timelineOfKey, type SpeedMap } from './timemap.js'
import { mixStep, toneOf, type DuckRef, type MixStep, type Tone } from './sound.js'

export type LayerSource =
  | { file: string; assetId: string; proxy: string | null; inSec: number; hasAudio: boolean; assetKind: 'video' | 'audio' | 'image' }
  | { scene: string; props: Record<string, unknown>; inSec: number; /** The scene's length in frames (its useScene().durationInFrames): the item's in point plus its duration. */ durationFrames?: number }
  | { text: string; style: string }
  /** A blur item: what is beneath `region` (project pixels) is blurred or pixelated by `strength` pixels. */
  | { region: BlurRegion; effect: 'blur' | 'pixelate'; strength: number }

export type Layer = {
  kind: 'video' | 'audio' | 'caption' | 'blur'
  /** Stacking rank, 0 = bottom; unique across all layers of one resolve. */
  z: number
  /** Frames, absolute on the root sequence timeline, clipped to the requested range. */
  start: number
  end: number
  itemId: string
  source: LayerSource
  transform: Transform
  volumeDb: Keyed
  /**
   * The item's key frame at `start`: a clip's `in + cut`, a scene's `(in ?? 0) + cut`. Keys are in this time, so a
   * trim or split rewrites none. Present only when the item has a keyed number, a colour block or an effect (preset or
   * page) that is on, and never on a layer with `speed`.
   */
  keyFrom?: number
  /**
   * A clip with speed: its time map, `cut` being the clip's `speedCut` plus the frames the layer starts after the clip.
   * Timeline frame `start + t` shows key time `keyTime(speed, t)` (where its keys are read) and the source frame
   * `shownFrame` of it; `source.inSec` is the frame shown at `start`. Present on every layer of such a clip.
   */
  speed?: SpeedMap
  /** A clip's colour block (video layers). */
  color?: Color
  /** A clip's preset effects that are on, in order (video layers); absent when none. */
  effects?: PresetEffect[]
  /** A clip's page effects that are on, in order (video and image layers); absent when none. Stage 3. */
  pages?: PageEffect[]
  /** A clip's mask (video layers only): the mask file, the source seconds it covers and how it is applied. */
  mask?: LayerMask
  /** The strips a sound passes on its way out, from its own track to the root sequence's master, those that change it
   *  (sound layers only; absent when none does). */
  mix?: MixStep[]
  /** A clip's tone: its bands and voice tools that change something (sound layers only). The sound is then read from
   *  the file made with it (ovs-render tone.rs), as a clip with speed is. */
  tone?: Tone
  /** The ducked tracks it passes on its way out (sound layers only; absent when none is). */
  ducks?: DuckRef[]
}

export type LayerMask = { file: string; assetId: string; fromSec: number; toSec: number; invert: boolean; feather: number; grow: number }

export class ResolveError extends Error {
  readonly code = 'Invalid' as const
  constructor(message: string) {
    super(`Invalid: ${message}`)
  }
}

/**
 * The item's own key time `cut` frames after its start on the timeline: a clip's source frames, a scene's scene frames.
 * A clip with speed: the key time its map gives there, rounded half up (`keyFrameAt`). The one place this mapping
 * lives; the studio's Properties tab and the key tools call it too.
 */
export function itemKeyFrame(item: Item, cut = 0): number {
  switch (item.type) {
    case 'clip': {
      const map = clipSpeedMap(item)
      return map ? keyFrameAt(map, cut) : item.in + cut
    }
    case 'scene':
      return (item.in ?? 0) + cut
    default:
      return cut
  }
}

/**
 * The frame of the item's sequence at which its key time `f` falls: the inverse of `itemKeyFrame`. A clip with speed:
 * the first frame whose rounded key time reaches `f` (`timelineOfKey`), or null when the clip never shows `f`.
 */
export function itemTimelineFrame(item: Item, f: number): number | null {
  if (item.type === 'clip') {
    const map = clipSpeedMap(item)
    if (map) {
      const t = timelineOfKey(map, clipLength(item), f)
      return t === null ? null : item.start + t
    }
  }
  return item.start + f - itemKeyFrame(item, 0)
}

/** A clip's speed frame `cut` frames after its start (speed keys are in speed frames): `speedCut + cut`. */
export function speedKeyFrame(item: ClipItem, cut: number): number {
  return (item.speedCut ?? 0) + cut
}

/** The frame of the clip's sequence at which its speed frame `f` falls: the inverse of `speedKeyFrame`. */
export function speedTimelineFrame(item: ClipItem, f: number): number {
  return item.start + f - (item.speedCut ?? 0)
}

function hasKeyedNumber(o: object): boolean {
  return Object.values(o).some((v) => typeof v === 'object' && v !== null && isKeyed(v as Keyed))
}

/** True when a layer made from the item carries `keyFrom`: a keyed number, a colour block or an effect that is on. */
export function itemUsesKeys(item: Item): boolean {
  if (item.type === 'clip') return hasKeyedNumber(item.transform) || isKeyed(item.volumeDb) || item.color !== undefined || (item.effects ?? []).some((e) => e.on)
  if (item.type === 'scene') return hasKeyedNumber(item.transform)
  return false
}

const MAX_DEPTH = 8
const IDENTITY: Transform = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }

function isAbs(p: string): boolean {
  return /^[A-Za-z]:[\\/]/.test(p) || p.startsWith('/') || p.startsWith('\\')
}

/** Tiny pure path join (forward slashes) so this module needs no node:path. */
export function joinPath(dir: string, p: string): string {
  if (isAbs(p) || dir === '') return p
  return dir.replace(/\\/g, '/').replace(/\/+$/, '') + '/' + p.replace(/\\/g, '/')
}

type Raw = { layer: Omit<Layer, 'z'>; key: number[] }

/**
 * Flattens `sequenceId` (recursing into nested sequence items) into positioned layers,
 * dropping muted tracks and clipping to `range` (frames). A sequence with a `solo` track is heard from its solo tracks
 * only (`audio` layers; pictures stay); a sequence item on a track that is not heard is silent as a whole. `projectDir` resolves relative asset paths.
 */
export function resolveTimeline(
  project: Project,
  sequences: Map<string, Sequence>,
  sequenceId: string,
  range: { start: number; end: number },
  projectDir = '',
  /** Filled with each layer's track in `sequenceId` (its index), in the layers' order. */
  roots?: number[],
): Layer[] {
  const fps = project.fps
  const out: Raw[] = []

  const walk = (seqId: string, shift: number, win: { lo: number; hi: number }, depth: number, stack: string[], prefix: number[], heard: boolean, outer: MixStep[], outerDucks: DuckRef[]): void => {
    if (stack.includes(seqId)) throw new ResolveError(`sequence cycle: ${[...stack, seqId].join(' -> ')}`)
    if (depth > MAX_DEPTH) throw new ResolveError(`sequence nesting deeper than ${MAX_DEPTH}`)
    const seq = sequences.get(seqId)
    if (!seq) throw new ResolveError(`sequence ${seqId} not found`)
    seq.tracks.forEach((track, ti) => {
      if (track.muted) return
      const on = heard && trackHeard(seq.tracks, track)
      const steps = [...mixStep(track.volumeDb, track.pan), ...mixStep(seq.masterDb), ...outer]
      const ducks = [...(track.duck ? [{ sequence: seqId, track: track.id, shift }] : []), ...outerDucks]
      const mix = { ...(steps.length > 0 ? { mix: steps } : {}), ...(ducks.length > 0 ? { ducks } : {}) }
      track.items.forEach((item, ii) => {
        const len = item.type === 'clip' ? clipLength(item) : item.type === 'sequence' ? item.out - item.in : item.duration
        const s = item.start + shift
        const lo = Math.max(s, win.lo)
        const hi = Math.min(s + len, win.hi)
        if (hi <= lo) return
        const cut = lo - s
        const key = [...prefix, ti, ii]
        const base = { start: lo, end: hi, itemId: item.id }
        switch (item.type) {
          case 'clip': {
            const asset = project.assets[item.asset]
            if (!asset) throw new ResolveError(`asset ${item.asset} not found (item ${item.id})`)
            const clipMap = clipSpeedMap(item)
            const speed = clipMap ? { ...clipMap, cut: clipMap.cut + cut } : undefined
            const inSec = (speed ? shownFrame(isReverse(speed.speed), keyTime(speed, 0)) : item.in + cut) / fps
            const source = {
              file: joinPath(projectDir, asset.path),
              assetId: asset.id,
              proxy: asset.proxy ? joinPath(projectDir, asset.proxy) : null,
              inSec,
              hasAudio: asset.hasAudio,
              assetKind: asset.kind,
            }
            let mask: LayerMask | undefined
            if (item.mask) {
              const m = project.assets[item.mask.asset]
              if (!m) throw new ResolveError(`mask asset ${item.mask.asset} not found (item ${item.id})`)
              const { invert, feather, grow } = item.mask
              mask = { file: joinPath(projectDir, m.path), assetId: m.id, fromSec: m.maskFromSec ?? 0, toSec: m.maskToSec ?? 0, invert, feather, grow }
            }
            const sound = on && item.audio !== false
            const own = mixStep(undefined, item.sound?.pan)
            const tone = toneOf(item.sound)
            const heardAs = { ...mix, ...(own.length > 0 ? { mix: [...own, ...steps] } : {}), ...(tone ? { tone } : {}) }
            // A clip with speed carries its map instead of keyFrom: its keys are read through the map.
            const keyed = speed ? { speed } : itemUsesKeys(item) ? { keyFrom: itemKeyFrame(item, cut) } : {}
            const effects = (item.effects ?? []).filter((e) => e.on)
            const presets = effects.filter((e): e is PresetEffect => !isPageEffect(e))
            const pages = effects.filter(isPageEffect)
            const look = { ...(item.color ? { color: item.color } : {}), ...(presets.length > 0 ? { effects: presets } : {}), ...(pages.length > 0 ? { pages } : {}) }
            if (track.kind === 'audio' || asset.kind === 'audio') {
              if (sound) out.push({ layer: { ...base, kind: 'audio', source, transform: item.transform, volumeDb: item.volumeDb, ...keyed, ...heardAs }, key })
            } else {
              out.push({ layer: { ...base, kind: 'video', source, transform: item.transform, volumeDb: item.volumeDb, ...(mask ? { mask } : {}), ...keyed, ...look }, key })
              if (sound && asset.kind === 'video' && asset.hasAudio) {
                out.push({ layer: { ...base, kind: 'audio', source, transform: item.transform, volumeDb: item.volumeDb, ...keyed, ...heardAs }, key })
              }
            }
            break
          }
          case 'scene':
            out.push({
              // From its in point; the scene is that much longer than the item (its durationInFrames).
              layer: { ...base, kind: 'video', source: { scene: item.src, props: item.props, inSec: ((item.in ?? 0) + cut) / fps, durationFrames: (item.in ?? 0) + item.duration }, transform: item.transform, volumeDb: 0, ...(itemUsesKeys(item) ? { keyFrom: itemKeyFrame(item, cut) } : {}) },
              key,
            })
            break
          case 'caption':
            out.push({ layer: { ...base, kind: 'caption', source: { text: item.text, style: item.style }, transform: IDENTITY, volumeDb: 0 }, key })
            break
          case 'blur':
            out.push({ layer: { ...base, kind: 'blur', source: { region: item.region, effect: item.kind, strength: item.strength }, transform: IDENTITY, volumeDb: 0 }, key })
            break
          case 'sequence':
            walk(item.sequence, shift + item.start - item.in, { lo, hi }, depth + 1, [...stack, seqId], key, on, steps, ducks)
            break
        }
      })
    })
  }

  walk(sequenceId, 0, { lo: range.start, hi: range.end }, 0, [], [], true, [], [])

  const cmp = (a: number[], b: number[]): number => {
    for (let i = 0; i < Math.min(a.length, b.length); i++) if (a[i] !== b[i]) return a[i]! - b[i]!
    return a.length - b.length
  }
  out.sort((a, b) => cmp(a.key, b.key))
  roots?.push(...out.map((r) => r.key[0]!))
  return out.map((r, z) => ({ ...r.layer, z }))
}
