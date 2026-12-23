// Versioned, lock-aware edit operations. Pure and browser-safe: imports only ./schema and ./timemap.
import {
  AssetSchema,
  CommentSchema,
  ItemSchema,
  LookPinSchema,
  TechniquePinSchema,
  StylePinSchema,
  MarkerSchema,
  SequenceSchema,
  TrackSchema,
  itemEnd,
  newId,
  type Asset,
  type AdjustmentItem,
  type BlurItem,
  type BlurRegion,
  type CaptionLook,
  type ClipItem,
  type Comment,
  type Item,
  type LookPin,
  type TechniquePin,
  type StylePin,
  type Marker,
  type Mask,
  type Project,
  type Sequence,
  type Track,
  type Transform,
  type Color,
  type ClipEffect,
  type Transition,
  type Chroma,
  type Steady,
  type Shape,
} from './schema.js'
import { frameOf } from './schema.js'
import { cutSettingsIssue } from './cuts.js'
import type { Keyed } from './keys.js'
import { withShownRange } from './timemap.js'
import { exportLoudness, FADER_DB, LOUDNESS, withSound, type ClipSound, type Duck } from './sound.js'
import { BinEditSchema, editBins, type BinEdit } from './bins.js'
import { retext, shiftWords, splitWords, type CaptionWord } from './caption-words.js'
import { nothingPlaced, picturesIssue, projectEditIssue, recount, refitItems, refitLooks, sideIssue, type FrameSize, type PictureSizes, type ProjectEdit, type ProjectPatch } from './refit.js'

export type Actor = { kind: 'human' | 'agent'; name: string }

type DistributiveOmit<T, K extends PropertyKey> = T extends unknown ? Omit<T, K> : never
export type NewItem = DistributiveOmit<Item, 'id' | 'version'> & { id?: string }

export type ItemPatch = Partial<{
  volumeDb: Keyed
  /** Merged into the current transform. */
  transform: Partial<Transform>
  /** Merged into a clip's colour block; null removes the block. */
  color: { [K in keyof Color]?: Color[K] | null } | null
  /** Replaces a clip's effects list (presets and pages). */
  effects: ClipEffect[]
  /** Replaces the scene's props. */
  props: Record<string, unknown>
  text: string
  style: string
  /** Replaces a caption's own look; null removes it. */
  look: CaptionLook | null
  /** A caption's words with their times, whole; null removes them. A new `text` alone keeps the times of the words that
   *  stay in it (caption-words.ts). */
  words: CaptionWord[] | null
  /** A clip's mask; null removes it. */
  mask: Mask | null
  /** A clip's chroma key, whole; null removes it. */
  chroma: Chroma | null
  /** Steadies a clip's shaky picture; null takes it off. */
  steady: Steady | null
  /** The drawn masks of a clip, a scene or an adjustment clip, all of them; null (or none) removes them. */
  shapes: Shape[] | null
  /** A clip's source, set together with `in` and `out`. */
  asset: string
  in: number
  out: number
  audio: boolean
  /** Merged into a clip's sound settings: a 0 or null takes one off, null for the block all of them. */
  sound: ({ [K in keyof Omit<ClipSound, 'oneVoice'>]: number | null } & { oneVoice?: boolean | null }) | null
  /** Marks the beats of a clip's music; false or null takes the marks off. */
  beats: boolean | null
  /** null removes the link. */
  linkedTo: string | null
  /** The id a clip shares with those that belong to it; null removes it. */
  link: string | null
  /** The transition on the cut at a clip's or scene's end, replaced as a whole; null removes it. */
  transition: Transition | null
  /** A clip's or scene's fades, in frames; null removes one. */
  fadeIn: number | null
  fadeOut: number | null
  /** Fades of a clip's sound alone, in frames; null removes one. */
  soundFadeIn: number | null
  soundFadeOut: number | null
  /** A blur item's rectangle (project pixels), kind and strength. */
  region: BlurRegion
  kind: BlurItem['kind']
  strength: number
  /** A clip's speed fields (timemap.ts `withSpeed`); null removes one. */
  speed: Keyed | null
  speedFrom: number | null
  speedCut: number | null
  duration: number | null
  smooth: true | null
}>

/** `setAsset` patch; null takes the marks away. */
export type AssetPatch = Partial<Omit<Asset, 'id' | 'marks'>> & { marks?: Asset['marks'] | null }
/** What `setSequence` sets: its name, and its own size (null: the project's again). A size fits what is on it into the
 *  new frame as `setProject` does, on every sequence that lies in it or holds it: they have one size. */
export type SequencePatch = { name?: string; size?: { width: number; height: number } | null }

/** `setTrack` patch: `muted` is the track's off switch (hidden for video and caption tracks, muted for audio). At least
 *  one field; false (`locked`, `solo`), true (`ripple`) and null are stored as absent. */
export type TrackPatch = Partial<{
  muted: boolean
  name: string
  locked: boolean
  solo: boolean
  ripple: boolean
  height: number | null
  color: string | null
  group: string | null
  /** Its strip in the mixer: decibels, and -1 (left) to 1 (right); 0 is stored as absent. */
  volumeDb: number | null
  pan: number | null
  /** It steps back while other tracks speak: the whole of it, or null for not. */
  duck: Duck | null
  /** Replaces a caption track's look; null removes it. */
  look: CaptionLook | null
}>

/** `setMarker` patch: at least one field; a null colour removes it. */
export type MarkerPatch = Partial<{ at: number; label: string; kind: Marker['kind']; color: string | null }>

type Expect = { expect?: number }
/** Optional insert position; omitted = append. Inverses use it to put removed things back in place. */
type At = { index?: number }
/** Internal, written by inverses: the tracks that stood before and after this one. Undo puts it beside the first of them
 *  that is still there, and at `index` when neither is, so it finds its place after others were moved or removed. */
type Beside = { after?: string; before?: string }

export type RestoreEntry = { sequence: string; id: string; expect?: number; put?: { track: string; item: Item } }

export type Op =
  /** `patch`: more of the new track's fields, as setTrack takes them. */
  | ({ op: 'addTrack'; sequence: string; kind: Track['kind']; name: string; id?: string; patch?: TrackPatch } & At & Beside)
  | { op: 'addItem'; sequence: string; track: string; item: NewItem }
  /** Sets a track's fields: off (hidden / muted), name, locked, solo, ripple, height, colour, group. */
  | { op: 'setTrack'; sequence: string; track: string; patch: TrackPatch }
  /** Sets the sequence's master fader, in decibels; 0 and null are stored as absent. */
  | { op: 'setMaster'; sequence: string; volumeDb: number | null }
  /** The loudness of the export in LUFS; null leaves the mix as loud as it is. */
  | { op: 'setLoudness'; lufs: number | null }
  /** Moves a track to `index` in the sequence's tracks as they are after the move (past the end = the end). */
  | ({ op: 'moveTrack'; sequence: string; track: string; index: number } & Beside)
  /** Removes a track and the items on it; with `items` (id → version) only when each item on it is one of those, at that
   *  version. */
  | { op: 'removeTrack'; sequence: string; track: string; items?: Record<string, number> }
  | ({ op: 'moveItem'; sequence: string; item: string; start: number; track?: string } & Expect)
  | ({ op: 'trimItem'; sequence: string; item: string; edge: 'start' | 'end'; to: number } & Expect)
  | ({ op: 'splitItem'; sequence: string; item: string; at: number; rightId?: string } & Expect)
  | ({ op: 'deleteItem'; sequence: string; item: string } & Expect)
  | ({ op: 'setItem'; sequence: string; item: string; patch: ItemPatch } & Expect)
  | ({ op: 'addMarker'; sequence: string; marker: Omit<Marker, 'id'> & { id?: string } } & At)
  | { op: 'setMarker'; sequence: string; marker: string; patch: MarkerPatch }
  | { op: 'removeMarker'; sequence: string; marker: string }
  | ({ op: 'addComment'; sequence: string; comment: Omit<Comment, 'id'> & { id?: string } } & At)
  | { op: 'setComment'; sequence: string; comment: string; patch: Partial<Pick<Comment, 'at' | 'status' | 'resolution'>> }
  | { op: 'addAsset'; asset: Asset }
  /** Merges the patch into the asset. In a field an asset need not have (`missing`, `alpha`, ..) null takes it away. */
  | { op: 'setAsset'; asset: string; patch: AssetPatch }
  /** Pins (or re-pins) a look's version, family version and variants in this project. */
  | { op: 'setLookPin'; look: string; pin: LookPin }
  /** Drops a look's pin; an unknown look is a no-op. */
  | { op: 'removeLookPin'; look: string }
  /** Pins (or re-pins) a technique's version and models in this project. */
  | { op: 'setTechniquePin'; technique: string; pin: TechniquePin }
  /** Drops a technique's pin; an unknown technique is a no-op. */
  | { op: 'removeTechniquePin'; technique: string }
  /** Pins (or re-pins) the one style this project is made in, at a version. */
  | { op: 'setStylePin'; style: string; version: number }
  /** Drops the style pin; with none set it is a no-op. */
  | { op: 'removeStylePin' }
  /** Makes, renames and removes the media library's folders and moves files between them (bins.ts). */
  | ({ op: 'editBins' } & BinEdit)
  /** Changes the project's size (what is placed goes on filling the frame as it did, refit.ts) or, while nothing stands
   *  at a frame, its frame rate. */
  | ({ op: 'setProject' } & ProjectEdit)
  /** `main` is written by inverses: the sequence was the main one, and is again. */
  | ({ op: 'addSequence'; sequence: Sequence; main?: true } & At)
  /** Renames a sequence. */
  /** `pictures` as in `setProject`. `asIs` is internal (inverses only): this sequence's size and nothing else. */
  | { op: 'setSequence'; sequence: string; patch: SequencePatch; pictures?: PictureSizes; asIs?: true }
  // The ops below exist so every op has an exact inverse; `inverse` arrays use them (R15: internal only).
  /**
   * Atomically sets several items back to snapshots: every entry's current item (if any) is
   * checked (lock, `expect`) and removed first, then every `put` is inserted, so overlap is only
   * judged on the end result. Entries without `put` delete the item; a `put` without `expect`
   * re-creates a deleted item and fails (StaleVersion) if the id exists. Versions are never taken
   * from the op (R14/R17): an item that exists gets current+1, a re-created one snapshot+1.
   */
  | { op: 'restoreItems'; items: RestoreEntry[] }
  | { op: 'removeComment'; sequence: string; comment: string }
  | { op: 'removeAsset'; asset: string }
  | { op: 'removeSequence'; sequence: string }

export type OpError = {
  code: 'StaleVersion' | 'Locked' | 'Overlap' | 'NotFound' | 'Invalid'
  item?: string
  message: string
}

export type Locks = Map<string, Actor>

export type OpState = { project: Project; sequences: Map<string, Sequence> }

export type ApplyResult =
  | {
      ok: true
      state: OpState
      inverse: Op[]
      /** itemId → version after the batch, for every item the batch changed or created (deleted items are omitted). */
      touched: Record<string, number>
      /** Sequences changed, added or removed by the batch (in first-touched order). */
      dirtySequences: string[]
    }
  | { ok: false; error: OpError }

class OpFailure extends Error {
  constructor(readonly error: OpError) {
    super(error.message)
  }
}

function fail(code: OpError['code'], message: string, item?: string): never {
  throw new OpFailure(item === undefined ? { code, message } : { code, item, message })
}

const isFrame = (n: unknown): n is number => typeof n === 'number' && Number.isInteger(n) && n >= 0
const isInt = (n: unknown): n is number => typeof n === 'number' && Number.isInteger(n)
const isStr = (s: unknown): s is string => typeof s === 'string' && s.length > 0
const isObj = (o: unknown): o is Record<string, unknown> => typeof o === 'object' && o !== null && !Array.isArray(o)

/** The fields an asset need not have. */
const ASSET_OPTIONAL: readonly string[] = ['missing', 'role', 'of', 'maskFromSec', 'maskToSec', 'alpha', 'marks']

/** The id of a linked copy's right half when its original is split: `<rightId>-<copy id>`, which grows with every cut; one
 *  past the 64 characters an id may have ends in a hash of the whole (FNV-1a, 32 bits). Rust `copy_right_id` is its twin. */
function copyRightId(rightId: string, copy: string): string {
  const id = `${rightId}-${copy}`
  if (id.length <= 64) return id
  let h = 0x811c9dc5
  for (let i = 0; i < id.length; i++) h = Math.imul(h ^ id.charCodeAt(i), 0x01000193)
  return `${rightId.slice(0, 55)}-${(h >>> 0).toString(16).padStart(8, '0')}`
}

function need(cond: boolean, message: string, item?: string): asserts cond {
  if (!cond) fail('Invalid', message, item)
}

/** Validates an optional insert index for a list of `length` and returns where to insert. An index past the end is the
 *  end: an undo's index may come from a longer list (others were removed since). */
function insertAt(index: unknown, length: number): number {
  if (index === undefined) return length
  need(isInt(index) && index >= 0, 'index must be an integer, 0 or more')
  return Math.min(index, length)
}

/** The tracks beside position `i`, for an inverse that puts the track there back. */
function besideOf(tracks: readonly Track[], i: number): Beside {
  const after = tracks[i - 1]?.id
  const before = tracks[i + 1]?.id
  return { ...(after === undefined ? {} : { after }), ...(before === undefined ? {} : { before }) }
}

/** Where to insert a track: behind `after`, else in front of `before`, else at `index` (see Beside). */
function trackPlace(tracks: readonly Track[], op: At & Beside): number {
  const at = insertAt(op.index, tracks.length)
  const a = op.after === undefined ? -1 : tracks.findIndex((t) => t.id === op.after)
  if (a >= 0) return a + 1
  const b = op.before === undefined ? -1 : tracks.findIndex((t) => t.id === op.before)
  return b >= 0 ? b : at
}

/** Returns a copy of `list` with `x` inserted at `i`. */
function inserted<T>(list: readonly T[], i: number, x: T): T[] {
  return [...list.slice(0, i), x, ...list.slice(i)]
}

/** First index whose item starts at or after `start` (items sorted by start). */
function lowerBound(items: readonly Item[], start: number): number {
  let lo = 0
  let hi = items.length
  while (lo < hi) {
    const mid = (lo + hi) >>> 1
    if (items[mid]!.start < start) lo = mid + 1
    else hi = mid
  }
  return lo
}

function zodMessage(err: { issues: Array<{ path: PropertyKey[]; message: string }> }): string {
  return err.issues.map((i) => `${i.path.join('.') || '(root)'}: ${i.message}`).join('; ')
}

/**
 * Copy-on-write working copy of the state. Each sequence, track item array and the project
 * are copied at most once per batch; untouched sequences are shared with the input.
 */
class Draft {
  project: Project
  readonly sequences: Map<string, Sequence>
  private projectCopied = false
  private pinsCopied = false
  private techPinsCopied = false
  private readonly copiedSeqs = new Set<string>()
  private readonly copiedTracks = new Set<Track>()
  /** Per sequence: itemId → trackId, built lazily. */
  private readonly index = new Map<string, Map<string, string>>()
  readonly dirty: string[] = []
  private readonly dirtySet = new Set<string>()

  constructor(state: OpState) {
    this.project = state.project
    this.sequences = new Map(state.sequences)
  }

  markDirty(seqId: string) {
    if (!this.dirtySet.has(seqId)) {
      this.dirtySet.add(seqId)
      this.dirty.push(seqId)
    }
  }

  projectMut(): Project {
    if (!this.projectCopied) {
      this.project = { ...this.project, assets: { ...this.project.assets }, sequenceIds: [...this.project.sequenceIds] }
      this.projectCopied = true
    }
    return this.project
  }

  /** The project's pin map, copied for writing (created when absent). */
  lookPinsMut(): Record<string, LookPin> {
    const p = this.projectMut()
    if (!this.pinsCopied) {
      p.lookPins = { ...p.lookPins }
      this.pinsCopied = true
    }
    return p.lookPins!
  }

  /** The project's technique-pin map, copied for writing (created when absent). */
  techniquePinsMut(): Record<string, TechniquePin> {
    const p = this.projectMut()
    if (!this.techPinsCopied) {
      p.techniquePins = { ...p.techniquePins }
      this.techPinsCopied = true
    }
    return p.techniquePins!
  }

  seq(id: unknown): Sequence {
    const s = typeof id === 'string' ? this.sequences.get(id) : undefined
    if (!s) fail('NotFound', `sequence ${String(id)} not found`)
    return s
  }

  seqMut(id: string): Sequence {
    const s = this.seq(id)
    this.markDirty(id)
    if (this.copiedSeqs.has(id)) return s
    const copy: Sequence = { ...s, tracks: [...s.tracks] }
    this.sequences.set(id, copy)
    this.copiedSeqs.add(id)
    return copy
  }

  track(seqId: string, trackId: unknown): Track {
    const t = this.seq(seqId).tracks.find((x) => x.id === trackId)
    if (!t) fail('NotFound', `track ${String(trackId)} not found in sequence ${seqId}`)
    return t
  }

  trackMut(seqId: string, trackId: string): Track {
    const s = this.seqMut(seqId)
    const i = s.tracks.findIndex((x) => x.id === trackId)
    if (i < 0) fail('NotFound', `track ${trackId} not found in sequence ${seqId}`)
    const t = s.tracks[i]!
    if (this.copiedTracks.has(t)) return t
    const copy: Track = { ...t, items: [...t.items] }
    s.tracks[i] = copy
    this.copiedTracks.add(copy)
    return copy
  }

  private itemIndex(seqId: string): Map<string, string> {
    let m = this.index.get(seqId)
    if (!m) {
      m = new Map()
      for (const t of this.seq(seqId).tracks) for (const it of t.items) m.set(it.id, t.id)
      this.index.set(seqId, m)
    }
    return m
  }

  /** Locates an item; undefined when absent. */
  locate(seqId: string, itemId: unknown): { track: Track; item: Item } | undefined {
    if (typeof itemId !== 'string') return undefined
    const trackId = this.itemIndex(seqId).get(itemId)
    if (trackId === undefined) return undefined
    const track = this.track(seqId, trackId)
    const i = indexOfItem(track.items, itemId, undefined)
    return { track, item: track.items[i]! }
  }

  /** Takes the track at `i` out with its items. */
  removeTrack(seqId: string, i: number): Track {
    const idx = this.itemIndex(seqId)
    const [t] = this.seqMut(seqId).tracks.splice(i, 1)
    for (const it of t!.items) idx.delete(it.id)
    return t!
  }

  removeSequence(seqId: string) {
    this.sequences.delete(seqId)
    this.index.delete(seqId)
    this.copiedSeqs.delete(seqId)
    this.markDirty(seqId)
  }

  removeItem(seqId: string, trackId: string, item: Item) {
    const t = this.trackMut(seqId, trackId)
    t.items.splice(indexOfItem(t.items, item.id, item.start), 1)
    this.itemIndex(seqId).delete(item.id)
  }

  /** Inserts keeping the track sorted; throws Overlap if the range is occupied. */
  insertItem(seqId: string, trackId: string, item: Item) {
    const idx = this.itemIndex(seqId)
    const owner = idx.get(item.id)
    if (owner !== undefined) fail('Invalid', `item id ${item.id} already exists`, item.id)
    const existing = this.track(seqId, trackId).items
    const end = itemEnd(item)
    const i = lowerBound(existing, item.start)
    const prev = existing[i - 1]
    if (prev && itemEnd(prev) > item.start) fail('Overlap', `item ${item.id} [${item.start},${end}) overlaps ${prev.id}`, item.id)
    const next = existing[i]
    if (next && next.start < end) fail('Overlap', `item ${item.id} [${item.start},${end}) overlaps ${next.id}`, item.id)
    this.trackMut(seqId, trackId).items.splice(i, 0, item)
    idx.set(item.id, trackId)
  }

  /** True if the id is used by an item anywhere in the draft (all sequences). */
  itemIdTaken(id: string): boolean {
    for (const seqId of this.sequences.keys()) if (this.itemIndex(seqId).has(id)) return true
    return false
  }
}

function indexOfItem(items: readonly Item[], id: string, start: number | undefined): number {
  if (start !== undefined) {
    const i = lowerBound(items, start)
    if (items[i]?.id === id) return i
  }
  const i = items.findIndex((x) => x.id === id)
  if (i < 0) fail('NotFound', `item ${id} not found`, id)
  return i
}

function checkAccess(op: { expect?: number }, item: Item, actor: Actor, locks: Locks) {
  const holder = locks.get(item.id)
  if (holder && (holder.kind !== actor.kind || holder.name !== actor.name)) {
    fail('Locked', `item ${item.id} is locked by ${holder.kind} ${holder.name}`, item.id)
  }
  if (op.expect !== undefined && op.expect !== item.version) {
    fail('StaleVersion', `item ${item.id} is at version ${item.version}, you expected ${op.expect}`, item.id)
  }
}

/** A locked track's items are not edited. No `item` on the error: the lock is the track's, not one actor's on an item. */
function checkTrackLock(t: Track) {
  if (t.locked) fail('Locked', `track ${t.name} (${t.id}) is locked: unlock it with setTrack {locked: false} first`)
}

const TrackHead = TrackSchema.omit({ items: true })

/** The track with a `setTrack` patch applied, and the patch that puts back exactly the fields it names. */
function patchedTrack(t: Track, patch: unknown): { next: Track; back: TrackPatch } {
  need(isObj(patch), 'setTrack needs a patch')
  const given = Object.entries(patch).filter(([, v]) => v !== undefined)
  need(given.length > 0, 'setTrack needs at least one field to set')
  const next: Record<string, unknown> = { ...t }
  const back: Record<string, unknown> = {}
  for (const [k, v] of given) {
    switch (k) {
      case 'muted':
      case 'locked':
      case 'solo':
      case 'ripple': {
        need(typeof v === 'boolean', `${k} must be true or false`)
        const unset = k === 'ripple'
        back[k] = t[k] ?? unset
        if (k === 'muted' || v !== unset) next[k] = v
        else delete next[k]
        break
      }
      case 'name':
        back[k] = t[k]
        next[k] = v
        break
      case 'look':
        need(t.kind === 'caption', `look cannot be set on a ${t.kind} track`)
      // falls through
      case 'height':
      case 'color':
      case 'group':
      case 'duck':
        back[k] = t[k] ?? null
        if (v === null) delete next[k]
        else next[k] = v
        break
      case 'volumeDb':
      case 'pan':
        back[k] = t[k] ?? null
        if (v === null || v === 0) delete next[k]
        else next[k] = v
        break
      default:
        fail('Invalid', `${k} cannot be set on a track`)
    }
  }
  const r = TrackHead.safeParse(next)
  if (!r.success) fail('Invalid', `track: ${zodMessage(r.error)}`)
  return { next: { ...r.data, items: t.items }, back: back as TrackPatch }
}

/** A scene item starting `inFrames` into the scene: absent at 0, and never before the scene's beginning (a start
 *  trimmed back past it starts the scene at its beginning). */
function withSceneIn<T extends Item & { type: 'scene' }>(item: T, inFrames: number): T {
  const { in: _old, ...rest } = item
  return (inFrames > 0 ? { ...rest, in: inFrames } : rest) as T
}

function validItem(raw: unknown, id: string): Item {
  const r = ItemSchema.safeParse(raw)
  if (!r.success) fail('Invalid', `item ${id}: ${zodMessage(r.error)}`, id)
  return r.data
}

/** Whether `other` lies in sequence `id`, in it or in one nested in it. */
export function holds(sequences: ReadonlyMap<string, Sequence>, id: string, other: string): boolean {
  const seen = new Set<string>()
  const look = [id]
  for (let at = look.pop(); at !== undefined; at = look.pop()) {
    if (seen.has(at)) continue
    seen.add(at)
    for (const t of sequences.get(at)?.tracks ?? [])
      for (const it of t.items)
        if (it.type === 'sequence') {
          if (it.sequence === other) return true
          look.push(it.sequence)
        }
  }
  return false
}

const sameSize = (a: FrameSize, b: FrameSize): boolean => a.width === b.width && a.height === b.height

/** A sequence with all that lie in it or that it lies in, and so on: they have one size. In the project's order of them. */
function oneSize(sequences: ReadonlyMap<string, Sequence>, id: string): Map<string, Sequence> {
  const group = new Set([id])
  for (let n = 0; n !== group.size; ) {
    n = group.size
    for (const s of sequences.values())
      for (const t of s.tracks)
        for (const it of t.items)
          if (it.type === 'sequence' && (group.has(s.id) || group.has(it.sequence))) group.add(s.id).add(it.sequence)
  }
  return new Map([...sequences].filter(([k]) => group.has(k)))
}

/** Source-range rules for clips and sequence items (media must stay inside the source). `reach`: a clip may show its source
 *  up to there though the file is shorter (one put in its place since), so that it can still be edited. */
function checkSource(d: Draft, seqId: string, item: Item, reach = 0) {
  if (item.type === 'clip') {
    const a = d.project.assets[item.asset]
    if (!a) fail('NotFound', `asset ${item.asset} not found`, item.id)
    need(item.in >= 0, `clip ${item.id} in (${item.in}) is before the start of the source`, item.id)
    if (item.mask) {
      const m = d.project.assets[item.mask.asset]
      if (!m) fail('NotFound', `mask asset ${item.mask.asset} not found`, item.id)
      need(m.role === 'mask', `asset ${item.mask.asset} is not a mask`, item.id)
      need(m.of === item.asset, `mask ${item.mask.asset} belongs to another source than ${item.asset}`, item.id)
    }
    // Speed is for footage and sound; a still shows the same picture at any speed.
    if (item.speed !== undefined)
      need(a.kind === 'video' || a.kind === 'audio', `clip ${item.id} has speed, but ${a.id} is a still image (speed is for video and audio clips)`, item.id)
    // Stills have no intrinsic length and may be held for any duration.
    if (a.kind !== 'image') {
      need(item.out <= Math.max(a.durationFrames, reach), `clip ${item.id} out (${item.out}) is past the end of ${a.id} (${a.durationFrames})`, item.id)
    }
  } else if (item.type === 'sequence') {
    if (!d.sequences.has(item.sequence)) fail('NotFound', `sequence ${item.sequence} not found`, item.id)
    need(item.sequence !== seqId, `sequence item ${item.id} cannot nest its own sequence`, item.id)
    need(!holds(d.sequences, item.sequence, seqId), `sequence item ${item.id} cannot nest ${item.sequence}: ${seqId} lies in it`, item.id)
    const [a, b] = [frameOf(d.project, d.sequences.get(item.sequence)), frameOf(d.project, d.sequences.get(seqId))]
    need(sameSize(a, b), `sequence item ${item.id} cannot nest ${item.sequence}: it is ${a.width}x${a.height}, and ${seqId} is ${b.width}x${b.height}`, item.id)
    need(item.in >= 0, `sequence item ${item.id} in (${item.in}) is before the start of the source`, item.id)
  }
}

function itemOp(d: Draft, op: { sequence: string; item: string; expect?: number }, actor: Actor, locks: Locks) {
  need(op.expect === undefined || isInt(op.expect), 'expect must be an integer')
  const found = d.locate(d.seq(op.sequence).id, op.item)
  if (!found) fail('NotFound', `item ${String(op.item)} not found in sequence ${op.sequence}`, typeof op.item === 'string' ? op.item : undefined)
  checkTrackLock(found.track)
  checkAccess(op, found.item, actor, locks)
  return found
}

/** R16: which track kinds each item type may live on. */
const TRACK_KINDS: Record<Item['type'], readonly Track['kind'][]> = {
  clip: ['video', 'audio'],
  scene: ['video'],
  sequence: ['video'],
  caption: ['caption'],
  blur: ['video'],
  adjustment: ['video'],
}

function checkKind(item: Item, track: Track) {
  need(TRACK_KINDS[item.type].includes(track.kind), `a ${item.type} item cannot go on ${track.kind} track ${track.id}`, item.id)
}

/** A clip's speed fields (timemap.ts): `speed`, `speedFrom` and `duration` together (`speedCut` and `smooth` optional), or none. */
const SPEED_GROUP = ['speed', 'speedFrom', 'speedCut', 'duration', 'smooth'] as const

const LOOK_FIELDS = ['transform', 'color', 'effects'] as const
/** What a clip or scene carries about its edges (cuts.ts). */
const EDGE_FIELDS = ['transition', 'fadeIn', 'fadeOut'] as const
/** The fades of a clip's sound alone. */
const SOUND_FADES = ['soundFadeIn', 'soundFadeOut'] as const

/** Clip fields a Subject-on-top copy takes from its original: the look as it is, and the speed group by the
 *  linked-copy rule (`speedMirrored`). */
export const LINKED_FIELDS = [...LOOK_FIELDS, ...SPEED_GROUP] as const

/** A clip with speed with `in`/`out` set to the range its map shows and a `speedCut` of 0 left out (absent = 0).
 *  Other items, and clips without speed, come back as they are. Runs before validation, so it takes raw input. */
function inStep(raw: Record<string, unknown>): Record<string, unknown> {
  if (raw.type !== 'clip' || raw.speed === undefined || raw.speedFrom === undefined) return raw
  const next = { ...raw }
  if (next.speedCut === 0) delete next.speedCut
  try {
    return withShownRange(next as ClipItem) as Record<string, unknown>
  } catch {
    return next // a malformed speed: the schema check names it
  }
}

/** The clip with its map started `cut` speed frames before its first frame (0 is written as absent). */
function withSpeedCut(c: ClipItem, cut: number): ClipItem {
  const { speedCut: _old, ...rest } = c
  return cut === 0 ? rest : { ...rest, speedCut: cut }
}

/** An adjustment clip whose first frame is at key time `inFrames` (absent at 0): its keys keep their place. */
function withKeyIn(item: AdjustmentItem, inFrames: number): AdjustmentItem {
  const { in: _old, ...rest } = item
  return inFrames === 0 ? rest : { ...rest, in: inFrames }
}

/** The two pieces of `item` split at timeline frame `at` (strictly inside it), the right one with id `rightId`. The right
 *  piece of a clip with `link` gets a link of its own (`rightLink`): both halves of a pair split at one frame make two pairs. */
function splitPieces(seq: Sequence, item: Item, at: number, rightId: string): [Item, Item] {
  const pieces = cutPieces(item, at, rightId)
  const left = withoutEdge(pieces[0], ['fadeOut', 'soundFadeOut', 'transition'])
  const right = withoutEdge(pieces[1], ['fadeIn', 'soundFadeIn'])
  return [left, right.type === 'clip' && right.link !== undefined ? { ...right, link: rightLink(seq, right.link, at) } : right]
}

/** `<link>@<at>`, or with `#2`, `#3`, ... after it: the first that no clip has that starts elsewhere. One that does start at
 *  `at` is the partner's right piece, cut just before; one elsewhere is of an earlier cut at the same frame, moved since. */
function rightLink(seq: Sequence, link: string, at: number): string {
  const taken = new Set<string>()
  for (const t of seq.tracks) for (const i of t.items) if (i.type === 'clip' && i.link !== undefined && i.start !== at) taken.add(i.link)
  const first = `${link}@${at}`
  let out = first
  for (let n = 2; taken.has(out); n++) out = `${first}#${n}`
  return out
}

/** A split leaves each fade, and the transition, with the piece whose edge it is on. */
function withoutEdge(item: Item, fields: ReadonlyArray<(typeof EDGE_FIELDS | typeof SOUND_FADES)[number]>): Item {
  if (item.type !== 'clip' && item.type !== 'scene') return item
  const next: Partial<ClipItem> = { ...item } as ClipItem
  if (fields.every((k) => next[k] === undefined)) return item
  for (const k of fields) delete next[k]
  return next as Item
}

function cutPieces(item: Item, at: number, rightId: string): [Item, Item] {
  const end = itemEnd(item)
  if (item.type === 'clip' && item.speed !== undefined)
    // Both pieces keep the map (and its keys); the right one starts `at - start` speed frames further into it.
    return [{ ...item, duration: at - item.start }, withSpeedCut({ ...item, id: rightId, start: at, duration: end - at }, (item.speedCut ?? 0) + (at - item.start))]
  if (item.type === 'clip' || item.type === 'sequence') {
    const cut = item.in + (at - item.start)
    return [{ ...item, out: cut }, { ...item, id: rightId, start: at, in: cut }]
  }
  if (item.type === 'scene') return [{ ...item, duration: at - item.start }, withSceneIn({ ...item, id: rightId, start: at, duration: end - at }, (item.in ?? 0) + (at - item.start))]
  if (item.type === 'adjustment') return [{ ...item, duration: at - item.start }, withKeyIn({ ...item, id: rightId, start: at, duration: end - at }, (item.in ?? 0) + (at - item.start))]
  const pieces: [Item, Item] = [{ ...item, duration: at - item.start }, { ...item, id: rightId, start: at, duration: end - at }]
  if (item.type !== 'caption' || !item.words) return pieces
  // Each word goes to the piece it is said in, and the text with it; a cut beside all of them leaves both the whole text.
  const words = splitWords(item.words, at - item.start)
  if (words) return [{ ...pieces[0], ...words[0] } as Item, { ...pieces[1], ...words[1] } as Item]
  return [pieces[0], { ...pieces[1], words: shiftWords(item.words, item.start - at) } as Item]
}

/** A linked copy with its original's timing (see "Linked copies" in Open-VFX-Studio-dev plans/2026-12-17-clip-speed):
 *  a Subject-on-top copy is a cut-out overlay of its original, so it takes the original's `speed`, `speedFrom`,
 *  `speedCut`, `duration` and `smooth`, shifted by how much later the copy starts (normally 0): `speedCut + offset`,
 *  `duration - offset`; `in`/`out` are then set by `inStep`. An original without speed gives the copy its range from
 *  the copy's start (`in + offset`, `out`). Either way the copy ends with its original. A copy that starts where its
 *  original has ended cannot follow it: null. */
function speedMirrored(copy: ClipItem, original: ClipItem): ClipItem | null {
  const { speed: _s, speedFrom: _f, speedCut: _c, duration: _d, smooth: _m, ...rest } = copy
  const plain = original.smooth ? { ...rest, smooth: original.smooth } : rest
  const offset = copy.start - original.start
  const len = (original.duration ?? original.out - original.in) - offset
  if (len < 1) return null
  if (original.speed === undefined || original.speedFrom === undefined) return { ...plain, in: original.in + offset, out: original.out }
  return withSpeedCut({ ...plain, speed: original.speed, speedFrom: original.speedFrom, duration: len }, (original.speedCut ?? 0) + offset)
}

/** Whether two clips agree on every field the speed rule writes. */
const sameSpeed = (a: ClipItem, b: ClipItem): boolean =>
  JSON.stringify([a.speed, a.speedFrom, a.speedCut, a.smooth, a.duration, a.in, a.out]) === JSON.stringify([b.speed, b.speedFrom, b.speedCut, b.smooth, b.duration, b.in, b.out])

/** Gives every clip of the sequence that is `linkedTo` the original the original's linked fields. `look`: the look
 *  fields as they are (absent stays absent), every copy replaced. `speed`: the original's timing by `speedMirrored`
 *  (a copy that starts after the original ends, shows another asset, or whose source cannot show that range, refuses
 *  the edit), and a copy it leaves as it is is not touched. Every copy to change is lock-checked first, then each one's
 *  asset and range, in track order, before any is replaced, so a held copy refuses as Locked. A clip linked to itself is
 *  not its own copy. */
function mirrorToCopies(
  ctx: Ctx,
  seqId: string,
  original: ClipItem,
  replace: (seqId: string, fromTrack: Track, old: Item, next: Record<string, unknown>) => Item,
  what: { look: boolean; speed: boolean },
) {
  const changes: Array<{ track: Track; copy: ClipItem; next: Record<string, unknown> | null }> = []
  for (const t of ctx.d.seq(seqId).tracks) {
    for (const it of t.items) {
      if (it.type !== 'clip' || it.linkedTo !== original.id || it.id === original.id) continue
      let next: Record<string, unknown> | null = { ...it }
      if (what.look)
        for (const k of LOOK_FIELDS) {
          if (k in original) next[k] = original[k]
          else delete next[k]
        }
      if (what.speed) {
        const mirrored = speedMirrored(next as ClipItem, original)
        next = mirrored === null ? null : inStep(mirrored)
        if (!what.look && next !== null && sameSpeed(next as ClipItem, it)) continue
      }
      changes.push({ track: t, copy: it, next })
    }
  }
  for (const { track, copy } of changes) {
    checkTrackLock(track)
    checkAccess({}, copy, ctx.actor, ctx.locks)
  }
  for (const { copy, next } of changes) {
    need(next !== null, `linked copy ${copy.id} starts after ${original.id} ends, so it cannot follow its speed`, copy.id)
    // The map counts the original's frames: a copy of another asset (the original's source was swapped) cannot take it.
    if (what.speed) need(copy.asset === original.asset, `linked copy ${copy.id} shows ${copy.asset}, not ${original.asset} as ${original.id} does, so it cannot follow its speed`, copy.id)
    const m = next as ClipItem
    const a = ctx.d.project.assets[copy.asset]
    if (what.speed && a !== undefined && a.kind !== 'image')
      need(m.in >= 0 && m.out <= a.durationFrames, `linked copy ${copy.id} cannot follow the speed of ${original.id}: it would show frames ${m.in} to ${m.out} of ${a.id}, which has ${a.durationFrames}`, copy.id)
  }
  for (const { copy, next } of changes) {
    const found = ctx.d.locate(seqId, copy.id)!
    replace(seqId, found.track, found.item, next!)
  }
}

/** Frames from the item's start to the start of the next item on its track (how long it may grow without running
 *  into it), or null when nothing follows it or the item is not in the sequence. */
export function roomAfter(seq: Sequence, itemId: string): number | null {
  for (const t of seq.tracks) {
    const i = t.items.findIndex((x) => x.id === itemId)
    if (i < 0) continue
    const next = t.items[i + 1]
    return next === undefined ? null : next.start - t.items[i]!.start
  }
  return null
}

/** Pre-batch snapshot of an item the batch touched; `before: null` means the batch created it. */
type LogEntry = { sequence: string; before: { track: string; item: Item } | null }

type Ctx = { d: Draft; actor: Actor; locks: Locks; touched: Record<string, number>; log: Map<string, LogEntry>; /** `<sequence>/<track>` of the tracks the batch removed. */ removedTracks: Set<string> }

/**
 * Applies one op to the draft and returns the inverse of its non-item effects. Item changes are
 * recorded in `ctx.log` instead, and applyOps turns them into one coalesced `restoreItems`.
 */
function applyOne(ctx: Ctx, op: Op): Op[] {
  const { d, actor, locks, touched, log } = ctx
  need(isObj(op), 'op must be an object')

  const note = (sequence: string, id: string, before: LogEntry['before']) => {
    if (!log.has(id)) log.set(id, { sequence, before })
  }

  // Replace an item with a changed copy: version+1, re-validated, re-inserted at its (possibly new) place.
  const replace = (seqId: string, fromTrack: Track, old: Item, next: Record<string, unknown>, toTrack = fromTrack.id): Item => {
    const item = validItem(inStep({ ...next, id: old.id, version: old.version + 1 }), old.id)
    checkSource(d, seqId, item, old.type === 'clip' && item.type === 'clip' && old.asset === item.asset ? old.out : 0)
    if (toTrack !== fromTrack.id) checkKind(item, d.track(seqId, toTrack))
    note(seqId, old.id, { track: fromTrack.id, item: old })
    d.removeItem(seqId, fromTrack.id, old)
    d.insertItem(seqId, toTrack, item)
    touched[item.id] = item.version
    return item
  }

  /** Fits what is on `sequences` from one frame into another. Returns what puts the looks of their tracks back; the items
   *  are noted. */
  const resize = (sequences: ReadonlyMap<string, Sequence>, from: FrameSize, to: FrameSize, pictures?: PictureSizes): Op[] => {
    const back: Op[] = []
    for (const { sequence, track, look } of refitLooks([...sequences.values()], from, to)) {
      const t = d.track(sequence, track)
      const sm = d.seqMut(sequence)
      sm.tracks[sm.tracks.indexOf(t)] = { ...t, look }
      back.push({ op: 'setTrack', sequence, track, patch: { look: t.look! } })
    }
    for (const { sequence, item } of refitItems(sequences, d.project.assets, from, to, pictures)) {
      const found = d.locate(sequence, item.id)!
      checkAccess({}, found.item, actor, locks)
      replace(sequence, found.track, found.item, item)
    }
    return back
  }

  switch (op.op) {
    case 'addTrack': {
      const s = d.seq(op.sequence)
      const id = op.id ?? newId('t')
      need(isStr(id), 'track id must be a non-empty string')
      need(!s.tracks.some((t) => t.id === id), `track ${id} already exists`)
      // The batch's inverse brings tracks back before it takes any away, so one id cannot be both.
      need(!ctx.removedTracks.has(`${s.id}/${id}`), `track ${id} was removed in this batch: give the new one another id`)
      const r = TrackSchema.safeParse({ id, kind: op.kind, name: op.name, muted: false, items: [] })
      if (!r.success) fail('Invalid', `track: ${zodMessage(r.error)}`)
      const track = op.patch === undefined ? r.data : patchedTrack(r.data, op.patch).next
      const at = trackPlace(s.tracks, op)
      d.seqMut(s.id).tracks.splice(at, 0, track)
      const inverse: Op[] = [{ op: 'removeTrack', sequence: s.id, track: id }]
      return track.locked ? [{ op: 'setTrack', sequence: s.id, track: id, patch: { locked: false } }, ...inverse] : inverse
    }
    case 'removeTrack': {
      const s = d.seq(op.sequence)
      const i = s.tracks.indexOf(d.track(s.id, op.track))
      const t = s.tracks[i]!
      checkTrackLock(t)
      const { items: seen } = op
      need(seen === undefined || (isObj(seen) && Object.values(seen).every(isInt)), 'items must give each item its version')
      for (const it of t.items) {
        if (seen && !Object.hasOwn(seen, it.id)) fail('StaleVersion', `item ${it.id} came onto track ${t.name} (${t.id}) since`, it.id)
        checkAccess({ expect: seen?.[it.id] }, it, actor, locks)
      }
      const beside = besideOf(s.tracks, i)
      for (const it of t.items) {
        note(s.id, it.id, { track: t.id, item: it })
        delete touched[it.id]
      }
      d.removeTrack(s.id, i)
      ctx.removedTracks.add(`${s.id}/${t.id}`)
      const { id, kind, name, muted, items: _items, ...set } = t
      const patch: TrackPatch = { ...(muted ? { muted } : {}), ...set }
      return [{ op: 'addTrack', sequence: s.id, kind, name, id, index: i, ...beside, ...(Object.keys(patch).length > 0 ? { patch } : {}) }]
    }
    case 'moveTrack': {
      const s = d.seq(op.sequence)
      const from = s.tracks.indexOf(d.track(s.id, op.track))
      need(op.index !== undefined, 'moveTrack needs an index')
      const beside = besideOf(s.tracks, from)
      const { tracks } = d.seqMut(s.id)
      const [t] = tracks.splice(from, 1)
      tracks.splice(trackPlace(tracks, op), 0, t!)
      return [{ op: 'moveTrack', sequence: s.id, track: t!.id, index: from, ...beside }]
    }
    case 'setTrack': {
      const s = d.seq(op.sequence)
      const t = d.track(s.id, op.track)
      const { next, back } = patchedTrack(t, op.patch)
      const sm = d.seqMut(s.id)
      sm.tracks[sm.tracks.indexOf(t)] = next
      return [{ op: 'setTrack', sequence: s.id, track: t.id, patch: back }]
    }
    case 'setMaster': {
      const s = d.seq(op.sequence)
      const v: unknown = op.volumeDb
      need(v === null || (v !== undefined && SequenceSchema.shape.masterDb.safeParse(v).success), `volumeDb must be a number of decibels from ${FADER_DB.min} to ${FADER_DB.max}, or null`)
      const old = s.masterDb ?? null
      const sm = d.seqMut(s.id)
      if (v === null || v === 0) delete sm.masterDb
      else sm.masterDb = v as number
      return [{ op: 'setMaster', sequence: s.id, volumeDb: old }]
    }
    case 'setLoudness': {
      const v: unknown = op.lufs
      need(v === null || (typeof v === 'number' && v >= LOUDNESS.min && v <= LOUDNESS.max), `lufs must be a number from ${LOUDNESS.min} to ${LOUDNESS.max}, or null`)
      const old = exportLoudness(d.project.settings)
      const { asMixed: _, ...rest } = d.project.settings
      d.projectMut().settings = v === null ? { ...rest, loudnessLufs: LOUDNESS.first, asMixed: true } : { ...rest, loudnessLufs: v as number }
      return [{ op: 'setLoudness', lufs: old }]
    }
    case 'addItem': {
      const s = d.seq(op.sequence)
      const t = d.track(s.id, op.track)
      checkTrackLock(t)
      need(isObj(op.item), 'addItem needs an item')
      const id = op.item.id ?? newId('i')
      need(isStr(id), 'item id must be a non-empty string')
      if (d.itemIdTaken(id)) fail('Invalid', `item id ${id} already exists`, id)
      const item = validItem(inStep({ ...op.item, id, version: 1 }), id)
      checkKind(item, t)
      checkSource(d, s.id, item)
      note(s.id, id, null)
      d.insertItem(s.id, t.id, item)
      touched[id] = 1
      return []
    }
    case 'restoreItems': {
      need(Array.isArray(op.items), 'restoreItems needs an items array')
      // Phase 1: check every target, then detach the ones that exist.
      const plan: Array<{ e: RestoreEntry; found: { track: Track; item: Item } | undefined }> = []
      const seen = new Set<string>()
      for (const e of op.items) {
        need(isObj(e) && isStr(e.id), 'restoreItems entries need an id')
        need(!seen.has(e.id), `item ${e.id} appears twice in restoreItems`, e.id)
        seen.add(e.id)
        need(e.expect === undefined || isInt(e.expect), 'expect must be an integer', e.id)
        const s = d.seq(e.sequence)
        const found = d.locate(s.id, e.id)
        if (found) {
          checkAccess(e, found.item, actor, locks)
          // A put without expect re-creates a deleted item; if the id exists again it is someone else's.
          if (e.expect === undefined && e.put !== undefined) {
            fail('StaleVersion', `item ${e.id} was re-created (version ${found.item.version}); it will not be overwritten`, e.id)
          }
        } else if (e.expect !== undefined) fail('NotFound', `item ${e.id} not found in sequence ${s.id}`, e.id)
        else need(e.put !== undefined, `item ${e.id} not found in sequence ${s.id}`, e.id)
        plan.push({ e, found })
      }
      for (const { e, found } of plan) {
        if (!found) continue
        note(e.sequence, e.id, { track: found.track.id, item: found.item })
        d.removeItem(e.sequence, found.track.id, found.item)
        delete touched[e.id]
      }
      // Phase 2: insert snapshots with server-computed versions (R14, R17).
      for (const { e, found } of plan) {
        if (!e.put) continue
        need(isObj(e.put) && isObj(e.put.item) && e.put.item.id === e.id, `restoreItems put for ${e.id} must carry item ${e.id}`, e.id)
        const t = d.track(e.sequence, e.put.track)
        const base = found ? found.item.version : e.put.item.version
        need(isInt(base), `item ${e.id} snapshot has no version`, e.id)
        const item = validItem({ ...e.put.item, version: base + 1 }, e.id)
        if (!found) {
          if (d.itemIdTaken(e.id)) fail('Invalid', `item id ${e.id} already exists`, e.id)
          note(e.sequence, e.id, null)
        }
        checkKind(item, t)
        // It was so before: an undo is not refused for a file that got shorter since.
        checkSource(d, e.sequence, item, Infinity)
        d.insertItem(e.sequence, t.id, item)
        touched[e.id] = item.version
      }
      return []
    }
    case 'moveItem': {
      const { track, item } = itemOp(d, op, actor, locks)
      need(isFrame(op.start), `start must be a non-negative integer frame`, item.id)
      const to = op.track === undefined ? track : d.track(op.sequence, op.track)
      checkTrackLock(to)
      replace(op.sequence, track, item, { ...item, start: op.start }, to.id)
      return []
    }
    case 'trimItem': {
      const { track, item } = itemOp(d, op, actor, locks)
      need(op.edge === 'start' || op.edge === 'end', `edge must be 'start' or 'end'`, item.id)
      need(isInt(op.to), `to must be an integer frame`, item.id)
      need(op.to >= 0, `cannot trim ${item.id} to frame ${op.to}: before the timeline start`, item.id)
      const end = itemEnd(item)
      // A clip with speed keeps its map: a trim changes its length, and a start trim the speed frames before its first
      // frame (`speedCut`), never its keys; `replace` then sets the range it shows.
      const sped = item.type === 'clip' && item.speed !== undefined
      let next: Item
      if (op.edge === 'start') {
        need(op.to < end, `trim would leave ${item.id} empty`, item.id)
        if (item.type === 'clip' && sped) next = withSpeedCut({ ...item, start: op.to, duration: end - op.to }, (item.speedCut ?? 0) + (op.to - item.start))
        else if (item.type === 'clip' || item.type === 'sequence') next = { ...item, start: op.to, in: item.in + (op.to - item.start) }
        else if (item.type === 'scene') next = withSceneIn({ ...item, start: op.to, duration: end - op.to }, (item.in ?? 0) + (op.to - item.start))
        else if (item.type === 'adjustment') next = withKeyIn({ ...item, start: op.to, duration: end - op.to }, (item.in ?? 0) + (op.to - item.start))
        else if (item.type === 'caption' && item.words) next = { ...item, start: op.to, duration: end - op.to, words: shiftWords(item.words, item.start - op.to) }
        else next = { ...item, start: op.to, duration: end - op.to }
      } else {
        need(op.to > item.start, `trim would leave ${item.id} empty`, item.id)
        if (item.type === 'clip' && sped) next = { ...item, duration: op.to - item.start }
        else if (item.type === 'clip' || item.type === 'sequence') next = { ...item, out: item.in + (op.to - item.start) }
        else next = { ...item, duration: op.to - item.start }
      }
      replace(op.sequence, track, item, next)
      return []
    }
    case 'splitItem': {
      const { track, item } = itemOp(d, op, actor, locks)
      need(isInt(op.at), `at must be an integer frame`, item.id)
      const end = itemEnd(item)
      need(op.at > item.start && op.at < end, `split point ${op.at} is not strictly inside ${item.id} [${item.start},${end})`, item.id)
      const rightId = op.rightId ?? newId('i')
      need(isStr(rightId), 'rightId must be a non-empty string', item.id)
      if (d.itemIdTaken(rightId)) fail('Invalid', `item id ${rightId} already exists`, rightId)
      // Subject on top: every copy of a clip that reaches past the split point is split too (or, starting at or after
      // it, moves to the new piece), so each piece keeps its copy. Its right half is named by copyRightId, so a replay
      // makes the same ids. A copy held by someone else refuses the split, as a speed edit's mirror does.
      const copies: ClipItem[] = []
      if (item.type === 'clip')
        for (const t of d.seq(op.sequence).tracks)
          for (const it of t.items)
            if (it.type === 'clip' && it.linkedTo === item.id && it.id !== item.id && itemEnd(it) > op.at) {
              checkTrackLock(t)
              copies.push(it)
            }
      for (const c of copies) checkAccess({}, c, actor, locks)
      for (const c of copies) {
        const id = copyRightId(rightId, c.id)
        if (c.start < op.at && d.itemIdTaken(id)) fail('Invalid', `item id ${id} already exists, so linked copy ${c.id} cannot be split with ${item.id}`, id)
      }
      const [left, right] = splitPieces(d.seq(op.sequence), item, op.at, rightId)
      replace(op.sequence, track, item, left)
      const r = validItem(inStep({ ...right, version: 1 }), rightId)
      note(op.sequence, rightId, null)
      d.insertItem(op.sequence, track.id, r)
      touched[rightId] = 1
      for (const c of copies) {
        const found = d.locate(op.sequence, c.id)!
        if (c.start >= op.at) {
          replace(op.sequence, found.track, c, { ...c, linkedTo: rightId })
          continue
        }
        const id = copyRightId(rightId, c.id)
        const [cl, cr] = splitPieces(d.seq(op.sequence), c, op.at, id)
        replace(op.sequence, found.track, c, cl)
        const ri = validItem(inStep({ ...cr, linkedTo: rightId, version: 1 }), id)
        note(op.sequence, id, null)
        d.insertItem(op.sequence, found.track.id, ri)
        touched[id] = 1
      }
      return []
    }
    case 'deleteItem': {
      const { track, item } = itemOp(d, op, actor, locks)
      note(op.sequence, item.id, { track: track.id, item })
      d.removeItem(op.sequence, track.id, item)
      delete touched[item.id]
      return []
    }
    case 'setItem': {
      const { track, item } = itemOp(d, op, actor, locks)
      need(isObj(op.patch), 'setItem needs a patch', item.id)
      const allowed: Record<Item['type'], readonly string[]> = {
        clip: ['volumeDb', 'transform', 'color', 'effects', 'mask', 'chroma', 'steady', 'shapes', 'asset', 'in', 'out', 'audio', 'linkedTo', 'link', 'sound', 'beats', ...EDGE_FIELDS, ...SOUND_FADES, ...SPEED_GROUP],
        scene: ['transform', 'props', 'in', 'shapes', ...EDGE_FIELDS],
        caption: ['text', 'style', 'look', 'words'],
        sequence: [],
        blur: ['region', 'kind', 'strength'],
        adjustment: ['color', 'effects', 'shapes'],
      }
      // A new source comes with its range (the old in/out mean nothing in another file).
      const sourceKeys = ['asset', 'in', 'out'].filter((k) => k in op.patch).length
      need(item.type !== 'clip' || sourceKeys === 0 || sourceKeys === 3, 'asset, in and out are set together', item.id)
      const next: Record<string, unknown> = { ...item }
      for (const [k, v] of Object.entries(op.patch)) {
        need(allowed[item.type].includes(k), `${k} cannot be set on a ${item.type} item`, item.id)
        if (k === 'transform') {
          need(isObj(v), 'transform patch must be an object', item.id)
          next.transform = { ...(item as { transform: Transform }).transform, ...v }
        } else if (k === 'color') {
          // An object merged shallowly into the current colour block: a null in it takes that field away (and the block
          // with its last one); null removes the block.
          if (v === null) delete next.color
          else {
            need(isObj(v), 'color patch must be an object or null', item.id)
            const merged = Object.entries({ ...(item as ClipItem | AdjustmentItem).color, ...v })
            const kept = merged.filter(([, x]) => x !== null)
            if (kept.length === 0 && merged.length > 0) delete next.color
            else next.color = Object.fromEntries(kept)
          }
        } else if (k === 'sound') {
          need(v === null || isObj(v), 'sound patch must be an object or null', item.id)
          const sound = v === null ? undefined : withSound((item as ClipItem).sound, v as Record<string, unknown>)
          if (sound === undefined) delete next.sound
          else next.sound = sound
        } else if (k === 'beats' && (v === null || v === false)) delete next.beats
        else if (k === 'shapes' && Array.isArray(v) && v.length === 0) delete next[k]
        else if (v === null && (k === 'mask' || k === 'chroma' || k === 'steady' || k === 'shapes' || k === 'look' || k === 'words' || k === 'linkedTo' || k === 'link' || (EDGE_FIELDS as readonly string[]).includes(k) || (SOUND_FADES as readonly string[]).includes(k) || (SPEED_GROUP as readonly string[]).includes(k))) delete next[k]
        // A scene's in point at its beginning is no in point (absent = 0).
        else if (item.type === 'scene' && k === 'in' && (v === 0 || v === null)) delete next[k]
        else next[k] = v
      }
      if (item.type === 'caption' && item.words && typeof op.patch.text === 'string' && !('words' in op.patch)) {
        const words = retext(item.words, op.patch.text, item.duration)
        if (words) next.words = words
        else delete next.words
      }
      // A line somebody rewrote or gave a look is theirs, no longer what the model wrote.
      if (item.type === 'caption' && ['text', 'style', 'look'].some((k) => k in op.patch)) delete next.heard
      if (isObj(op.patch.transition)) {
        const t = op.patch.transition as Transition
        need(t.to !== item.id, 'a transition leads to another item', item.id)
        const issue = isObj(t.settings) ? cutSettingsIssue(t.kind, t.settings) : null
        need(issue === null, `transition: ${issue}`, item.id)
      }
      if (item.type === 'clip') {
        const p = op.patch as Record<string, unknown>
        // Speed null takes the whole group off; the clip keeps the range it showed (`in`/`out`), ended at the next item on
        // its track when that is closer (no ripple: a lengthened clip ends at the next one). A linked copy follows the
        // original's new end by the mirror.
        if (p.speed === null) {
          need(SPEED_GROUP.every((k) => p[k] === undefined || p[k] === null), 'speed null removes speedFrom, speedCut and duration too: leave them out', item.id)
          for (const k of SPEED_GROUP) delete next[k]
          const room = item.type === 'clip' && item.speed !== undefined ? roomAfter(d.seq(op.sequence), item.id) : null
          if (item.type === 'clip' && room !== null && item.out - item.in > room) next.out = item.in + room
        }
        // A new source for a clip with speed: the map moves with the range (`speedFrom` by `in - old in`) unless the
        // patch sets `speedFrom` itself, and the range keeps its length (the map shows as many frames of it).
        if (sourceKeys === 3 && item.speedFrom !== undefined && next.speed !== undefined && !('speedFrom' in p)) {
          need(isInt(p.in) && isInt(p.out), 'in and out must be integer frames', item.id)
          need(p.out - p.in === item.out - item.in, `clip ${item.id} has speed: its new source range must keep its length (out - in = ${item.out - item.in})`, item.id)
          next.speedFrom = item.speedFrom + (p.in - item.in)
        }
        // A clip with speed shows the range its map gives: an in/out the map would overwrite is refused, not ignored.
        if (sourceKeys === 3 && next.speed !== undefined) {
          const shown = inStep(next)
          need(
            shown.in === p.in && shown.out === p.out,
            `clip ${item.id} has speed, so in and out are the range its speed shows (${String(shown.in)} to ${String(shown.out)} here), not ${String(p.in)} to ${String(p.out)}: leave speedFrom out to move the map with in`,
            item.id,
          )
        }
      }
      const changed = replace(op.sequence, track, item, next)
      // Subject on top: a copy follows its original's look, and its timing on a speed edit (not on a trim, a split or a
      // new source: the copy keeps its own asset and the frames it shows). The mirror is part of this edit, so a copy
      // held by someone else refuses the whole edit, exactly as editing that copy would.
      if (item.type === 'clip') {
        const look = LOOK_FIELDS.some((k) => k in op.patch)
        const hadOrHas = item.speed !== undefined || (changed as ClipItem).speed !== undefined
        // A new source (asset, in, out) is not a speed edit, even with speedFrom given (Remove object sends it).
        const speed = hadOrHas && sourceKeys !== 3 && SPEED_GROUP.some((k) => k in op.patch)
        if (look || speed) mirrorToCopies(ctx, op.sequence, changed as ClipItem, replace, { look, speed })
      }
      return []
    }
    case 'addMarker': {
      const s = d.seq(op.sequence)
      need(isObj(op.marker), 'addMarker needs a marker')
      const id = op.marker.id ?? newId('m')
      need(!s.markers.some((m) => m.id === id), `marker ${id} already exists`)
      const r = MarkerSchema.safeParse({ ...op.marker, id })
      if (!r.success) fail('Invalid', `marker: ${zodMessage(r.error)}`)
      const at = insertAt(op.index, s.markers.length)
      const sm = d.seqMut(s.id)
      sm.markers = inserted(sm.markers, at, r.data)
      return [{ op: 'removeMarker', sequence: s.id, marker: id }]
    }
    case 'setMarker': {
      const s = d.seq(op.sequence)
      const i = s.markers.findIndex((m) => m.id === op.marker)
      if (i < 0) fail('NotFound', `marker ${String(op.marker)} not found`)
      need(isObj(op.patch), 'setMarker needs a patch')
      const given = Object.entries(op.patch).filter(([, v]) => v !== undefined)
      need(given.length > 0, 'setMarker needs at least one field to set')
      const old = s.markers[i]!
      const next: Record<string, unknown> = { ...old }
      const back: Record<string, unknown> = {}
      for (const [k, v] of given) {
        need(k === 'at' || k === 'label' || k === 'kind' || k === 'color', `${k} cannot be set on a marker`)
        back[k] = old[k] ?? null
        if (k === 'color' && v === null) delete next[k]
        else next[k] = v
      }
      const r = MarkerSchema.safeParse(next)
      if (!r.success) fail('Invalid', `marker: ${zodMessage(r.error)}`)
      const sm = d.seqMut(s.id)
      sm.markers = sm.markers.map((m, j) => (j === i ? r.data : m))
      return [{ op: 'setMarker', sequence: s.id, marker: old.id, patch: back as MarkerPatch }]
    }
    case 'removeMarker': {
      const s = d.seq(op.sequence)
      const i = s.markers.findIndex((m) => m.id === op.marker)
      if (i < 0) fail('NotFound', `marker ${String(op.marker)} not found`)
      const m = s.markers[i]!
      const sm = d.seqMut(s.id)
      sm.markers = sm.markers.filter((_, j) => j !== i)
      return [{ op: 'addMarker', sequence: s.id, marker: m, index: i }]
    }
    case 'addComment': {
      const s = d.seq(op.sequence)
      need(isObj(op.comment), 'addComment needs a comment')
      const id = op.comment.id ?? newId('c')
      need(!s.comments.some((c) => c.id === id), `comment ${id} already exists`)
      const r = CommentSchema.safeParse({ ...op.comment, id })
      if (!r.success) fail('Invalid', `comment: ${zodMessage(r.error)}`)
      const at = insertAt(op.index, s.comments.length)
      const sm = d.seqMut(s.id)
      sm.comments = inserted(sm.comments, at, r.data)
      return [{ op: 'removeComment', sequence: s.id, comment: id }]
    }
    case 'removeComment': {
      const s = d.seq(op.sequence)
      const i = s.comments.findIndex((c) => c.id === op.comment)
      if (i < 0) fail('NotFound', `comment ${String(op.comment)} not found`)
      const c = s.comments[i]!
      const sm = d.seqMut(s.id)
      sm.comments = sm.comments.filter((_, j) => j !== i)
      return [{ op: 'addComment', sequence: s.id, comment: c, index: i }]
    }
    case 'setComment': {
      const s = d.seq(op.sequence)
      const i = s.comments.findIndex((c) => c.id === op.comment)
      if (i < 0) fail('NotFound', `comment ${String(op.comment)} not found`)
      need(isObj(op.patch), 'setComment needs a patch')
      const old = s.comments[i]!
      const back: Record<string, unknown> = {}
      for (const k of Object.keys(op.patch)) {
        need(k === 'at' || k === 'status' || k === 'resolution', `${k} cannot be set on a comment`)
        back[k] = old[k]
      }
      const r = CommentSchema.safeParse({ ...old, ...op.patch })
      if (!r.success) fail('Invalid', `comment: ${zodMessage(r.error)}`)
      const sm = d.seqMut(s.id)
      sm.comments = sm.comments.map((c, j) => (j === i ? r.data : c))
      return [{ op: 'setComment', sequence: s.id, comment: old.id, patch: back }]
    }
    case 'addAsset': {
      need(isObj(op.asset), 'addAsset needs an asset')
      const r = AssetSchema.safeParse(op.asset)
      if (!r.success) fail('Invalid', `asset: ${zodMessage(r.error)}`)
      need(!(r.data.id in d.project.assets), `asset ${r.data.id} already exists`)
      d.projectMut().assets[r.data.id] = r.data
      return [{ op: 'removeAsset', asset: r.data.id }]
    }
    case 'removeAsset': {
      const a = typeof op.asset === 'string' ? d.project.assets[op.asset] : undefined
      if (!a) fail('NotFound', `asset ${String(op.asset)} not found`)
      for (const s of d.sequences.values())
        for (const t of s.tracks)
          for (const it of t.items) {
            need(!(it.type === 'clip' && it.asset === a.id), `asset ${a.id} is used by item ${it.id}`, it.id)
            need(!(it.type === 'clip' && it.mask?.asset === a.id), `asset ${a.id} is the mask of item ${it.id}`, it.id)
          }
      delete d.projectMut().assets[a.id]
      return [{ op: 'addAsset', asset: a }]
    }
    case 'setAsset': {
      const old = typeof op.asset === 'string' ? d.project.assets[op.asset] : undefined
      if (!old) fail('NotFound', `asset ${String(op.asset)} not found`)
      need(isObj(op.patch), 'setAsset needs a patch')
      need(!('id' in op.patch), 'asset id cannot be changed')
      const next: Record<string, unknown> = { ...old }
      const back: Record<string, unknown> = {}
      for (const [k, v] of Object.entries(op.patch)) {
        // A null takes an optional field away; what the asset lacked is given back so.
        const optional = ASSET_OPTIONAL.includes(k)
        const was = (old as Record<string, unknown>)[k]
        back[k] = was === undefined && optional ? null : was
        if (v === undefined || (v === null && optional)) delete next[k]
        else next[k] = v
      }
      const r = AssetSchema.safeParse(next)
      if (!r.success) fail('Invalid', `asset: ${zodMessage(r.error)}`)
      d.projectMut().assets[old.id] = r.data
      return [{ op: 'setAsset', asset: old.id, patch: back as AssetPatch }]
    }
    case 'setLookPin': {
      need(isStr(op.look), 'setLookPin needs a look id')
      need(isObj(op.pin), 'setLookPin needs a pin')
      const r = LookPinSchema.safeParse(op.pin)
      if (!r.success) fail('Invalid', `pin: ${zodMessage(r.error)}`)
      const old = d.project.lookPins?.[op.look]
      d.lookPinsMut()[op.look] = r.data
      return [old ? { op: 'setLookPin', look: op.look, pin: old } : { op: 'removeLookPin', look: op.look }]
    }
    case 'removeLookPin': {
      need(isStr(op.look), 'removeLookPin needs a look id')
      const old = d.project.lookPins?.[op.look]
      if (!old) return []
      const pins = d.lookPinsMut()
      delete pins[op.look]
      if (Object.keys(pins).length === 0) delete d.projectMut().lookPins
      return [{ op: 'setLookPin', look: op.look, pin: old }]
    }
    case 'setTechniquePin': {
      need(isStr(op.technique), 'setTechniquePin needs a technique id')
      need(isObj(op.pin), 'setTechniquePin needs a pin')
      const r = TechniquePinSchema.safeParse(op.pin)
      if (!r.success) fail('Invalid', `pin: ${zodMessage(r.error)}`)
      const old = d.project.techniquePins?.[op.technique]
      d.techniquePinsMut()[op.technique] = r.data
      return [old ? { op: 'setTechniquePin', technique: op.technique, pin: old } : { op: 'removeTechniquePin', technique: op.technique }]
    }
    case 'removeTechniquePin': {
      need(isStr(op.technique), 'removeTechniquePin needs a technique id')
      const old = d.project.techniquePins?.[op.technique]
      if (!old) return []
      const pins = d.techniquePinsMut()
      delete pins[op.technique]
      if (Object.keys(pins).length === 0) delete d.projectMut().techniquePins
      return [{ op: 'setTechniquePin', technique: op.technique, pin: old }]
    }
    case 'setStylePin': {
      need(isStr(op.style), 'setStylePin needs a style id')
      const r = StylePinSchema.safeParse({ id: op.style, version: op.version })
      if (!r.success) fail('Invalid', `setStylePin: ${zodMessage(r.error)}`)
      const old: StylePin | undefined = d.project.stylePin
      d.projectMut().stylePin = r.data
      return [old ? { op: 'setStylePin', style: old.id, version: old.version } : { op: 'removeStylePin' }]
    }
    case 'editBins': {
      const r = BinEditSchema.safeParse(op)
      if (!r.success) fail('Invalid', `editBins: ${zodMessage(r.error)}`)
      const e = editBins(d.project.bins ?? [], r.data)
      if ('missing' in e) fail('NotFound', `folder ${e.missing} not found`)
      if (Object.keys(e.back).length === 0) return []
      if (e.bins.length) d.projectMut().bins = e.bins
      else delete d.projectMut().bins
      return [{ op: 'editBins', ...e.back }]
    }
    case 'setProject': {
      const issue = projectEditIssue(op)
      if (issue) fail('Invalid', issue)
      const old = d.project
      const to = { width: op.patch.width ?? old.width, height: op.patch.height ?? old.height }
      const fps = op.patch.fps ?? old.fps
      const back: ProjectPatch = {
        ...(to.width === old.width ? {} : { width: old.width }),
        ...(to.height === old.height ? {} : { height: old.height }),
        ...(fps === old.fps ? {} : { fps: old.fps }),
      }
      if (Object.keys(back).length === 0) return []
      const durations: Record<string, number> = {}
      if (fps !== old.fps) {
        need(nothingPlaced(d.sequences.values()), 'the frame rate can only change while the timeline is empty: every clip, marker and comment sits on a frame number')
        for (const [id, a] of Object.entries(old.assets)) {
          const n = op.durations?.[id] ?? recount(a.durationFrames, old.fps, fps)
          if (n === a.durationFrames) continue
          durations[id] = a.durationFrames
          d.projectMut().assets[id] = { ...a, durationFrames: n }
        }
      }
      const resized = to.width !== old.width || to.height !== old.height
      const looks: Op[] = []
      if (resized) {
        if (!op.asIs) looks.push(...resize(new Map([...d.sequences].filter(([, s]) => !s.size)), old, to, op.pictures))
        // One whose own size is now the project's has none of its own any more.
        for (const s of [...d.sequences.values()])
          if (s.size && sameSize(s.size, to)) {
            delete d.seqMut(s.id).size
            looks.push({ op: 'setSequence', sequence: s.id, patch: { size: s.size }, asIs: true })
          }
      }
      Object.assign(d.projectMut(), to, { fps })
      return [{ op: 'setProject', patch: back, ...(resized ? { asIs: true as const } : {}), ...(Object.keys(durations).length > 0 ? { durations } : {}) }, ...looks]
    }
    case 'removeStylePin': {
      const old: StylePin | undefined = d.project.stylePin
      if (!old) return []
      delete d.projectMut().stylePin
      return [{ op: 'setStylePin', style: old.id, version: old.version }]
    }
    case 'addSequence': {
      need(isObj(op.sequence), 'addSequence needs a sequence')
      const r = SequenceSchema.safeParse(op.sequence)
      if (!r.success) fail('Invalid', `sequence: ${zodMessage(r.error)}`)
      const seq = r.data
      need(!d.sequences.has(seq.id), `sequence ${seq.id} already exists`)
      if (seq.size && sameSize(seq.size, d.project)) delete seq.size
      const at = insertAt(op.index, d.project.sequenceIds.length)
      d.sequences.set(seq.id, { ...seq, tracks: seq.tracks.map((t) => ({ ...t, items: [] })) })
      d.markDirty(seq.id)
      // Insert items through the normal path so overlap, id and source rules hold.
      for (const t of seq.tracks) for (const it of t.items) {
        if (d.itemIdTaken(it.id)) fail('Invalid', `item id ${it.id} already exists`, it.id)
        checkKind(it, t)
        checkSource(d, seq.id, it)
        d.insertItem(seq.id, t.id, it)
      }
      d.projectMut().sequenceIds.splice(at, 0, seq.id)
      if (op.main) d.projectMut().mainSequence = seq.id
      return [{ op: 'removeSequence', sequence: seq.id }]
    }
    case 'setSequence': {
      const s = d.seq(op.sequence)
      need(isObj(op.patch), 'setSequence needs a patch')
      const given = Object.entries(op.patch).filter(([, v]) => v !== undefined)
      need(given.length > 0, 'setSequence needs at least one field to set')
      need(op.asIs === undefined || typeof op.asIs === 'boolean', 'asIs must be true or false')
      for (const [k, v] of given) {
        need(k === 'name' || k === 'size', `${k} cannot be set on a sequence`)
        if (k === 'name') need(typeof v === 'string' && v.trim() !== '', 'a sequence needs a name')
        else if (v !== null) {
          need(isObj(v) && Object.keys(v).every((x) => x === 'width' || x === 'height'), 'size must be a width and a height, or null for the project\'s')
          for (const side of ['width', 'height'] as const) {
            const issue = sideIssue(side, v[side], op.asIs === true)
            if (issue) fail('Invalid', issue)
          }
        }
      }
      const inverse: Op[] = []
      if (op.patch.name !== undefined) {
        inverse.push({ op: 'setSequence', sequence: s.id, patch: { name: s.name } })
        d.seqMut(s.id).name = op.patch.name
      }
      if (op.patch.size === undefined) return inverse
      const issue = picturesIssue(op.pictures)
      if (issue) fail('Invalid', issue)
      const own = (size: FrameSize | null | undefined) => (size && !sameSize(size, d.project) ? { width: size.width, height: size.height } : undefined)
      const setSize = (id: string, size: FrameSize | undefined) => {
        const sm = d.seqMut(id)
        const was = sm.size
        if (size) sm.size = size
        else delete sm.size
        inverse.push({ op: 'setSequence', sequence: id, patch: { size: was ?? null }, asIs: true })
      }
      if (op.asIs) {
        setSize(s.id, own(op.patch.size))
        return inverse
      }
      const from = frameOf(d.project, s)
      const to = own(op.patch.size)
      const next = frameOf(d.project, { size: to })
      if (sameSize(from, next)) return inverse
      const group = oneSize(d.sequences, s.id)
      const looks = resize(group, from, next, op.pictures)
      for (const id of group.keys()) setSize(id, to)
      return [...inverse, ...looks]
    }
    case 'removeSequence': {
      const s = d.seq(op.sequence)
      const main = s.id === d.project.mainSequence
      const next = d.project.sequenceIds.find((id) => id !== s.id && d.sequences.has(id))
      need(next !== undefined, 'the last sequence cannot be removed')
      const i = d.project.sequenceIds.indexOf(s.id)
      for (const other of d.sequences.values())
        for (const t of other.tracks)
          for (const it of t.items) need(!(it.type === 'sequence' && it.sequence === s.id), `sequence ${s.id} is used by item ${it.id}`, it.id)
      for (const t of s.tracks) for (const it of t.items) checkAccess({}, it, actor, locks)
      // Its items go like a removed track's: undo brings them back as items (R14), after the sequence itself.
      for (const t of s.tracks)
        for (const it of t.items) {
          note(s.id, it.id, { track: t.id, item: it })
          delete touched[it.id]
        }
      d.removeSequence(s.id)
      d.projectMut().sequenceIds.splice(i, 1)
      if (main) d.projectMut().mainSequence = next
      return [{ op: 'addSequence', sequence: { ...s, tracks: s.tracks.map((t) => ({ ...t, items: [] })) }, index: i, ...(main ? { main: true as const } : {}) }]
    }
    default:
      fail('Invalid', `unknown op ${String((op as { op?: unknown }).op)}`)
  }
}

/**
 * `ops` with the ids `applyOps` would make filled in (addTrack `id`, addItem `item.id`, splitItem `rightId`, addMarker
 * `marker.id`, addComment `comment.id`), so every copy that replays the batch (this window, the core, a redo) makes
 * the same things. Given ids and malformed ops are left as they are; `ops` itself is not changed.
 */
export function withIds(ops: Op[]): Op[] {
  const empty = (v: unknown) => v === undefined || v === null
  const inner = (o: object | null | undefined, key: string, prefix: string) =>
    o && typeof o === 'object' && !Array.isArray(o) && empty((o as Record<string, unknown>)[key]) ? { ...o, [key]: newId(prefix) } : o
  return ops.map((op): Op => {
    if (!op || typeof op !== 'object') return op
    switch (op.op) {
      case 'addTrack':
        return empty(op.id) ? { ...op, id: newId('t') } : op
      case 'addItem':
        return { ...op, item: inner(op.item, 'id', 'i') as NewItem }
      case 'splitItem':
        return empty(op.rightId) ? { ...op, rightId: newId('i') } : op
      case 'addMarker':
        return { ...op, marker: inner(op.marker, 'id', 'm') as typeof op.marker }
      case 'addComment':
        return { ...op, comment: inner(op.comment, 'id', 'c') as typeof op.comment }
      default:
        return op
    }
  })
}

/**
 * Applies a batch of ops all-or-nothing. Never mutates `state`: touched sequences, track item
 * arrays and the project are structurally copied; everything else is shared.
 */
export function applyOps(state: OpState, ops: Op[], actor: Actor, locks: Locks): ApplyResult {
  const ctx: Ctx = { d: new Draft(state), actor, locks, touched: {}, log: new Map(), removedTracks: new Set() }
  const inverses: Op[][] = []
  for (let i = 0; i < ops.length; i++) {
    try {
      inverses.push(applyOne(ctx, ops[i]!))
    } catch (e) {
      if (e instanceof OpFailure) return { ok: false, error: { ...e.error, message: `op ${i} (${opName(ops[i])}): ${e.error.message}` } }
      // Malformed input that slipped past the explicit checks must not escape as a crash.
      return { ok: false, error: { code: 'Invalid', message: `op ${i} (${opName(ops[i])}): ${e instanceof Error ? e.message : String(e)}` } }
    }
  }
  settleHeard(ctx, ops)
  const { d, touched } = ctx
  return { ok: true, state: { project: d.project, sequences: d.sequences }, inverse: buildInverse(ctx, inverses), touched, dirtySequences: d.dirty }
}

/** A line from speech is somebody's own once a batch that touches nothing but captions moves, trims or splits it: `heard`
 *  comes off. Along with clips (a cut, a gap closed, a clip dragged with its captions) it only follows them, and an undo
 *  brings a line back as it was. Rust `settle_heard`. */
function settleHeard({ d, log }: Ctx, ops: readonly Op[]): void {
  if (ops.some((o) => o.op === 'restoreItems')) return
  const now = [...log].map(([id, e]) => ({ sequence: e.sequence, before: e.before?.item, at: d.sequences.has(e.sequence) ? d.locate(e.sequence, id) : undefined }))
  if (now.some(({ before, at }) => (at?.item ?? before ?? { type: 'caption' }).type !== 'caption')) return
  const split = ops.some((o) => o.op === 'splitItem')
  for (const { sequence, before, at } of now) {
    if (at?.item.type !== 'caption' || at.item.heard === undefined) continue
    const c = at.item
    if (before?.type === 'caption' ? before.start === c.start && before.duration === c.duration && before.text === c.text : !split) continue
    const { heard: _, ...own } = c
    d.removeItem(sequence, at.track.id, c)
    d.insertItem(sequence, at.track.id, own)
  }
}

/** Inverses that take away context items may depend on; they must run after items are restored. */
const REMOVES_CONTEXT = new Set<Op['op']>(['removeTrack', 'removeAsset', 'removeSequence'])

/**
 * Which side of an undo's single `restoreItems` a non-item inverse op belongs on: ops that take
 * away context items may sit on ('after') run once items are restored, the rest ('before') first.
 * Inverses of tracks, markers, comments and sequences carry their original `index`, so each phase
 * stays exact as long as it keeps reverse chronological order: `index` on add ops (R19) is internal,
 * so a batch's own additions sit at the end, after the positions its removals recorded, until the
 * batch moves them, and undoing that move (a 'before' op too) puts them back there first. Edits by
 * others in between may move or remove tracks: those inverses also name the tracks beside theirs (Beside).
 */
export function inversePhase(op: Op): 'before' | 'after' {
  return REMOVES_CONTEXT.has(op.op) ? 'after' : 'before'
}

/**
 * The batch inverse, in three phases:
 *  1. reversed inverses that bring context back (tracks, assets, sequences, markers, comments);
 *  2. one coalesced `restoreItems`: each touched item goes back to its pre-batch snapshot with
 *     `expect` = its version after the batch; items the batch created are deleted;
 *  3. reversed inverses that remove context the batch added (tracks, assets, sequences).
 * Coalescing per item keeps `expect` correct when the batch touched an item several times
 * (versions are monotonic, R14), and the atomic restore avoids transient overlaps.
 */
function buildInverse(ctx: Ctx, inverses: Op[][]): Op[] {
  const before: Op[] = []
  const after: Op[] = []
  for (let i = inverses.length - 1; i >= 0; i--) {
    for (const op of inverses[i]!) (inversePhase(op) === 'after' ? after : before).push(op)
  }
  const entries: RestoreEntry[] = []
  for (const [id, { sequence, before: snap }] of ctx.log) {
    const final = ctx.touched[id]
    if (snap === null && final === undefined) continue // created and deleted within the batch
    const e: RestoreEntry = { sequence, id }
    if (final !== undefined) e.expect = final
    if (snap) e.put = snap
    entries.push(e)
  }
  return entries.length ? [...before, { op: 'restoreItems', items: entries }, ...after] : [...before, ...after]
}

function opName(op: unknown): string {
  return isObj(op) && typeof op.op === 'string' ? op.op : 'unknown'
}
