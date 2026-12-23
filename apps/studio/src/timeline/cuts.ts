// Transitions and fades on the timeline: which cuts there are, what the pointer finds of them, what a drag of one does,
// and the edits. The pure parts take a sequence; the commands at the end act on the one shown. Drawing: drawCuts.ts.
//
// A transition belongs to the item before its cut (`transition`, @ovs/project schema.ts), so it is known by that item's
// id: `cuts` in the store are the chosen ones.
import { itemEnd, type Item, type Op, type Sequence, type Track, type Transition } from '@ovs/project'
import { canCut, CUT_SETTINGS, framesBefore, heldFrames, isCutKind, sequenceEdges, trackCuts, type Cut, type CutItem, type CutSettings, type Edges } from '@ovs/project/cuts'
import { t } from '../i18n'
import { readKept, writeKept } from '../kept'
import { useStudio, type StudioState } from '../store'
import { plainError } from '../errors'
import { applyPlan, canEdit, note, sequenceShown } from './act'
import { bringCutPage, isElsewhere } from './cutPages'
import { STRIP_H, STRIP_ONLY_H } from './draw'
import { selectIds } from './edits'
import { EDGE_PX, frameAt, rowAtY, rowY, visibleRange, xOf, type View } from './hitTest'
import type { Row } from './rows'
import { shortTime } from './time'

/** A place where two neighbours touch and a transition could stand (or stands: `on`). */
export interface Joint {
  from: CutItem
  to: CutItem
  track: Track
  at: number
  on?: Transition
}

export function jointsOf(track: Track): Joint[] {
  const out: Joint[] = []
  for (let i = 0; i + 1 < track.items.length; i++) {
    const [from, to] = [track.items[i]!, track.items[i + 1]!]
    if (!canCut(track, from) || !canCut(track, to) || itemEnd(from) !== to.start) continue
    out.push({ from, to, track, at: to.start, ...(from.transition?.to === to.id ? { on: from.transition } : {}) })
  }
  return out
}

const cutsBy = new WeakMap<Track, Map<string, Cut>>()
/** The transitions of a track that play, by the id of the item before the cut (kept for each track object). */
export function cutsOn(track: Track): Map<string, Cut> {
  let m = cutsBy.get(track)
  if (!m) cutsBy.set(track, (m = trackCuts(track)))
  return m
}
const edgesBy = new WeakMap<Sequence, Map<string, Edges>>()
export function edgesOn(seq: Sequence): Map<string, Edges> {
  let m = edgesBy.get(seq)
  if (!m) edgesBy.set(seq, (m = sequenceEdges(seq)))
  return m
}

/** Where a transition stands on its cut; on the middle is the usual one, which is not written. */
export type Place = 'start' | 'center' | 'end'
const alignOf = (p: Place): Transition['align'] => (p === 'center' ? undefined : p)
/** What an edit of a transition may change; what is the usual (on the middle, with its sound) is taken out of the file. */
export type CutPatch = Partial<Pick<Transition, 'kind' | 'length' | 'settings'>> & { align?: Place; sound?: boolean }

/** The chosen transitions that are still there. */
export function chosenCuts(s: Pick<StudioState, 'cuts' | 'currentSequence' | 'sequences'>): Cut[] {
  if (!s.cuts.length) return []
  const seq = sequenceShown(s)
  return seq ? seq.tracks.flatMap((track) => s.cuts.flatMap((id) => cutsOn(track).get(id) ?? [])) : []
}

// ---------------------------------------------------------------------------------------------------------------
// The default transition

const DEFAULT_KEY = 'ovs.cuts.default'
/** How long a new one is, in seconds: the quick ones read as one movement only when they are short. */
const SECONDS: Record<string, number> = { push: 0.7, zoom: 0.6, whip: 0.5 }
export type CutChoice = { kind: string; settings?: CutSettings }

export function defaultCut(): CutChoice {
  try {
    const v = JSON.parse(readKept(DEFAULT_KEY) || 'null') as CutChoice | null
    if (v && typeof v.kind === 'string' && v.kind) return v
  } catch {
    /* not ours: the usual one */
  }
  return { kind: 'dissolve' }
}
export const setDefaultCut = (c: CutChoice): void => writeKept(DEFAULT_KEY, JSON.stringify(c))

/** The length a new transition gets on a joint: the kind's usual one, no longer than the shorter of the two. */
export function newLength(kind: string, fps: number, j: Pick<Joint, 'from' | 'to'>): number {
  const len = (i: Item) => itemEnd(i) - i.start
  return Math.max(1, Math.min(Math.round((SECONDS[kind] ?? 1) * fps), len(j.from), len(j.to)))
}

// ---------------------------------------------------------------------------------------------------------------
// Edits

const setItem = (seq: Sequence, item: Item, patch: object): Op => ({ op: 'setItem', sequence: seq.id, item: item.id, patch, expect: item.version }) as Op

/** The joints that go with `j` while linking is on: where the sound of both clips is on a track of its own. */
function withPartners(seq: Sequence, j: Joint, linking: boolean): Joint[] {
  if (!linking) return [j]
  const [from, to] = [new Set(selectIds(seq, [j.from.id], true)), new Set(selectIds(seq, [j.to.id], true))]
  return [j, ...seq.tracks.flatMap((track) => (track === j.track ? [] : jointsOf(track).filter((k) => k.at === j.at && from.has(k.from.id) && to.has(k.to.id))))]
}

/** Puts a transition on each joint: a joint that has one keeps its length, its place and its sound. Locked tracks are left. */
export function putCutOps(seq: Sequence, joints: readonly Joint[], c: CutChoice, fps: number, linking: boolean): Op[] {
  const done = new Set<string>()
  const ops: Op[] = []
  for (const j of joints)
    for (const k of withPartners(seq, j, linking)) {
      if (done.has(k.from.id) || k.track.locked) continue
      done.add(k.from.id)
      // A sound track has no pictures to push or wipe: there it is a crossfade.
      const kind = k.track.kind === 'audio' ? 'dissolve' : c.kind
      const settings = kind === c.kind && c.settings && Object.keys(c.settings).length ? { settings: c.settings } : {}
      const { settings: _was, ...kept } = k.on ?? { to: k.to.id, length: newLength(c.kind, fps, k) }
      ops.push(setItem(seq, k.from, { transition: { ...kept, kind, ...settings } }))
    }
  return ops
}

/** Changes the transition after each of `ids` (and of its partner's sound, for what they share). `null` takes it away. */
export function changeCutOps(seq: Sequence, ids: readonly string[], patch: CutPatch | null, linking: boolean): Op[] {
  const done = new Set<string>()
  const ops: Op[] = []
  for (const track of seq.tracks)
    for (const j of jointsOf(track)) {
      if (!ids.includes(j.from.id) || !j.on) continue
      for (const k of withPartners(seq, j, linking)) {
        if (done.has(k.from.id) || k.track.locked || !k.on) continue
        done.add(k.from.id)
        if (patch === null) {
          ops.push(setItem(seq, k.from, { transition: null }))
          continue
        }
        const own: CutPatch = k === j ? patch : { ...(patch.length !== undefined ? { length: patch.length } : {}), ...(patch.align ? { align: patch.align } : {}) }
        if (!Object.keys(own).length) continue
        const next = { ...k.on, ...own } as Record<string, unknown>
        // An absent field is the usual one: nothing is written for it.
        for (const key of Object.keys(next)) if (next[key] === undefined) delete next[key]
        if (next.align === 'center') delete next.align
        if (next.sound === true) delete next.sound
        if (next.settings && !Object.keys(next.settings as object).length) delete next.settings
        ops.push(setItem(seq, k.from, { transition: next }))
      }
    }
  return ops
}

/** Sets a fade of `ids`, each at most as long as its clip; 0 takes it away. With linking on, the partner that begins (or
 *  ends) on the same frame fades with it. */
export function fadeOps(seq: Sequence, id: string, edge: 'start' | 'end', frames: number, linking: boolean): Op[] {
  const items = seq.tracks.flatMap((track) => track.items.flatMap((item) => (canCut(track, item) ? [{ track, item }] : [])))
  const held = items.find((x) => x.item.id === id)?.item
  if (!held) return []
  const own = new Set(selectIds(seq, [id], linking))
  const side = (i: Item) => (edge === 'start' ? i.start : itemEnd(i))
  const field = edge === 'start' ? 'fadeIn' : 'fadeOut'
  return items.flatMap(({ track, item }) => {
    if (!own.has(item.id) || track.locked || side(item) !== side(held)) return []
    const n = Math.min(Math.max(0, Math.round(frames)), itemEnd(item) - item.start)
    return (item[field] ?? 0) === n ? [] : [setItem(seq, item, { [field]: n || null })]
  })
}

/** The joints an edit without a place means: the chosen transitions, else those between chosen neighbours, else the chosen
 *  clip's nearer end, else the joint nearest the playhead (pictures before sounds). */
export function jointsMeant(seq: Sequence, s: Pick<StudioState, 'cuts' | 'selection' | 'playhead'>): Joint[] {
  const all = seq.tracks.filter((x) => !x.locked).flatMap(jointsOf)
  const on = all.filter((j) => s.cuts.includes(j.from.id))
  if (on.length) return on
  const want = new Set(s.selection)
  const between = all.filter((j) => want.has(j.from.id) && want.has(j.to.id))
  if (between.length) return between
  const near = (list: readonly Joint[]): Joint[] => list.reduce<Joint[]>((best, j) => (best[0] && Math.abs(best[0].at - s.playhead) <= Math.abs(j.at - s.playhead) ? best : [j]), [])
  if (want.size) return near(all.filter((j) => want.has(j.from.id) || want.has(j.to.id)))
  const seen = all.filter((j) => j.track.kind === 'video')
  return near(seen.length ? seen : all)
}

// ---------------------------------------------------------------------------------------------------------------
// The pointer

/** Transitions narrower than this are drawn and not picked: the clips' own edges are there. */
export const CUT_MIN_PX = 8
const CUT_EDGE_PX = 5
/** A clip narrower than this has no fade handles. */
export const FADE_MIN_PX = 44
/** How far a handle of no fade stands inside the clip's edge, and how far off it is still caught. */
export const FADE_IN_PX = 9
const FADE_CATCH_PX = 6

export type CutPress =
  | { on: 'cut'; part: 'start' | 'end' | 'body'; cut: Cut; track: number }
  | { on: 'fade'; edge: 'start' | 'end'; item: CutItem; track: number }

/** Where a fade's handle stands: at the fade's inner end, a little inside the clip for none. */
export function fadeHandleX(view: View, item: Item, edge: 'start' | 'end', frames: number): number {
  const [l, r] = [xOf(view, item.start), xOf(view, itemEnd(item))]
  const off = Math.min(r - l - FADE_IN_PX, Math.max(FADE_IN_PX, frames / view.framesPerPx))
  return edge === 'start' ? l + off : r - off
}

/** What of a transition or a fade is under a canvas pixel. A transition is caught under the clips' names, where it is
 *  drawn; the names' strip there still belongs to the clips' edges. */
export function cutHit(view: View, rows: readonly Row[], seq: Sequence, x: number, y: number): CutPress | null {
  const row = rowAtY(view, rows, y)
  if (row?.kind !== 'track') return null
  const track = seq.tracks[row.track]!
  const top = rowY(view, row)
  const flat = row.height <= STRIP_ONLY_H
  const f = frameAt(view, x)
  const [lo, hi] = visibleRange(track.items, f - 2 * FADE_IN_PX * view.framesPerPx, f + 2 * FADE_IN_PX * view.framesPerPx)
  if (!flat && Math.abs(y - (top + STRIP_H + 2)) <= FADE_CATCH_PX) {
    for (let i = lo; i < hi; i++) {
      const item = track.items[i]!
      if (!canCut(track, item) || (itemEnd(item) - item.start) / view.framesPerPx < FADE_MIN_PX) continue
      const e = edgesOn(seq).get(item.id)
      for (const edge of ['start', 'end'] as const) {
        if (edge === 'start' ? e?.into : e?.out) continue
        const at = fadeHandleX(view, item, edge, (edge === 'start' ? item.fadeIn : item.fadeOut) ?? 0)
        if (Math.abs(x - at) <= FADE_CATCH_PX - 1 && x >= xOf(view, item.start) && x <= xOf(view, itemEnd(item))) return { on: 'fade', edge, item, track: row.track }
      }
    }
  }
  if (y < top + (flat ? row.height / 2 : STRIP_H)) return null
  for (const cut of cutsOn(track).values()) {
    const [l, r] = [xOf(view, cut.start), xOf(view, cut.end)]
    if (x < l || x > r || r - l < CUT_MIN_PX) continue
    const edge = Math.min(CUT_EDGE_PX, (r - l) / 4)
    // The side that stands on the cut itself cannot be pulled: there is nothing of the transition past it.
    const part = x - l < edge && cut.start < cut.at ? 'start' : r - x < edge && cut.end > cut.at ? 'end' : 'body'
    return { on: 'cut', part, cut, track: row.track }
  }
  return null
}

/** The joint under a canvas pixel (its menu, a transition let go there): within `reach` of it, or on its transition. */
export function jointAt(view: View, rows: readonly Row[], tracks: readonly Track[], x: number, y: number, reach = EDGE_PX): Joint | null {
  const row = rowAtY(view, rows, y)
  if (row?.kind !== 'track') return null
  let best: Joint | null = null
  let far = Infinity
  for (const j of jointsOf(tracks[row.track]!)) {
    const cut = cutsOn(j.track).get(j.from.id)
    const inside = cut && x >= xOf(view, cut.start) && x <= xOf(view, cut.end)
    const off = Math.abs(x - xOf(view, j.at))
    if ((inside || off <= reach) && off < far) [best, far] = [j, off]
  }
  return best
}

/** The alignment that has the transition's middle nearest `frame`. */
function alignAt(cut: Cut, length: number, frame: number): Place {
  const middles = (['end', 'center', 'start'] as const).map((a) => ({ a, at: cut.at - framesBefore(length, alignOf(a)) + length / 2 }))
  return middles.reduce((best, m) => (Math.abs(m.at - frame) < Math.abs(best.at - frame) ? m : best)).a
}

/** What dragging a press by `frames` does: the ops, the items as they would be, and the words beside the pointer. */
export function cutDrag(seq: Sequence, p: CutPress, frames: number, fps: number, linking: boolean): { ops: Op[]; shown: Map<string, Item>; text: string } {
  let ops: Op[]
  let text: string
  if (p.on === 'fade') {
    const was = (p.edge === 'start' ? p.item.fadeIn : p.item.fadeOut) ?? 0
    const len = itemEnd(p.item) - p.item.start
    const n = Math.min(len, Math.max(0, Math.round(was + (p.edge === 'start' ? frames : -frames))))
    ops = fadeOps(seq, p.item.id, p.edge, n, linking)
    text = t().cuts.fadeTag(p.edge === 'start' ? 'in' : 'out', shortTime(n, fps))
  } else {
    const { cut } = p
    const { length } = cut.transition
    const align: Place = cut.transition.align ?? 'center'
    if (p.part === 'body') {
      const to = alignAt(cut, length, cut.at - framesBefore(length, alignOf(align)) + length / 2 + frames)
      ops = to === align ? [] : changeCutOps(seq, [cut.from.id], { align: to }, linking)
      text = t().cuts.align[to]
    } else {
      // From what it is now (the clips may have cut it short), both ends together when it stands in the middle.
      const grow = Math.round(p.part === 'end' ? frames : -frames) * (align === 'center' ? 2 : 1)
      const most = Math.min(itemEnd(cut.from) - cut.from.start, itemEnd(cut.to) - cut.to.start) * (align === 'center' ? 2 : 1)
      const next = Math.min(most, Math.max(1, cut.end - cut.start + grow))
      ops = grow === 0 || next === length ? [] : changeCutOps(seq, [cut.from.id], { length: next }, linking)
      text = shortTime(ops.length ? next : cut.end - cut.start, fps)
    }
  }
  const shown = new Map<string, Item>()
  for (const op of ops) {
    if (op.op !== 'setItem') continue
    const item = seq.tracks.flatMap((x) => x.items).find((i) => i.id === op.item)!
    const next = { ...item, ...op.patch } as Record<string, unknown>
    for (const [k, v] of Object.entries(op.patch as object)) if (v === null) delete next[k]
    shown.set(item.id, next as unknown as Item)
  }
  return { ops, shown, text }
}

/** The frames of a transition a picture stands still for, null when both have footage enough. */
export function heldOf(cut: Cut): { from: number; to: number } | null {
  const project = useStudio.getState().project
  if (!project || cut.track.kind === 'audio') return null
  const h = heldFrames(project, cut)
  return h.from || h.to ? h : null
}

// ---------------------------------------------------------------------------------------------------------------
// Commands

const now = () => {
  const s = useStudio.getState()
  const seq = sequenceShown(s)
  return seq && s.project && canEdit(s) ? { s, seq, fps: s.project.fps } : null
}

/** Puts `c` on `joints` (left out: on the ones the selection or the playhead means) and chooses them. False: no cut there. */
export function putCut(c: CutChoice, joints?: readonly Joint[]): boolean {
  const n = now()
  if (!n) return false
  const on = joints ?? jointsMeant(n.seq, n.s)
  if (!on.length) {
    note(t().cuts.noCut)
    return false
  }
  if (on.every((j) => j.track.locked)) {
    note(t().cuts.locked)
    return false
  }
  // A kept page: copied into the project first, then put on the same cuts.
  if (isElsewhere(c.kind)) {
    const ids = on.map((j) => j.from.id)
    void bringCutPage(c.kind).then(
      (kind) => putCut({ ...c, kind }, sequenceShown(useStudio.getState())?.tracks.flatMap(jointsOf).filter((j) => ids.includes(j.from.id))),
      (e: unknown) => note(t().effects.addFailed(plainError(e, t()))),
    )
    return true
  }
  applyPlan(n.seq, { ops: putCutOps(n.seq, on, c, n.fps, n.s.linking) }, 'gap', 'transition')
  n.s.setCuts(on.map((j) => j.from.id))
  // Said where it is made, and in its settings: a picture that has to stand still.
  const seq = sequenceShown(useStudio.getState())
  const made = seq ? seq.tracks.flatMap((x) => on.flatMap((j) => cutsOn(x).get(j.from.id) ?? [])) : []
  const still = made.filter((x) => heldOf(x)).length
  // An agent's transition is a page, and pages draw clips: a scene dissolves in.
  if (!isCutKind(c.kind) && made.some((x) => x.to.type === 'scene')) note(t().cuts.notOnScenes)
  else if (still) note(t().cuts.holds(still, made.length))
  return true
}
export const putDefaultCut = (): void => void putCut(defaultCut())

export function changeCut(patch: CutPatch, ids = useStudio.getState().cuts): void {
  const n = now()
  if (n) applyPlan(n.seq, { ops: changeCutOps(n.seq, ids, patch, n.s.linking) }, 'gap', 'transition')
}
export function removeCut(ids = useStudio.getState().cuts): void {
  const n = now()
  if (!n) return
  const ops = changeCutOps(n.seq, ids, null, n.s.linking)
  if (!ops.length && ids.length) return note(t().cuts.locked)
  applyPlan(n.seq, { ops }, 'gap', 'transitionOff')
  n.s.setCuts([])
}
export function setFade(id: string, edge: 'start' | 'end', frames: number): void {
  const n = now()
  if (n) applyPlan(n.seq, { ops: fadeOps(n.seq, id, edge, frames, n.s.linking) }, 'gap', 'fade')
}

/** The settings a kind has with nothing chosen for them. */
export const settingsOf = (kind: string) => (isCutKind(kind) ? CUT_SETTINGS[kind] : [])
