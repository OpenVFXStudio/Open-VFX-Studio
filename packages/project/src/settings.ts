// Paste settings: what one clip has (place, colour, effects, sound, speed) put on others, as one plan of `setItem` ops
// (spec 2026-12-23-paste-settings-design in Open-VFX-Studio-dev). Pure; the Rust twin is ovs-project settings.rs, both
// pinned by conformance/plan/plan-cases.json.
//
// - A part takes the place of what the clip had: a value the copied clip has none of is taken off.
// - Keys keep their distance from the clip's start on the timeline, whatever speed either clip has.
// - Items on locked tracks are left out (`stopped`), and a Subject-on-top copy whose original is among the clips: it
//   follows by itself. So are the copied clips themselves when others are chosen too.
import { isKeyed, addKeyAt, valueAt, type Key, type Keyed } from './keys.js'
import { roomAfter, type Op } from './ops.js'
import type { Clipboard, Stop } from './plan.js'
import { itemKeyFrame, itemTimelineFrame } from './resolve.js'
import { CURVE_KEYS, WHEEL_KEYS } from './grade.js'
import { PICK_KEYS } from './pick.js'
import { isPageEffect, itemEnd, type Asset, type ClipEffect, type ClipItem, type Item, type PresetEffect, type Sequence, type Shape } from './schema.js'
import { TONE_FIELDS } from './sound.js'
import { withSpeed } from './timemap.js'

/** The parts of a clip's settings, in the order they are shown. */
export const SETTINGS = ['place', 'opacity', 'crop', 'color', 'effects', 'masks', 'sound', 'fades', 'speed'] as const
export type Setting = (typeof SETTINGS)[number]

/** A copied item: `track` is the kind of track it was on, `at` where in it a plain value is read (frames from its
 *  start; absent or outside it: its middle). */
export type SettingsFrom = { item: Item; track: 'video' | 'audio' | 'caption'; at?: number }
export type AssetSound = Pick<Asset, 'kind' | 'hasAudio'>
export type AssetOf = (id: string) => AssetSound | undefined

/** The copied items as sources; `at` is the playhead when they were copied, from the first one's start. */
export function settingsFrom(clip: Clipboard, at?: number): SettingsFrom[] {
  return clip.items.map((i) => ({ item: { ...i.item, id: i.id, version: 1, start: 0 } as Item, track: i.kind, ...(at === undefined ? {} : { at: at - i.at }) }))
}

/** A field with what it is when absent; `keyed` ones may have keys. */
const PLACE = { x: 0, y: 0, scale: 1, rotation: 0, scaleX: 1, scaleY: 1, anchorX: 0, anchorY: 0, flipX: false, flipY: false } as const
const OPACITY = { opacity: 1, blend: 'normal' } as const
const CROP = { cropLeft: 0, cropRight: 0, cropTop: 0, cropBottom: 0 } as const
const TRANSFORMS = { place: PLACE, opacity: OPACITY, crop: CROP } as const
const COLOR_FIELDS = ['exposure', 'contrast', 'saturation', 'temperature', 'vibrance', ...WHEEL_KEYS, ...CURVE_KEYS, 'lut', 'lutStrength', ...PICK_KEYS] as const
const SOUND_FIELDS = ['pan', ...TONE_FIELDS] as const

type Fields = Record<string, unknown>
const isKeys = (v: unknown): v is { keys: Key[] } => typeof v === 'object' && v !== null && !Array.isArray(v) && 'keys' in v

/** Whether the item can have that part at all. */
export function takes(item: Item, track: SettingsFrom['track'], part: Setting, asset: AssetOf): boolean {
  const file = item.type === 'clip' ? asset(item.asset) : undefined
  const clipPicture = item.type === 'clip' && track === 'video' && file !== undefined && file.kind !== 'audio'
  switch (part) {
    case 'place':
    case 'opacity':
    case 'crop':
      return clipPicture || item.type === 'scene'
    case 'color':
    case 'effects':
      return clipPicture || item.type === 'adjustment'
    case 'masks':
      return clipPicture || item.type === 'scene' || item.type === 'adjustment'
    case 'sound':
      return item.type === 'clip' && item.audio !== false && file !== undefined && (file.kind === 'audio' || file.hasAudio)
    case 'fades':
      return item.type === 'clip' || item.type === 'scene'
    case 'speed':
      return file !== undefined && file.kind !== 'image'
  }
}

/** Whether the item has anything of that part: a value that is not the one it starts with. */
function hasPart(item: Item, part: Setting): boolean {
  const it = item as unknown as Fields
  switch (part) {
    case 'place':
    case 'opacity':
    case 'crop': {
      const t = (it.transform ?? {}) as Fields
      return Object.entries(TRANSFORMS[part]).some(([k, plain]) => t[k] !== undefined && t[k] !== plain)
    }
    case 'color':
      return it.color !== undefined
    case 'effects':
      return ((it.effects ?? []) as unknown[]).length > 0
    case 'masks':
      return it.chroma !== undefined || it.shapes !== undefined
    case 'sound': {
      const s = (it.sound ?? {}) as Fields
      return it.volumeDb !== 0 || SOUND_FIELDS.some((k) => s[k])
    }
    case 'fades':
      return it.fadeIn !== undefined || it.fadeOut !== undefined
    case 'speed':
      return it.speed !== undefined
  }
}

/** The copied item each part comes from: the first that has something of it. A part none has is not in the answer. */
export function settingsOf(from: readonly SettingsFrom[], asset: AssetOf): Partial<Record<Setting, SettingsFrom>> {
  const out: Partial<Record<Setting, SettingsFrom>> = {}
  for (const part of SETTINGS) {
    const s = from.find((f) => takes(f.item, f.track, part, asset) && hasPart(f.item, part))
    if (s) out[part] = s
  }
  return out
}

/** Whether the item has a number with keys in one of the parts. */
export function hasKeys(item: Item, parts: readonly Setting[]): boolean {
  const it = item as unknown as { transform?: Fields; color?: Fields; volumeDb?: unknown; shapes?: Fields[]; effects?: ClipEffect[] }
  const any = (o: Fields | undefined, names?: readonly string[]): boolean => Object.entries(o ?? {}).some(([k, v]) => (names?.includes(k) ?? true) && isKeys(v))
  return parts.some((part) => {
    if (part === 'place' || part === 'opacity' || part === 'crop') return any(it.transform, Object.keys(TRANSFORMS[part]))
    if (part === 'color') return any(it.color)
    if (part === 'effects') return (it.effects ?? []).some((e) => isPageEffect(e) && any(e.settings))
    if (part === 'masks') return (it.shapes ?? []).some((s) => any(s))
    return part === 'sound' && isKeys(it.volumeDb)
  })
}

const SWAPPED = { in: 'out', out: 'in' } as const

/** Keys whose frames run backwards (one of the two clips plays in reverse), put in order, the motion between them kept.
 *  A held value holds up to the frame before the next key, so it is written as a key there. */
function turned(keys: readonly Key[]): Key[] {
  const out: Key[] = []
  for (let i = keys.length - 1; i >= 0; i--) {
    const { f, v, in: into, out: from } = keys[i]!
    const before = keys[i - 1]
    const ease = before?.ease
    out.push({ f, v, ...(ease === undefined ? {} : { ease: ease === 'in' || ease === 'out' ? SWAPPED[ease] : ease }), ...(from ? { in: from } : {}), ...(into ? { out: into } : {}) })
    if (before && ease === 'hold' && f + 1 < before.f) out.push({ f: f + 1, v: before.v, ease: 'hold' })
  }
  return out
}

/** Moves key times of `from` onto `to`, both as they lie on the timeline. */
class Moved {
  readonly from: Item
  readonly to: Item
  /** Both play one source frame a frame: a shift is exact, for keys outside what is shown too. */
  private readonly shift: number | null
  private readonly last: number
  constructor(from: Item, to: Item) {
    this.from = from
    this.to = to
    const sped = (i: Item): boolean => i.type === 'clip' && i.speed !== undefined
    this.shift = sped(from) || sped(to) ? null : itemKeyFrame(to) - itemKeyFrame(from)
    this.last = itemEnd(from) - from.start - 1
  }

  /** Nothing moves. */
  get still(): boolean {
    return this.shift === 0
  }

  /** The key time on the new clip of key time `f`, which the old one shows (else its nearest end). */
  at(f: number): number {
    if (this.shift !== null) return f + this.shift
    const on = itemTimelineFrame(this.from, f)
    if (on !== null) return itemKeyFrame(this.to, Math.min(this.last, Math.max(0, on - this.from.start)))
    const [a, b] = [itemKeyFrame(this.from), itemKeyFrame(this.from, this.last)]
    return itemKeyFrame(this.to, Math.abs(f - a) <= Math.abs(f - b) ? 0 : this.last)
  }

  keys(list: readonly Key[]): Key[] {
    if (this.shift !== null) return list.map((k) => ({ ...k, f: k.f + this.shift! }))
    const [a, b] = [itemKeyFrame(this.from), itemKeyFrame(this.from, this.last)]
    const [lo, hi] = [Math.min(a, b), Math.max(a, b)]
    // What it shows and no more: a curve that goes on outside gets a key at that end, so that it is the same up to there.
    let whole: Keyed = { keys: [...list] }
    for (const [end, out] of [[lo, list.some((k) => k.f < lo)], [hi, list.some((k) => k.f > hi)]] as const) if (out) whole = addKeyAt(whole, end)
    let shown = (whole as { keys: Key[] }).keys.filter((k) => k.f >= lo && k.f <= hi).map((k) => ({ ...k, f: this.at(k.f) }))
    if (shown.length > 1 && shown[0]!.f > shown[shown.length - 1]!.f) shown = turned(shown)
    // A slow clip has several frames of the timeline on one of its source: the later key counts.
    return shown.filter((k, i) => i === shown.length - 1 || shown[i + 1]!.f !== k.f)
  }
}

/** Half up at four places after the point, in both languages. */
const tidy = (v: number): number => Math.floor(v * 10000 + 0.5) / 10000

/** The clip's own keys on `to`, the same clip with another file or speed: a patch of what has keys. */
export function keysMoved(clip: ClipItem, to: ClipItem): Fields {
  const moved = new Moved(clip, to)
  if (moved.still) return {}
  const num = (v: unknown): unknown => (isKeys(v) ? { keys: moved.keys(v.keys) } : v)
  const keyed = (o: object | undefined): [string, unknown][] => Object.entries(o ?? {}).filter(([, v]) => isKeys(v)).map(([n, v]) => [n, num(v)])
  const patch: Fields = {}
  for (const block of ['transform', 'color'] as const) {
    const has = keyed(clip[block])
    if (has.length > 0) patch[block] = Object.fromEntries(has)
  }
  if (isKeys(clip.volumeDb)) patch.volumeDb = num(clip.volumeDb)
  if (clip.effects?.length) patch.effects = clip.effects.map((e) => effectMoved(e, moved, num))
  if (clip.shapes?.some((s) => keyed(s).length > 0)) patch.shapes = clip.shapes.map((s) => ({ ...s, ...Object.fromEntries(keyed(s)) }))
  return patch
}

/** An effect with its times on another clip. A built-in look is made of its keys: they come along either way. */
function effectMoved(e: ClipEffect, moved: Moved, num: (v: unknown) => unknown): ClipEffect {
  if (isPageEffect(e)) return { ...e, settings: Object.fromEntries(Object.entries(e.settings).map(([n, v]) => [n, num(v)])) } as ClipEffect
  const { at, length } = e.settings
  const [a, b] = [moved.at(at), moved.at(at + length)]
  const channels = Object.fromEntries(Object.entries(e.channels).map(([n, list]) => [n, moved.keys(list)])) as PresetEffect['channels']
  return { ...e, settings: { ...e.settings, at: Math.min(a, b), length: Math.max(1, Math.abs(b - a)) }, channels }
}

/** The plan's ops for one item: everything in one `setItem`, so that a Subject-on-top copy follows in the same op. */
function patchFor(target: Item, sources: Partial<Record<Setting, SettingsFrom>>, parts: readonly Setting[], keys: boolean, room: number | null): Fields {
  const patch: Fields = {}
  let to = target
  if (parts.includes('speed') && target.type === 'clip') {
    const s = sources.speed!.item as ClipItem
    if (s.speed !== undefined || target.speed !== undefined) {
      const by = (target.speedCut ?? 0) - (s.speedCut ?? 0)
      const speed: Keyed = s.speed === undefined ? 1 : isKeyed(s.speed) ? { keys: s.speed.keys.map((k) => ({ ...k, f: k.f + by })) } : s.speed
      const next = withSpeed(target, speed, room)
      to = next
      if (next.speed === undefined) {
        if (target.speed !== undefined) patch.speed = null
      } else {
        Object.assign(patch, { speed: next.speed, speedFrom: next.speedFrom, duration: next.duration })
        if (target.speedCut !== undefined || next.speedCut !== undefined) patch.speedCut = next.speedCut ?? null
      }
    }
  }
  for (const part of parts) {
    const s = sources[part]!
    const src = s.item as unknown as Fields
    const had = target as unknown as Fields
    const moved = new Moved(s.item, to)
    const len = itemEnd(s.item) - s.item.start
    const cut = s.at !== undefined && s.at >= 0 && s.at < len ? s.at : Math.floor(len / 2)
    const k = itemKeyFrame(s.item, cut)
    const num = (v: unknown): unknown => (!isKeys(v) ? v : keys ? { keys: moved.keys(v.keys) } : tidy(valueAt(v, k)))
    const all = <T extends object>(o: T): T => Object.fromEntries(Object.entries(o).map(([n, v]) => [n, num(v)])) as T
    switch (part) {
      case 'place':
      case 'opacity':
      case 'crop': {
        const [mine, old] = [(src.transform ?? {}) as Fields, (had.transform ?? {}) as Fields]
        const t = (patch.transform ?? {}) as Fields
        for (const [n, plain] of Object.entries(TRANSFORMS[part])) if (mine[n] !== undefined || old[n] !== undefined) t[n] = num(mine[n] ?? plain)
        patch.transform = t
        break
      }
      case 'color': {
        const mine = (src.color ?? {}) as Fields
        if (src.color === undefined) {
          if (had.color !== undefined) patch.color = null
        } else patch.color = Object.fromEntries(COLOR_FIELDS.filter((n) => mine[n] !== undefined || ((had.color ?? {}) as Fields)[n] !== undefined).map((n) => [n, num(mine[n] ?? null)]))
        break
      }
      case 'effects': {
        const list = ((src.effects ?? []) as ClipEffect[]).filter((e) => target.type !== 'adjustment' || !isPageEffect(e))
        if (list.length === 0 && had.effects === undefined) break
        patch.effects = list.map((e) => effectMoved(e, moved, num))
        break
      }
      case 'masks': {
        if (target.type === 'clip' && (src.chroma !== undefined || had.chroma !== undefined)) patch.chroma = src.chroma ?? null
        const shapes = src.shapes as Shape[] | undefined
        if (shapes !== undefined || had.shapes !== undefined) patch.shapes = shapes?.map(all) ?? null
        break
      }
      case 'sound': {
        patch.volumeDb = num(src.volumeDb)
        const [mine, old] = [(src.sound ?? {}) as Fields, (had.sound ?? {}) as Fields]
        const of = SOUND_FIELDS.filter((n) => mine[n] !== undefined || old[n] !== undefined)
        if (of.length > 0) patch.sound = Object.fromEntries(of.map((n) => [n, mine[n] ?? null]))
        break
      }
      case 'fades':
        for (const n of ['fadeIn', 'fadeOut'] as const) if (src[n] !== undefined || had[n] !== undefined) patch[n] = src[n] ?? null
        break
      case 'speed':
        break
    }
  }
  return patch
}

/** Puts the `what` parts of the copied items on the items `to`; `keys`: with their keys, else the values they have at
 *  `at`. A part none of the copied has is taken off the others when one of them could have it, so a caller leaves out
 *  what `settingsOf` does not name unless it was asked for. `changed`: the items the plan sets. */
export function pasteSettings(seq: Sequence, from: readonly SettingsFrom[], to: readonly string[], o: { what: readonly Setting[]; keys: boolean; asset: AssetOf }): { ops: Op[]; stopped?: Stop; changed: string[] } {
  const has = settingsOf(from, o.asset)
  const sources: Partial<Record<Setting, SettingsFrom>> = {}
  for (const part of o.what) {
    const s = has[part] ?? from.find((f) => takes(f.item, f.track, part, o.asset))
    if (s) sources[part] = s
  }
  const parts = SETTINGS.filter((p) => sources[p] !== undefined)
  const want = new Set(to)
  const copied = new Set(from.map((f) => f.item.id))
  if ([...want].some((id) => !copied.has(id))) for (const id of copied) want.delete(id)
  const ops: Op[] = []
  let stopped: Stop | undefined
  for (const t of seq.tracks)
    for (const it of t.items) {
      if (!want.has(it.id) || (it.type === 'clip' && it.linkedTo !== undefined && it.linkedTo !== it.id && want.has(it.linkedTo))) continue
      const mine = parts.filter((p) => takes(it, t.kind, p, o.asset))
      if (mine.length === 0) continue
      if (t.locked) {
        stopped ??= { why: 'locked', track: t.id }
        continue
      }
      const patch = patchFor(it, sources, mine, o.keys, roomAfter(seq, it.id))
      if (Object.keys(patch).length > 0) ops.push({ op: 'setItem', sequence: seq.id, item: it.id, patch, expect: it.version } as Op)
    }
  return { ops, ...(stopped ? { stopped } : {}), changed: ops.map((op) => (op as { item: string }).item) }
}
