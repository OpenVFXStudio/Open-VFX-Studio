// Transitions and fades (stage 3 of the pro editor): which cuts play one, where its window lies, what each of its two
// pictures looks like at a frame and how loud each sound is. Pure; the Rust `cuts.rs` (ovs-project) repeats it operation
// for operation and both are pinned by conformance/keys/cuts.json and the resolve cases.
//
// A transition is stored on the item before the cut (`transition`, schema.ts) and names the item after it. It plays
// while that item starts exactly where this one ends, on the same track; otherwise it waits. During its window
// both items are drawn, each as a side: the first runs on past its end, the second starts before its beginning. Where
// their footage has no more frames the nearest one stands still.
import { easeAt } from './keys.js'
import { TRANSITION_KINDS, itemEnd, type ClipItem, type Item, type PageEffect, type Project, type SceneItem, type Sequence, type Track, type Transition, type TransitionKind } from './schema.js'
import { clipLength, clipSpeedMap, isReverse, keyTime, shownFrame, type SpeedMap } from './timemap.js'

export type CutItem = ClipItem | SceneItem

/** One setting of a transition OVS draws itself: the shape of an effect page's settings (effect-header.ts). */
export type CutSetting =
  | { name: string; kind: 'number'; min: number; max: number; default: number; step?: number }
  | { name: string; kind: 'color'; default: string }
  | { name: string; kind: 'choice'; options: string[]; default: string }

const FOUR = ['left', 'right', 'up', 'down']
const EIGHT = [...FOUR, 'up-left', 'up-right', 'down-left', 'down-right']

/** How long the shutter stays open for a transition's own movement, in hundredths of a frame: 50 is a film camera's. */
const MOTION_BLUR: CutSetting = { name: 'motionBlur', kind: 'number', min: 0, max: 100, default: 0, step: 1 }

/** The settings of each kind. A direction is the way the pictures (push, whip) or the edge (wipe) move. */
export const CUT_SETTINGS: Record<TransitionKind, CutSetting[]> = {
  dissolve: [],
  dip: [{ name: 'color', kind: 'color', default: '#000000' }],
  push: [{ name: 'direction', kind: 'choice', options: FOUR, default: 'left' }, MOTION_BLUR],
  wipe: [
    { name: 'direction', kind: 'choice', options: EIGHT, default: 'right' },
    { name: 'softness', kind: 'number', min: 0, max: 100, default: 0, step: 1 },
    MOTION_BLUR,
  ],
  zoom: [{ name: 'amount', kind: 'number', min: 10, max: 300, default: 80, step: 1 }, MOTION_BLUR],
  whip: [
    { name: 'direction', kind: 'choice', options: FOUR, default: 'left' },
    { name: 'blur', kind: 'number', min: 0, max: 100, default: 60, step: 1 },
    MOTION_BLUR,
  ],
}

export function isCutKind(kind: string): kind is TransitionKind {
  return (TRANSITION_KINDS as readonly string[]).includes(kind)
}

export type CutSettings = Record<string, number | string | boolean>

/** Why a kind cannot take these settings, or null. A page's own settings are checked against its header by the core. */
export function cutSettingsIssue(kind: string, settings: CutSettings): string | null {
  if (!isCutKind(kind)) return null
  const specs = CUT_SETTINGS[kind]
  for (const [name, v] of Object.entries(settings)) {
    const spec = specs.find((s) => s.name === name)
    if (!spec) return `${kind} has no setting ${name}${specs.length > 0 ? ` (it has ${specs.map((s) => s.name).join(', ')})` : ' (it has none)'}`
    if (spec.kind === 'number' && !(typeof v === 'number' && v >= spec.min && v <= spec.max)) return `${name} must be a number from ${spec.min} to ${spec.max}`
    if (spec.kind === 'color' && !(typeof v === 'string' && /^#[0-9a-fA-F]{6}$/.test(v))) return `${name} must be a colour like #000000`
    if (spec.kind === 'choice' && !(typeof v === 'string' && spec.options.includes(v))) return `${name} must be one of ${spec.options.join(', ')}`
  }
  return null
}

function numberOf(kind: TransitionKind, settings: CutSettings | undefined, name: string): number {
  const spec = CUT_SETTINGS[kind].find((s) => s.name === name)
  const v = settings?.[name]
  if (spec?.kind !== 'number') return 0
  return typeof v === 'number' ? Math.min(spec.max, Math.max(spec.min, v)) : spec.default
}

function textOf(kind: TransitionKind, settings: CutSettings | undefined, name: string): string {
  const spec = CUT_SETTINGS[kind].find((s) => s.name === name)
  const v = settings?.[name]
  if (spec === undefined || spec.kind === 'number') return ''
  if (typeof v !== 'string') return spec.default
  if (spec.kind === 'choice') return spec.options.includes(v) ? v : spec.default
  return /^#[0-9a-fA-F]{6}$/.test(v) ? v : spec.default
}

// ---------------------------------------------------------------------------------------------------------------
// which cuts play

/** A transition that plays: its window `[start, end)` and the cut `at`, in frames of the sequence. */
export type Cut = { from: CutItem; to: CutItem; track: Track; at: number; start: number; end: number; transition: Transition }

/** What an item's two ends do. `into`: the transition it comes in with; `out`: the one it leaves with. `soundIn` and
 *  `soundOut`: fades of its sound alone. */
export type Edges = { into?: Cut; out?: Cut; fadeIn?: number; fadeOut?: number; soundIn?: number; soundOut?: number }

/** Clips and scenes on a video track, clips on an audio track. */
export function canCut(track: Pick<Track, 'kind'>, item: Item): item is CutItem {
  return (item.type === 'clip' && track.kind !== 'caption') || (item.type === 'scene' && track.kind === 'video')
}

/** The item the transition of `track.items[i]` leads to, when it plays. */
function partner(track: Track, i: number): CutItem | null {
  const item = track.items[i]
  const next = track.items[i + 1]
  if (!item || !next || !canCut(track, item) || !canCut(track, next)) return null
  return item.transition !== undefined && item.transition.to === next.id && next.start === itemEnd(item) ? next : null
}

/** How many frames of a transition `length` long lie before the cut. */
export function framesBefore(length: number, align: Transition['align']): number {
  return align === 'start' ? 0 : align === 'end' ? length : Math.floor(length / 2)
}

/** What a transition may take of an item `len` long whose other end has one that wants `other` frames. */
const room = (len: number, other: number): number => Math.max(Math.floor(len / 2), len - other)

/** The transitions of a track that play, by the id of the item before the cut. A clip too short for its transitions
 *  shortens them: with one at each end neither takes more than half of it, unless the other leaves more. */
export function trackCuts(track: Track): Map<string, Cut> {
  const out = new Map<string, Cut>()
  if (!track.items.some((it) => (it.type === 'clip' || it.type === 'scene') && it.transition !== undefined)) return out
  const wants = track.items.map((it, i) => {
    const to = partner(track, i)
    const t = to ? (it as CutItem).transition! : null
    if (!t) return null
    const before = framesBefore(t.length, t.align)
    return { to: to!, t, before, after: t.length - before }
  })
  wants.forEach((w, i) => {
    if (!w) return
    const from = track.items[i] as CutItem
    const at = itemEnd(from)
    const before = Math.min(w.before, room(at - from.start, wants[i - 1]?.after ?? 0))
    const after = Math.min(w.after, room(itemEnd(w.to) - w.to.start, wants[i + 1]?.before ?? 0))
    if (before + after > 0) out.set(from.id, { from, to: w.to, track, at, start: at - before, end: at + after, transition: w.t })
  })
  return out
}

/** Every transition of the sequence that plays, by the id of the item before the cut. */
export function sequenceCuts(seq: Sequence): Map<string, Cut> {
  const out = new Map<string, Cut>()
  for (const t of seq.tracks) for (const [id, cut] of trackCuts(t)) out.set(id, cut)
  return out
}

/** What every item with a transition or a fade does at its ends, by its id. A fade waits while a transition plays at its
 *  end. A Subject on top copy (`linkedTo`) with nothing of its own at an end does there what its original does. */
export function sequenceEdges(seq: Sequence): Map<string, Edges> {
  const out = new Map<string, Edges>()
  const cuts = sequenceCuts(seq)
  const edge = (id: string): Edges => {
    let e = out.get(id)
    if (!e) out.set(id, (e = {}))
    return e
  }
  for (const cut of cuts.values()) {
    edge(cut.from.id).out = cut
    edge(cut.to.id).into = cut
  }
  const copies: ClipItem[] = []
  for (const t of seq.tracks) {
    for (const it of t.items) {
      if (!canCut(t, it)) continue
      const len = itemEnd(it) - it.start
      if (it.fadeIn !== undefined && !out.get(it.id)?.into) edge(it.id).fadeIn = Math.min(it.fadeIn, len)
      if (it.fadeOut !== undefined && !out.get(it.id)?.out) edge(it.id).fadeOut = Math.min(it.fadeOut, len)
      if (it.type === 'clip' && it.soundFadeIn !== undefined) edge(it.id).soundIn = Math.min(it.soundFadeIn, len)
      if (it.type === 'clip' && it.soundFadeOut !== undefined) edge(it.id).soundOut = Math.min(it.soundFadeOut, len)
      if (it.type === 'clip' && it.linkedTo !== undefined && it.linkedTo !== it.id) copies.push(it)
    }
  }
  if (copies.length === 0 || out.size === 0) return out
  const originals = new Map<string, Item>()
  for (const t of seq.tracks) for (const it of t.items) originals.set(it.id, it)
  const own = new Map([...out].map(([id, e]) => [id, { ...e }]))
  for (const copy of copies) {
    const orig = originals.get(copy.linkedTo!)
    const theirs = own.get(copy.linkedTo!)
    if (!orig || !theirs) continue
    const mine = own.get(copy.id)
    if (copy.start === orig.start && !mine?.into && mine?.fadeIn === undefined) {
      if (theirs.into) edge(copy.id).into = theirs.into
      else if (theirs.fadeIn !== undefined) edge(copy.id).fadeIn = theirs.fadeIn
    }
    if (itemEnd(copy) === itemEnd(orig) && !mine?.out && mine?.fadeOut === undefined) {
      if (theirs.out) edge(copy.id).out = theirs.out
      else if (theirs.fadeOut !== undefined) edge(copy.id).fadeOut = theirs.fadeOut
    }
  }
  return out
}

// ---------------------------------------------------------------------------------------------------------------
// footage past the edges

/** The frames an item can show: source frames of a clip (those its mask covers), scene frames of a scene. null: no end
 *  (a still picture). */
export function footage(project: Pick<Project, 'assets' | 'fps'>, item: CutItem, what: 'picture' | 'sound' = 'picture'): { from: number; to: number } | null {
  if (item.type === 'scene') return { from: 0, to: (item.in ?? 0) + item.duration }
  const asset = project.assets[item.asset]
  if (!asset || asset.kind === 'image') return null
  let from = 0
  let to = Math.max(asset.durationFrames, item.out)
  const mask = what === 'picture' && item.mask ? project.assets[item.mask.asset] : undefined
  if (mask?.maskFromSec !== undefined && mask.maskToSec !== undefined) {
    from = Math.min(item.in, Math.max(from, Math.floor(mask.maskFromSec * project.fps + 0.5)))
    to = Math.max(item.out, Math.min(to, Math.floor(mask.maskToSec * project.fps + 0.5)))
  }
  return { from, to }
}

/** The frame of its footage an item shows `t` frames after its start (before it: negative), were there no end to it. */
export function footageFrame(item: CutItem, t: number): number {
  if (item.type === 'scene') return (item.in ?? 0) + t
  const map = clipSpeedMap(item)
  return map ? shownFrame(isReverse(map.speed), keyTime(map, t)) : item.in + t
}

/** How many of the `want` frames before an item's start, or after its end, its footage has. */
export function spare(project: Pick<Project, 'assets' | 'fps'>, item: CutItem, end: 'start' | 'end', want: number, what: 'picture' | 'sound' = 'picture'): number {
  const range = footage(project, item, what)
  if (!range) return want
  const len = item.type === 'clip' ? clipLength(item) : item.duration
  const has = (n: number): boolean => {
    const f = footageFrame(item, end === 'start' ? -n : len - 1 + n)
    return f >= range.from && f < range.to
  }
  let lo = 0
  let hi = want
  while (lo < hi) {
    const mid = hi - Math.floor((hi - lo) / 2)
    if (has(mid)) lo = mid
    else hi = mid - 1
  }
  return lo
}

/** The frames of a transition for which each picture stands still, for want of footage past its edge. */
export function heldFrames(project: Pick<Project, 'assets' | 'fps'>, cut: Cut): { from: number; to: number } {
  const after = cut.end - cut.at
  const before = cut.at - cut.start
  return { from: after - spare(project, cut.from, 'end', after), to: before - spare(project, cut.to, 'start', before) }
}

/** The source frames `[from, to)` a clip shows in all, those a transition shows past its edges among them: what the media
 *  made ahead of it (a reversed file) must hold. */
export function pictureReach(project: Pick<Project, 'assets' | 'fps'>, item: ClipItem, e: Edges | undefined): { from: number; to: number } {
  const parts = e ? pictureParts(item, e) : []
  if (parts.length === 0) return { from: item.in, to: item.out }
  return reach(project, item, parts[0]!.start, parts[parts.length - 1]!.end, 'picture')
}

/** A clip as its sound is made (through its time map, with its tone): its map (null without speed), length and source
 *  frames, with what transitions play past its edges. */
export function soundReach(project: Pick<Project, 'assets' | 'fps'>, item: ClipItem, e: Edges | undefined): { map: SpeedMap | null; length: number; from: number; to: number } {
  const map = clipSpeedMap(item) ?? null
  if (!e) return { map, length: clipLength(item), from: item.in, to: item.out }
  const { start, end } = soundPart(project, item, e)
  const [length, before] = [end - start, item.start - start]
  if (!map) return { map, length, from: item.in - before, to: item.in - before + length }
  return { map: { ...map, cut: map.cut - before }, length, ...reach(project, item, start, end, 'sound') }
}

function reach(project: Pick<Project, 'assets' | 'fps'>, item: ClipItem, start: number, end: number, what: 'picture' | 'sound'): { from: number; to: number } {
  const range = footage(project, item, what)
  let { in: from, out: to } = item
  const at = (frame: number): number => footageFrame(item, frame - item.start)
  let last = at(end - 1)
  // Sound plays on to where the next frame starts.
  if (what === 'sound') last = at(end) > last ? at(end) - 1 : at(end) + 1
  for (const asked of range ? [at(start), last] : []) {
    const f = Math.min(range!.to - 1, Math.max(range!.from, asked))
    from = Math.min(from, f)
    to = Math.max(to, f + 1)
  }
  return { from, to }
}

// ---------------------------------------------------------------------------------------------------------------
// what a layer carries (resolve.ts)

/** A layer that is one side of a transition: drawn alone on a picture the size of the frame, and mixed with the other side
 *  (the same `id`) as `cutLook` says. The window is in frames of the root timeline. */
export type LayerCut = { id: string; side: 'from' | 'to'; kind: string; start: number; end: number; settings?: CutSettings }

/** A layer's picture or sound coming in or going out over `[start, end)` (frames of the root timeline). `cross`: the
 *  sound of a transition, which keeps two sounds together about as loud as one. */
export type Ramp = { start: number; end: number; dir: 'in' | 'out'; cross?: true }

/** One stretch of an item's picture: before, in or after its transitions. */
export type PicturePart = { start: number; end: number; cut?: Cut; side?: 'from' | 'to' }

export function pictureParts(item: CutItem, e: Edges): PicturePart[] {
  const from = e.into ? e.into.end : item.start
  const to = e.out ? e.out.start : itemEnd(item)
  return [
    ...(e.into ? [{ start: e.into.start, end: from, cut: e.into, side: 'to' as const }] : []),
    ...(to > from ? [{ start: from, end: to }] : []),
    ...(e.out ? [{ start: to, end: e.out.end, cut: e.out, side: 'from' as const }] : []),
  ]
}

/** The frames of a clip its picture is on screen, counted from its start (`to` not included), those of its transitions
 *  among them. The Rust `picture_span`. */
export function pictureSpan(item: CutItem, e: Edges | undefined): { from: number; to: number } {
  const parts = e ? pictureParts(item, e) : []
  const own = { from: 0, to: itemEnd(item) - item.start }
  if (parts.length === 0) return own
  return { from: Math.min(own.from, parts[0]!.start - item.start), to: Math.max(own.to, parts[parts.length - 1]!.end - item.start) }
}

/** The picture's fades, in frames of the sequence. */
export function pictureRamps(item: CutItem, e: Edges): Ramp[] {
  const end = itemEnd(item)
  return [
    ...(e.fadeIn !== undefined ? [{ start: item.start, end: item.start + e.fadeIn, dir: 'in' as const }] : []),
    ...(e.fadeOut !== undefined ? [{ start: end - e.fadeOut, end, dir: 'out' as const }] : []),
  ]
}

/** Where an item's sound runs and how it comes and goes, in frames of the sequence: past the cut for as long as its
 *  footage has sound, and its part of the crossfade ends there. */
export function soundPart(project: Pick<Project, 'assets' | 'fps'>, item: ClipItem, e: Edges): { start: number; end: number; ramps: Ramp[] } {
  let start = item.start
  let end = itemEnd(item)
  const ramps: Ramp[] = []
  if (e.into && e.into.transition.sound !== false) {
    start -= spare(project, item, 'start', e.into.at - e.into.start, 'sound')
    if (e.into.end > start) ramps.push({ start, end: e.into.end, dir: 'in', cross: true })
  } else {
    // Its own fade, with the picture, goes before one of the sound alone.
    const fade = e.fadeIn ?? e.soundIn
    if (fade !== undefined) ramps.push({ start, end: start + fade, dir: 'in' })
  }
  if (e.out && e.out.transition.sound !== false) {
    end += spare(project, item, 'end', e.out.end - e.out.at, 'sound')
    if (end > e.out.start) ramps.push({ start: e.out.start, end, dir: 'out', cross: true })
  } else {
    const fade = e.fadeOut ?? e.soundOut
    if (fade !== undefined) ramps.push({ start: end - fade, end, dir: 'out' })
  }
  return { start, end, ramps }
}

/** A picture's share of its opacity at `frame`: nothing on the first frame of a fade in and on the last of a fade out. */
export function rampOpacity(ramps: readonly Ramp[] | undefined, frame: number): number {
  let v = 1
  for (const r of ramps ?? []) v = v * unit((r.dir === 'in' ? frame - r.start : r.end - 1 - frame) / (r.end - r.start))
  return v
}

/** A sound's gain at `frame` (fractional): a straight line for a fade, a bowed one for a crossfade. */
export function rampGain(ramps: readonly Ramp[] | undefined, frame: number): number {
  let v = 1
  for (const r of ramps ?? []) {
    const p = unit((r.dir === 'in' ? frame - r.start : r.end - frame) / (r.end - r.start))
    v = v * (r.cross ? 1 - (1 - p) * (1 - p) : p)
  }
  return v
}

const unit = (v: number): number => (v < 0 ? 0 : v > 1 ? 1 : v)

// ---------------------------------------------------------------------------------------------------------------
// how the two pictures are put together

export type CutLook =
  /** The second picture laid over the first: a transition page drew both, and their transparency says what shows. */
  | { how: 'over' }
  /** The second picture over the first with weight `mix`, each scaled about the middle of the frame, then `wash` over both.
   *  `trail`: while the shutter is open each grows from its scale to that times this; it is the mean of the sizes
   *  between (`trailSteps`). */
  | { how: 'mix'; mix: number; from: number; to: number; wash?: { color: string; amount: number }; trail?: { from: number; to: number } }
  /** The two pictures side by side, the second one following the first in `direction`, moved on by `shift` of a frame;
   *  `blur`: a Gaussian blur along the way, its sigma as a share of the frame. */
  | { how: 'strip'; direction: string; shift: number; blur: number }
  /** The second picture uncovered over the first. With `d` running 0 to 1 across the frame in `direction` (to a corner:
   *  the mean of both ways), it has weight `(edge - d) / soft` held to 0..1, or with `soft` 0 all of it where `d < edge`. */
  | { how: 'wipe'; direction: string; edge: number; soft: number }

/** The widest whip blur, a share of the frame: three sigmas of it never reach past the two pictures. */
const WHIP_BLUR = 0.08

/** The blur of a strip whose way goes `at` while the shutter is open: a Gaussian as wide as the mean of all its
 *  positions is (a box of the way it goes: its length by the root of 12), together with a blur of its `own`. */
function wayBlur(at: (p: number) => number, p: number, open: number, own: number): number {
  const way = at(p + open) - at(p - open)
  // Three sigmas never reach past the two pictures.
  return Math.min(Math.sqrt(own * own + (way * way) / 12), Math.min(at(p), 1 - at(p)) / 3)
}

/** How the mean of a picture's sizes from 1 to `trail` is made: it is laid half over itself scaled by the first, what
 *  that makes half over itself scaled by the second, and so on: 16 sizes in four steps. */
export function trailSteps(trail: number): number[] {
  return [1, 2, 4, 8].map((n) => trail ** (n / 15))
}

/** How far a transition has come on `frame` of its window `[start, end)`: the middle of the frame, never 0 or 1. */
export function cutProgress(cut: Pick<LayerCut, 'start' | 'end'>, frame: number): number {
  return unit((frame - cut.start + 0.5) / (cut.end - cut.start))
}

/** How far a transition comes within one frame. */
export function cutStep(cut: Pick<LayerCut, 'start' | 'end'>): number {
  return 1 / (cut.end - cut.start)
}

/** How the two pictures of a transition OVS draws itself are put together at `p` of 0..1. Only + - * / and
 *  square roots, so both languages get the same doubles. A page's path has drawn its two pictures itself (`cutPage`).
 *  `frame`: how far it comes within one frame, for its motion blur; without it there is none. */
export function cutLook(kind: string, settings: CutSettings | undefined, p: number, frame = 0): CutLook {
  // The movement goes on while the shutter is open: from `p - open` to `p + open`.
  const open = isCutKind(kind) ? (numberOf(kind, settings, 'motionBlur') / 200) * frame : 0
  switch (kind) {
    case 'dip': {
      const amount = p < 0.5 ? 2 * p : 2 - 2 * p
      return { how: 'mix', mix: p < 0.5 ? 0 : 1, from: 1, to: 1, wash: { color: textOf(kind, settings, 'color'), amount } }
    }
    case 'push': {
      const at = (q: number): number => q * q * (3 - 2 * q)
      return { how: 'strip', direction: textOf(kind, settings, 'direction'), shift: at(p), blur: open > 0 ? wayBlur(at, p, open, 0) : 0 }
    }
    case 'wipe': {
      const soft = numberOf(kind, settings, 'softness') / 100
      // The mean of an edge on its way is a soft one; with a soft edge of its own the two spreads add up.
      const way = 2 * open * (1 + soft)
      const wide = open > 0 ? Math.sqrt(soft * soft + way * way) : soft
      return { how: 'wipe', direction: textOf(kind, settings, 'direction'), edge: p * (1 + soft) + (wide - soft) / 2, soft: wide }
    }
    case 'zoom': {
      const k = numberOf(kind, settings, 'amount') / 100
      const m = unit((p - 0.3) / 0.4)
      const mix = m * m * (3 - 2 * m)
      const at = (q: number): number => 1 + k * q * q
      if (open <= 0) return { how: 'mix', mix, from: at(p), to: at(1 - p) }
      // Each from its smaller scale: a picture drawn at that covers whatever the larger ones show.
      const [from, to] = [at(p - open), at(1 - p - open)]
      return { how: 'mix', mix, from, to, trail: { from: at(p + open) / from, to: at(1 - p + open) / to } }
    }
    case 'whip': {
      const shift = easeAt('inOut', p)
      const own = (numberOf(kind, settings, 'blur') / 100) * WHIP_BLUR * 4 * shift * (1 - shift)
      return { how: 'strip', direction: textOf(kind, settings, 'direction'), shift, blur: open > 0 ? wayBlur((q) => easeAt('inOut', q), p, open, own) : own }
    }
    case 'dissolve':
      return { how: 'mix', mix: p, from: 1, to: 1 }
    default:
      return { how: 'over' }
  }
}

/** The transition page as the last effect page of each clip's chain while the transition plays: an ordinary effect page
 *  that has a number setting `progress` and a choice `side`, which OVS sets (`cutPageProps`). */
export function cutPage(cut: Pick<LayerCut, 'kind' | 'settings'>): PageEffect | null {
  return isCutKind(cut.kind) ? null : { id: 'transition', effect: cut.kind as PageEffect['effect'], on: true, settings: { ...cut.settings } }
}

/** What a transition page is told on `frame`: how far the transition has come, and which of the two pictures it has. */
export function cutPageProps(cut: LayerCut, frame: number): { progress: number; side: 'from' | 'to' } {
  return { progress: cutProgress(cut, frame), side: cut.side }
}

/** How much larger a side's picture is drawn at `frame` (a zoom). */
export function cutScale(cut: LayerCut, frame: number): number {
  if (cut.kind !== 'zoom') return 1
  const look = cutLook(cut.kind, cut.settings, cutProgress(cut, frame), cutStep(cut))
  return look.how === 'mix' ? look[cut.side] : 1
}
