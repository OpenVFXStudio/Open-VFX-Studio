// Exchange a clip's file: the clip keeps its place, length, look, keys, volume and edges; what belonged to the old
// picture (a found mask and its cut-out, steadying, removed noise) goes. A plan of ops; the Rust twin is replace.rs, both
// pinned by conformance/plan/plan-cases.json. Spec: Open-VFX-Studio-dev specs/2026-12-23-replace-clip-design.md.
import { isKeyed, type Keyed } from './keys.js'
import type { Op } from './ops.js'
import { withLinked, type Stop } from './plan.js'
import type { Asset, ClipItem, Sequence, Track } from './schema.js'
import { keysMoved } from './settings.js'
import { clipLength, isReverse, shownRange, SPEED_MIN, type SpeedMap } from './timemap.js'

/** What is taken off since it belonged to the old picture or sound. */
export const TAKEN = ['mask', 'cutout', 'steady', 'noise'] as const
export type Taken = (typeof TAKEN)[number]

/** Two files are versions of one shot when their lengths are this near (frames). */
export const SAME_LENGTH = 2

export interface Replaced {
  ops: Op[]
  stopped?: Stop
  /** Nothing is done: the file cannot be shown there (no picture on a picture clip, no sound on a sound clip). */
  unfit?: true
  /** Nothing is done: the file has `have` frames of the `need` the clip shows. `slow`: it can be slowed down to fit. */
  short?: { need: number; have: number; slow: boolean }
  /** The frame of the new file the clip starts at. */
  from: number
  taken: Taken[]
  /** A drawn mask kept a path made on the old picture. */
  paths: boolean
  /** Linked clips that stayed as they are. */
  stayed: string[]
}

/** What a clip can show of a file: a picture on a video track (unless it was a sound there), else sound. */
export function fitsClip(track: Track['kind'], file: Pick<Asset, 'kind' | 'hasAudio'>, old: Pick<Asset, 'kind'> | undefined): boolean {
  if (track === 'video' && old?.kind !== 'audio') return file.kind !== 'audio'
  return file.kind === 'audio' || (file.kind === 'video' && file.hasAudio)
}

const scaled = (k: Keyed, by: number): Keyed => (isKeyed(k) ? { keys: k.keys.map((x) => ({ ...x, v: x.v * by, ...(x.in ? { in: { ...x.in, v: x.in.v * by } } : {}), ...(x.out ? { out: { ...x.out, v: x.out.v * by } } : {}) })) } : k * by)
const least = (k: Keyed): number => (isKeyed(k) ? Math.min(...k.keys.map((x) => Math.abs(x.v))) : Math.abs(k))
/** Down to four places: the slowed file never runs out before the clip does. */
const share = (have: number, need: number): number => Math.floor((have / need) * 10000) / 10000

/** The clip with `file` in it from frame `from`, `by` as fast as it was. Shorter only when the file ends first. */
function shown(c: ClipItem, file: Asset, from: number, by: number): ClipItem {
  const { speed, speedFrom: _from, speedCut, duration: _duration, ...plain } = c
  const len = clipLength(c)
  if (file.kind === 'image') return { ...plain, asset: file.id, in: 0, out: len }
  const total = file.durationFrames
  if (speed === undefined && by === 1) return { ...plain, asset: file.id, in: from, out: Math.min(total, from + len) }
  const cut = speedCut ?? 0
  // The map starts again at the clip's first frame.
  const its: Keyed = speed === undefined ? 1 : isKeyed(speed) && cut !== 0 ? { keys: speed.keys.map((k) => ({ ...k, f: k.f - cut })) } : speed
  const to = by === 1 ? its : scaled(its, by)
  const rev = isReverse(to)
  const have = Math.min(total - from, by === 1 ? c.out - c.in : total - from)
  let map: SpeedMap = { speed: to, from: rev ? from + have : from, cut: 0 }
  const inside = (m: SpeedMap, n: number): boolean => {
    const r = shownRange(m, n)
    return r.in >= 0 && r.out <= total
  }
  let duration = len
  if (!inside(map, len)) {
    // The map begins on a whole frame now: a frame over the file's end is taken from before its start.
    const r = shownRange(map, len)
    const over: SpeedMap = { ...map, from: rev ? map.from - r.in : map.from - (r.out - total) }
    if (over.from >= 0 && over.from <= total && Math.abs(over.from - map.from) <= 1 && inside(over, len)) map = over
    else {
      let lo = 1
      let hi = len
      while (lo < hi) {
        const mid = lo + Math.ceil((hi - lo) / 2)
        if (inside(map, mid)) lo = mid
        else hi = mid - 1
      }
      duration = lo
    }
  }
  const r = shownRange(map, duration)
  // `+ 0`: never a minus zero.
  return { ...plain, asset: file.id, in: r.in + 0, out: r.out, speed: map.speed, speedFrom: map.from, duration }
}

/** Puts `file` in clip `id` and, with `linked`, in the clips linked to it that play the same file. `from`: the frame of the
 *  new file to start at (left out: the same moment in a file as long as the old one, else its beginning). `short`: what
 *  to do when it has too few frames (left out: nothing is done and `short` says so). */
export function replaceClip(seq: Sequence, id: string, file: Asset, o: { assets: (id: string) => Asset | undefined; linked?: boolean; from?: number; short?: 'cut' | 'slow' }): Replaced {
  const out: Replaced = { ops: [], from: 0, taken: [], paths: false, stayed: [] }
  const all = seq.tracks.flatMap((track) => track.items.flatMap((item) => (item.type === 'clip' ? [{ track, item }] : [])))
  const on = all.find((c) => c.item.id === id)
  if (!on) return out
  // On the cut-out in front: the picture it was cut from is meant.
  const lead = all.find((c) => c.item.id === on.item.linkedTo) ?? on
  const old = o.assets(lead.item.asset)
  if (!fitsClip(lead.track.kind, file, old)) return { ...out, unfit: true }
  if (lead.track.locked) return { ...out, stopped: { why: 'locked', track: lead.track.id } }
  const group = o.linked === false ? [] : withLinked(seq, [lead.item.id])
  const partners = all.filter((c) => c.item.id !== lead.item.id && c.item.linkedTo === undefined && c.item.asset === lead.item.asset && group.includes(c.item.id))
  const going = partners.filter((c) => !c.track.locked && fitsClip(c.track.kind, file, old))
  out.stayed = partners.filter((c) => !going.includes(c)).map((c) => c.item.id)

  const c = lead.item
  const still = file.kind === 'image'
  const total = file.durationFrames
  const need = still ? clipLength(c) : c.out - c.in
  // A linked sound that begins before the picture needs that much of the file before it.
  const before = still ? 0 : Math.max(0, ...going.map((p) => c.in - p.item.in))
  const same = old !== undefined && old.kind !== 'image' && Math.abs(old.durationFrames - total) <= SAME_LENGTH
  const wanted = o.from ?? Math.min(same ? c.in : 0, Math.max(0, total - need))
  const start = still ? 0 : Math.min(Math.max(wanted, before), Math.max(0, total - 1))
  out.from = start
  const have = still ? need : Math.min(need, total - start)
  let by = 1
  if (have < need) {
    const k = share(have, need)
    const slow = have > 0 && least(c.speed ?? 1) * k >= SPEED_MIN
    if (have < 1 || o.short === undefined || (o.short === 'slow' && !slow)) return { ...out, short: { need, have, slow } }
    if (o.short === 'slow') by = k
  }

  const taken = new Set<Taken>()
  for (const { track, item } of [lead, ...going]) {
    const its = start + Math.round((item.in - c.in) * by)
    // The file has nothing for it as far from the picture as it is.
    if (!still && (its < 0 || its >= total)) {
      out.stayed.push(item.id)
      continue
    }
    // The cut-out in front was cut from the old picture. Gone first: it follows the clip's edits.
    for (const copy of track.kind === 'video' ? all : []) {
      if (copy.item.linkedTo !== item.id || copy.item.id === item.id) continue
      if (copy.track.locked) return { ...out, ops: [], stopped: { why: 'locked', track: copy.track.id } }
      taken.add('cutout')
      out.ops.push({ op: 'deleteItem', sequence: seq.id, item: copy.item.id } as Op)
    }
    const next = shown(item, file, its, by)
    const patch: Record<string, unknown> = { asset: next.asset, in: next.in, out: next.out }
    let expect = item.version
    if (next.speed !== undefined) Object.assign(patch, { speed: next.speed, speedFrom: next.speedFrom, duration: next.duration, ...(item.speedCut !== undefined ? { speedCut: null } : {}) })
    else if (item.speed !== undefined) {
      // A still has no speed: off first, then the picture.
      out.ops.push({ op: 'setItem', sequence: seq.id, item: item.id, patch: { speed: null }, expect } as Op)
      expect += 1
    }
    Object.assign(patch, keysMoved(item, next))
    if (item.mask) patch.mask = (taken.add('mask'), null)
    if (item.steady) patch.steady = (taken.add('steady'), null)
    if (item.sound?.clean) patch.sound = (taken.add('noise'), { clean: 0, oneVoice: null })
    if (item.shapes?.some((s) => [s.x, s.y, s.w, s.h, s.rotation].some((v) => v !== undefined && isKeyed(v as Keyed)))) out.paths = true
    out.ops.push({ op: 'setItem', sequence: seq.id, item: item.id, patch, expect } as Op)
  }
  out.taken = TAKEN.filter((t) => taken.has(t))
  return out
}
