// Several clips chosen: a change made in the inspector goes on all of them that have the field, in one edit. The one
// shown is the first chosen (the lead); a typed value is set on the others, a drag moves them by the same amount, each
// from its own value.
import { itemEnd, type Asset, type Item, type Keyed, type Op, type Sequence, type Track } from '@ovs/project'
import { addKeyAt, isKeyed, removeKeyAt, setKeyAt, valueAt } from '@ovs/project/keys'
import { PICK_DEFAULTS } from '@ovs/project/pick'
import { itemKeyFrame, itemTimelineFrame } from '@ovs/project/resolve'
import { NEUTRAL } from '@ovs/project/values'
import { useStudio, type StudioState } from '../store'

/** How a value was changed: typed or picked, dragged, its key put or taken, or taken away. `f`: the lead's key time. */
export type How = 'set' | 'by' | 'key' | 'clear'
export type Change = { f: number; how: How }
type Range = readonly [number, number]

const near = (a: number, b: number): boolean => Math.abs(a - b) < 1e-6
/** Sums of decimals: 0.1 + 0.2 is 0.3. */
const round = (v: number): number => Math.round(v * 1e6) / 1e6 || 0

/** What `was` turning into `now` on the lead makes of `theirs`. `at`: their key time under the playhead, null when it is
 *  not on them. A keyed value away from the playhead is left as it is when one is typed, and moved whole by a drag. */
export function spread(was: Keyed, now: Keyed, { f, how }: Change, theirs: Keyed, at: number | null, [lo, hi]: Range = [-Infinity, Infinity]): Keyed {
  const held = (v: number) => Math.min(hi, Math.max(lo, round(v)))
  if (how === 'key') {
    if (at === null) return theirs
    const on = isKeyed(now) && now.keys.some((k) => k.f === f)
    const has = isKeyed(theirs) && theirs.keys.some((k) => k.f === at)
    return on === has ? theirs : on ? addKeyAt(theirs, at) : removeKeyAt(theirs, at)
  }
  const to = valueAt(now, f)
  if (how === 'by') {
    const d = to - valueAt(was, f)
    if (!isKeyed(theirs)) return held(theirs + d)
    if (at === null) return { keys: theirs.keys.map((k) => ({ ...k, v: held(k.v + d) })) }
    return setKeyAt(theirs, at, held(valueAt(theirs, at) + d))
  }
  if (!isKeyed(theirs)) return held(to)
  return at === null ? theirs : setKeyAt(theirs, at, held(to))
}

// ---- who is chosen ------------------------------------------------------------------------------------------------

export interface Chosen {
  track: Track
  item: Item
  asset?: Asset
  /** A picture to place (a clip of a video or an image, a scene). */
  picture: boolean
  /** Colour and effects. */
  looks: boolean
  /** Heard: a sound, or a video whose sound was not taken off. */
  sound: boolean
}
const NONE: Chosen[] = []
let last: { project: unknown; seq: Sequence; selection: string[]; is: Chosen[] } | null = null

/** The chosen items a change can go on, the lead first: not those of a locked track, nor a copy that follows another
 *  chosen one by itself (Subject on top). */
export function chosenOf(s: Pick<StudioState, 'project' | 'sequences' | 'currentSequence' | 'selection'>): Chosen[] {
  const { project, selection } = s
  const seq = s.currentSequence ? s.sequences.get(s.currentSequence) : undefined
  if (!project || !seq || selection.length === 0) return NONE
  if (last && last.project === project && last.seq === seq && last.selection === selection) return last.is
  const want = new Set(selection)
  const found = new Map<string, Chosen>()
  for (const track of seq.tracks)
    for (const item of track.items) {
      if (!want.has(item.id)) continue
      const lead = item.id === selection[0]
      if (!lead && (track.locked || (item.type === 'clip' && item.linkedTo !== undefined && item.linkedTo !== item.id && want.has(item.linkedTo)))) continue
      const asset = item.type === 'clip' ? project.assets[item.asset] : undefined
      const seen = asset !== undefined && asset.kind !== 'audio' && track.kind !== 'audio'
      found.set(item.id, {
        track,
        item,
        ...(asset ? { asset } : {}),
        picture: item.type === 'scene' || seen,
        looks: item.type === 'adjustment' || seen,
        sound: item.type === 'clip' && item.audio !== false && asset !== undefined && asset.kind !== 'image' && asset.hasAudio,
      })
    }
  last = { project, seq, selection, is: selection.flatMap((id) => found.get(id) ?? []) }
  return last.is
}

/** The chosen ones but `lead`, that `takes` keeps. */
export const othersOf = (s: Parameters<typeof chosenOf>[0], lead: string, takes: (c: Chosen) => boolean): Chosen[] => {
  const all = chosenOf(s)
  return all.length < 2 ? NONE : all.filter((c) => c.item.id !== lead && takes(c))
}
export function useChosen(): Chosen[] {
  const project = useStudio((s) => s.project)
  const sequences = useStudio((s) => s.sequences)
  const currentSequence = useStudio((s) => s.currentSequence)
  const selection = useStudio((s) => s.selection)
  return chosenOf({ project, sequences, currentSequence, selection })
}

// ---- their fields -------------------------------------------------------------------------------------------------

type Fields = Record<string, unknown>
const LIMITS: Record<string, Range> = {
  opacity: [0, 1], cropLeft: [0, 1], cropRight: [0, 1], cropTop: [0, 1], cropBottom: [0, 1],
  scale: [0, Infinity], scaleX: [0, Infinity], scaleY: [0, Infinity], volumeDb: [-60, 12],
  exposure: [-3, 3], contrast: [-1, 1], saturation: [-1, 1], temperature: [-1, 1], vibrance: [-1, 1],
  pan: [-1, 1], low: [-12, 12], mid: [-12, 12], high: [-12, 12], even: [0, 1], clarity: [0, 1], denoise: [0, 1],
  lutStrength: [0, 1], pickRange: [0, 1], pickEdge: [0, 1],
}
const limitOf = (block: string, name: string): Range | undefined => LIMITS[name] ?? (block === 'color' ? [-1, 1] : undefined)
const START: Fields = { ...NEUTRAL, lutStrength: 1, pickRange: PICK_DEFAULTS.range, pickEdge: PICK_DEFAULTS.edge }
/** What a field counts as while it is not there. */
export const startOf = (name: string): number => (typeof START[name] === 'number' ? (START[name] as number) : 0)
/** What of a colour block is no number. */
const PLAIN = ['lut', 'pick', 'pickInvert', 'curve', 'curveR', 'curveG', 'curveB']
const isNumber = (v: unknown): v is Keyed => typeof v === 'number' || (typeof v === 'object' && v !== null && 'keys' in v)
/** A part of another setting: how much of a LUT there is to show, how near the one colour. */
const needs = (name: string): string | null => (name === 'lutStrength' ? 'lut' : name === 'pickRange' || name === 'pickEdge' || name === 'pickInvert' ? 'pick' : null)

/** Its key time under the playhead, or null. */
export const keyAt = (item: Item, playhead: number): number | null => (playhead >= item.start && playhead < itemEnd(item) ? itemKeyFrame(item, playhead - item.start) : null)

const fieldOf = (item: Item, block: string, name: string): unknown => {
  const it = item as unknown as Fields
  return block === '' ? it[name] : (it[block] as Fields | undefined)?.[name]
}

/** Whether one of them shows another value than the lead's `shown`: each at the playhead, or at its end nearest to it. */
export function differs(shown: number, others: readonly Chosen[], block: 'transform' | 'color' | 'sound' | '', name: string, playhead: number): boolean {
  return others.some(({ item }) => {
    const need = block === 'color' ? needs(name) : null
    if (need !== null && fieldOf(item, block, need) === undefined) return false
    const v = fieldOf(item, block, name) ?? startOf(name)
    if (!isNumber(v)) return true
    const f = itemKeyFrame(item, Math.min(itemEnd(item) - item.start - 1, Math.max(0, playhead - item.start)))
    return !near(valueAt(v, f), shown)
  })
}

/** The frame of the sequence a change of the lead was made at. */
function momentOf(lead: Item, f: number, playhead: number): number {
  return itemKeyFrame(lead, playhead - lead.start) === f ? playhead : (itemTimelineFrame(lead, f) ?? playhead)
}

/** One item's own patch for a change of the lead: `patch` is the lead's (a transform, colour or sound block, the volume). */
function patchFor(lead: Item, patch: Fields, change: Change, item: Item, moment: number): Fields {
  const at = keyAt(item, moment)
  const one = (block: string, name: string, now: unknown, whole: Fields): unknown => {
    const mine = fieldOf(item, block, name)
    const need = block === 'color' ? needs(name) : null
    if (need !== null && fieldOf(item, block, need) === undefined && whole[need] == null) return undefined
    const was = fieldOf(lead, block, name)
    const number = isNumber(now) || (now === null && block === 'color' && !PLAIN.includes(name))
    if (change.how === 'clear' || !number) return now === null && mine === undefined ? undefined : now
    const start = startOf(name)
    const from = isNumber(was) ? was : start
    const next = spread(from, isNumber(now) ? now : start, change, isNumber(mine) ? mine : start, at, limitOf(block, name))
    // A value of a colour block that says nothing is not kept.
    return block === 'color' && next === start && need === null ? (mine === undefined ? undefined : null) : next
  }
  const out: Fields = {}
  for (const [k, v] of Object.entries(patch)) {
    if (k !== 'transform' && k !== 'color' && k !== 'sound') {
      const next = one('', k, v, patch)
      if (next !== undefined) out[k] = next
      continue
    }
    const inner = Object.entries(v as Fields).flatMap(([n, x]) => {
      const next = one(k, n, x, v as Fields)
      return next === undefined ? [] : [[n, next] as const]
    })
    if (inner.length > 0) out[k] = Object.fromEntries(inner)
  }
  return out
}

export const setItemOp = (seq: string, item: Item, patch: Fields): Op => ({ op: 'setItem', sequence: seq, item: item.id, patch, expect: item.version }) as Op

/** The lead's change and the same on the others, as they are now. */
export function togetherOps(seq: string, lead: Item, patch: Fields, change: Change, others: readonly Chosen[]): Op[] {
  const moment = momentOf(lead, change.f, useStudio.getState().playhead)
  return [
    setItemOp(seq, lead, patch),
    ...others.flatMap(({ item }) => {
      const theirs = patchFor(lead, patch, change, item, moment)
      return Object.keys(theirs).length ? [setItemOp(seq, item, theirs)] : []
    }),
  ]
}
