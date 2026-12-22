// Pure module: no node imports (R5). The browser preview imports it via `@ovs/project/resolve`.
import { isKeyed, type Keyed } from './keys.js'
import { isPageEffect, lookOf, trackHeard, type BlurRegion, type CaptionLook, type Chroma, type ClipItem, type Color, type Item, type PageEffect, type PresetEffect, type Project, type SceneItem, type Sequence, type Shape, type Steady, type Transform } from './schema.js'
import { cutPage, footage, footageFrame, isCutKind, pictureParts, pictureRamps, sequenceEdges, soundPart, type Cut, type LayerCut, type Ramp } from './cuts.js'
import { clipLength, clipSpeedMap, isReverse, keyFrameAt, keyTime, shownFrame, timelineOfKey, type SpeedMap } from './timemap.js'
import { saidWords, type SaidWord } from './caption-words.js'
import { mixStep, toneOf, type DuckRef, type MixStep, type Tone } from './sound.js'

export type LayerSource =
  | { file: string; assetId: string; proxy: string | null; inSec: number; hasAudio: boolean; assetKind: 'video' | 'audio' | 'image' }
  | { scene: string; props: Record<string, unknown>; inSec: number; /** The scene's length in frames (its useScene().durationInFrames): the item's in point plus its duration. */ durationFrames?: number }
  /** `look`: the line's own over its track's, absent when neither has one (drawn as captions always were). */
  | { text: string; style: string; look?: CaptionLook; /** With a look that shows which word is said (caption-words.ts). */ words?: SaidWord[] }
  /** A blur item: what is beneath `region` (project pixels) is blurred or pixelated by `strength` pixels. */
  | { region: BlurRegion; effect: 'blur' | 'pixelate'; strength: number }
  /** An adjustment clip: its picture is everything beneath it, whole. */
  | { beneath: true }

export type Layer = {
  kind: 'video' | 'audio' | 'caption' | 'blur' | 'adjustment'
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
  /** One side of a transition (video layers, cuts.ts): drawn on its own frame-sized picture and mixed with the other. */
  cut?: LayerCut
  /** The frames there are of the footage (`to` exclusive), on a layer that asks for others: the nearest one stands still. */
  hold?: { from: number; to: number }
  /** Fades, and on an audio layer a transition's crossfade (cuts.ts): on top of its opacity or its volume. */
  ramps?: Ramp[]
  /** A clip's tone: its bands and voice tools that change something (sound layers only). The sound is then read from
   *  the file made with it (ovs-render tone.rs), as a clip with speed is. */
  tone?: Tone
  /** The ducked tracks it passes on its way out (sound layers only; absent when none is). */
  ducks?: DuckRef[]
  /** A clip's chroma key (video layers only). */
  chroma?: Chroma
  /** A steadied clip (layers of a video file only): worked out on its own picture, before its effects and transform. */
  steady?: Steady
  /** Drawn masks (video and adjustment layers): what of the layer is kept, before its transform. */
  shapes?: Shape[]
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
    case 'adjustment':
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
  if (item.type === 'clip') return hasKeyedNumber(item.transform) || isKeyed(item.volumeDb) || item.color !== undefined || (item.effects ?? []).some((e) => e.on) || item.steady !== undefined || shapesKeyed(item.shapes)
  if (item.type === 'scene') return hasKeyedNumber(item.transform) || shapesKeyed(item.shapes)
  if (item.type === 'adjustment') return item.color !== undefined || (item.effects ?? []).some((e) => e.on)
  return false
}
const shapesKeyed = (ss: readonly Shape[] | undefined): boolean => (ss ?? []).some(({ points: _, ...s }) => hasKeyedNumber(s))

/** A transition's side as its layer carries it. Its `id` tells the pairs of one frame apart: where the sequence is
 *  nested, and the item before the cut (a Subject on top copy is a side by itself). */
function layerCut(cut: Cut, side: 'from' | 'to', shift: number, prefix: number[], itemId: string): LayerCut {
  const { kind, settings } = cut.transition
  const own = itemId === cut.from.id || itemId === cut.to.id
  return { id: [...prefix, own ? cut.from.id : itemId].join('/'), side, kind, start: cut.start + shift, end: cut.end + shift, ...(settings ? { settings } : {}) }
}

/** What a layer of `len` frames that starts `at` frames after its item does carries besides the item's own. */
function spanExtra(project: Project, item: ClipItem | SceneItem, span: Span, at: number, len: number): Pick<Layer, 'cut' | 'hold' | 'ramps'> {
  const range = footage(project, item, span.only)
  const ends = [footageFrame(item, at), footageFrame(item, at + Math.max(len, 1) - 1)]
  const past = range !== null && ends.some((f) => f < range.from || f >= range.to)
  return { ...(span.cut ? { cut: span.cut } : {}), ...(past ? { hold: range } : {}), ...(span.ramps.length > 0 ? { ramps: span.ramps } : {}) }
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

/** A stretch of an item (frames of its sequence) that is drawn or heard by itself: cuts.ts. */
type Span = { start: number; end: number; only: 'picture' | 'sound'; cut?: LayerCut; ramps: Ramp[] }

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
    const edges = sequenceEdges(seq)
    seq.tracks.forEach((track, ti) => {
      if (track.muted) return
      const on = heard && trackHeard(seq.tracks, track)
      const steps = [...mixStep(track.volumeDb, track.pan), ...mixStep(seq.masterDb), ...outer]
      const ducks = [...(track.duck ? [{ sequence: seqId, track: track.id, shift }] : []), ...outerDucks]
      const mix = { ...(steps.length > 0 ? { mix: steps } : {}), ...(ducks.length > 0 ? { ducks } : {}) }
      const emit = (item: Item, ii: number, span?: Span): void => {
        const len = item.type === 'clip' ? clipLength(item) : item.type === 'sequence' ? item.out - item.in : item.duration
        const s = item.start + shift
        const lo = Math.max(span ? span.start + shift : s, win.lo)
        const hi = Math.min(span ? span.end + shift : s + len, win.hi)
        if (hi <= lo) return
        const cut = lo - s
        const key = [...prefix, ti, ii]
        const base = { start: lo, end: hi, itemId: item.id }
        const extra = span && (item.type === 'clip' || item.type === 'scene') ? spanExtra(project, item, span, cut, hi - lo) : {}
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
            const keyed = speed ? { speed } : itemUsesKeys(item) || (extra.cut && !isCutKind(extra.cut.kind)) ? { keyFrom: itemKeyFrame(item, cut) } : {}
            const effects = (item.effects ?? []).filter((e) => e.on)
            const presets = effects.filter((e): e is PresetEffect => !isPageEffect(e))
            const drawn = extra.cut ? cutPage(extra.cut) : null
            const pages = [...effects.filter(isPageEffect), ...(drawn ? [drawn] : [])]
            const look = { ...(item.color ? { color: item.color } : {}), ...(presets.length > 0 ? { effects: presets } : {}), ...(pages.length > 0 ? { pages } : {}), ...(item.chroma ? { chroma: item.chroma } : {}), ...(item.steady && asset.kind === 'video' ? { steady: item.steady } : {}), ...(item.shapes ? { shapes: item.shapes } : {}) }
            if (track.kind === 'audio' || asset.kind === 'audio') {
              if (sound && span?.only !== 'picture') out.push({ layer: { ...base, kind: 'audio', source, transform: item.transform, volumeDb: item.volumeDb, ...keyed, ...extra, ...heardAs }, key })
            } else {
              if (span?.only !== 'sound') out.push({ layer: { ...base, kind: 'video', source, transform: item.transform, volumeDb: item.volumeDb, ...(mask ? { mask } : {}), ...keyed, ...look, ...extra }, key })
              if (sound && span?.only !== 'picture' && asset.kind === 'video' && asset.hasAudio) {
                out.push({ layer: { ...base, kind: 'audio', source, transform: item.transform, volumeDb: item.volumeDb, ...keyed, ...extra, ...heardAs }, key })
              }
            }
            break
          }
          case 'scene':
            out.push({
              // From its in point; the scene is that much longer than the item (its durationInFrames).
              layer: { ...base, kind: 'video', source: { scene: item.src, props: item.props, inSec: ((item.in ?? 0) + cut) / fps, durationFrames: (item.in ?? 0) + item.duration }, transform: item.transform, volumeDb: 0, ...(itemUsesKeys(item) ? { keyFrom: itemKeyFrame(item, cut) } : {}), ...(item.shapes ? { shapes: item.shapes } : {}), ...extra },
              key,
            })
            break
          case 'caption': {
            const look = lookOf(track, item)
            const words = saidWords(look, item.words, s)
            out.push({ layer: { ...base, kind: 'caption', source: { text: item.text, style: item.style, ...(look ? { look } : {}), ...(words ? { words } : {}) }, transform: IDENTITY, volumeDb: 0 }, key })
            break
          }
          case 'blur':
            out.push({ layer: { ...base, kind: 'blur', source: { region: item.region, effect: item.kind, strength: item.strength }, transform: IDENTITY, volumeDb: 0 }, key })
            break
          case 'adjustment': {
            // One that changes nothing is no layer at all.
            const effects = (item.effects ?? []).filter((e) => e.on)
            if (!itemUsesKeys(item)) break
            out.push({ layer: { ...base, kind: 'adjustment', source: { beneath: true }, transform: IDENTITY, volumeDb: 0, keyFrom: itemKeyFrame(item, cut), ...(item.color ? { color: item.color } : {}), ...(effects.length > 0 ? { effects } : {}), ...(item.shapes ? { shapes: item.shapes } : {}) }, key })
            break
          }
          case 'sequence':
            walk(item.sequence, shift + item.start - item.in, { lo, hi }, depth + 1, [...stack, seqId], key, on, steps, ducks)
            break
        }
      }
      track.items.forEach((item, ii) => {
        const e = edges.get(item.id)
        if (!e || (item.type !== 'clip' && item.type !== 'scene')) return emit(item, ii)
        const placed = (r: Ramp): Ramp => ({ ...r, start: r.start + shift, end: r.end + shift })
        const fades = pictureRamps(item, e).map(placed)
        for (const p of pictureParts(item, e)) {
          const cut = p.cut && p.side ? layerCut(p.cut, p.side, shift, prefix, item.id) : undefined
          const ramps = fades.filter((r) => r.start < p.end + shift && r.end > p.start + shift)
          // A scene has no effect pages: over a clip that a transition page draws it comes in as a dissolve.
          if (cut && cut.side === 'to' && item.type === 'scene' && !isCutKind(cut.kind)) ramps.push({ start: cut.start, end: cut.end, dir: 'in' })
          emit(item, ii, { start: p.start, end: p.end, only: 'picture', ...(cut ? { cut } : {}), ramps })
        }
        if (item.type === 'clip') {
          const p = soundPart(project, item, e)
          emit(item, ii, { start: p.start, end: p.end, only: 'sound', ramps: p.ramps.map(placed) })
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
