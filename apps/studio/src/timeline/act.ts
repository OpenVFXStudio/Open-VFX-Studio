// The timeline's editing commands, as the keys, the toolbar, the menus and the clip menu all run them: each plans one
// batch of ops on the sequence shown, applies it (one undo step) and says in plain words when something was left.
import { applyOps, closeGap, copyItems, detachAudio, duplicateItems, itemEnd, linkItems, moveItems, newId, pasteItems, rippleDelete, rippleOn, trimItems, unlinkItems, type Op, type Plan, type Sequence, type Stop, type Track } from '@ovs/project'
import { HUMAN, agentBusy, useStudio, type HistoryEntry, type StudioState, type ToastAbout } from '../store'
import { t } from '../i18n'
import { useSource } from '../source/shown'
import { allIds, clipAt, clipOnto, deletePlan, drifts, editIds, gapAt, nextCut, placed, selectIds, splitPlan } from './edits'
import { removeCut } from './cuts'
import { EDIT_NAMES, type EditName } from './editNames'
import { whenLetGo } from './held'
import { contentEnd } from './hitTest'
import { nextStep } from './interactions'
import { trackCalled } from './rows'
import { setTracks } from './trackEdits'

export const sequenceShown = (s: Pick<StudioState, 'currentSequence' | 'sequences'>): Sequence | undefined => (s.currentSequence ? s.sequences.get(s.currentSequence) : undefined)

/** The project can be edited now: one is open and no agent is at work in it. */
export const canEdit = (s: StudioState): boolean => s.project !== null && !agentBusy(s)

/** Says why an edit did less than asked; it goes by itself (ui/toastTime.ts). */
export function note(text: string, about?: ToastAbout): void {
  useStudio.getState().showToast(text, about)
}

const called = (tracks: readonly Track[], ids: readonly (string | undefined)[]): string[] => tracks.flatMap((x, i) => (ids.includes(x.id) ? [trackCalled(tracks, i)] : []))
/** The names of all the tracks that hold a ripple up. */
export const heldBy = (tracks: readonly Track[], stop: Stop): string[] => called(tracks, stop.held ? [...stop.held.tracks, ...stop.held.linked] : [stop.track])

/** What stopped an edit, in the user's words. `done`: the rest of it was done. `offered`: the tracks in the way can be left
 *  out at a press. */
function stoppedText(seq: Sequence, stop: Stop, done: boolean, what: 'gap' | 'place', offered: boolean): string | null {
  const m = t().timeline
  const name = called(seq.tracks, [stop.track])[0] ?? ''
  if (stop.why === 'locked') return done ? m.leftLocked(name) : m.trackLocked(name)
  if (stop.why === 'collision') {
    if (what === 'place') return m.noPlace(name)
    if (offered) return m.gapHeld(called(seq.tracks, stop.held!.tracks))
    const linked = called(seq.tracks, stop.held?.linked ?? [])
    return linked.length ? m.gapHeldLinked(linked[0]!) : m.gapHeldBy(name)
  }
  if (stop.why === 'drifted') return m.linkedStayed(name)
  return null
}

/** The commands whose key, pressed again, takes the offer of the message they brought. */
export type Offering = 'delete' | 'deleteClose' | 'trimBefore' | 'trimAfter'

/** Applies a plan as one edit, called `name` in History. `again` plans the same edit anew, for a ripple that other tracks may
 *  hold up; `by` is the command that asked for it. False: nothing to do. */
export function applyPlan(seq: Sequence, plan: Plan, what: 'gap' | 'place' = 'gap', name?: EditName, again?: (seq: Sequence) => Plan, by?: Offering): boolean {
  const s = useStudio.getState()
  const done = plan.ops.length > 0
  const leaveOut = again && withoutTracks(seq, plan, again)
  const text = plan.stopped && stoppedText(seq, plan.stopped, done, what, leaveOut !== undefined)
  if (done) void s.applyLocal(plan.ops, name && EDIT_NAMES[name])
  if (text) note(text, leaveOut && { leaveOut, ...(by ? { by, at: s.playhead } : {}) })
  return done
}

/** The sequence as `ops` leave it, or null when they do not apply. */
function after(seq: Sequence, ops: readonly Op[]): Sequence | null {
  const { project } = useStudio.getState()
  const r = project && applyOps({ project, sequences: new Map([[seq.id, seq]]) }, [...ops], HUMAN, new Map())
  return r?.ok ? r.state.sequences.get(seq.id)! : null
}
/** Where everything is. */
const places = (seq: Sequence): string => JSON.stringify([seq.tracks.map((x) => [x.id, x.items.map((i) => [i.id, i.start, itemEnd(i)])]), [...seq.markers, ...seq.comments].map((x) => [x.id, x.at])])

/** What to do about a ripple (`plan`, made on `seq`) that tracks held up: turns Follow cuts off on all of them and takes the
 *  timeline to where the ripple would have left it with that, those tracks as they were before it, in one edit.
 *  Undefined when that would not close the gap either, as when a linked clip is in the way, or would leave a clip behind
 *  what it belongs to. */
function withoutTracks(seq: Sequence, plan: Plan, again: (seq: Sequence) => Plan): (() => void) | undefined {
  const tracks = plan.stopped?.held?.tracks ?? []
  if (!tracks.length) return undefined
  const off = after(seq, setTracks(seq.id, tracks, { ripple: false }))
  const all = off && again(off)
  if (!all || all.stopped?.why === 'collision' || all.stopped?.why === 'drifted') return undefined
  return () => {
    const n = now()
    const [first, target] = [after(seq, plan.ops), after(off, all.ops)]
    if (!n || !first || !target) return
    if (n.seq.id !== seq.id || places(n.seq) !== places(first)) return note(t().timeline.changedSince)
    void n.s.applyLocal([...setTracks(seq.id, tracks, { ripple: false }), ...rippleOn(n.seq, target).ops], EDIT_NAMES.closeGap)
    const text = all.stopped && stoppedText(seq, all.stopped, true, 'gap', false)
    if (text) note(text)
  }
}

/** The state an edit starts from: null while there is nothing to edit, or an agent is at work. */
function now(): { s: StudioState; seq: Sequence; ids: string[] } | null {
  const s = useStudio.getState()
  const seq = sequenceShown(s)
  return seq && canEdit(s) ? { s, seq, ids: editIds(seq, s.selection, s.linking) } : null
}

export function split(): void {
  const n = now()
  if (!n) return
  const chosen = n.ids.length > 0
  const plan = splitPlan(n.seq, chosen ? n.ids : null, n.s.playhead)
  if (!applyPlan(n.seq, plan) && !plan.stopped) note(chosen ? t().timeline.splitNotHere : t().timeline.splitNothing)
}

/** Cuts at `at` the clip under the pointer (with what is linked to it), or every unlocked track. */
export function cutAt(at: number, id: string | null): void {
  const n = now()
  if (n) applyPlan(n.seq, splitPlan(n.seq, id === null ? null : editIds(n.seq, [id], n.s.linking), at))
}

/** Takes the offer of the message on screen (its button), when `by` brought it and the playhead is where it was. */
function takeOffer(by: Offering): boolean {
  const { toastAbout: about, playhead, dismissToast } = useStudio.getState()
  if (!about?.leaveOut || about.by !== by || about.at !== playhead) return false
  dismissToast()
  about.leaveOut()
  return true
}

/** Chooses the clip at the playhead. */
export function chooseHere(): void {
  const s = useStudio.getState()
  const seq = sequenceShown(s)
  const item = seq && clipAt(seq, s.playhead, s.selection)
  if (!seq) return
  if (item) s.setSelection(selectIds(seq, [item.id], s.linking))
  else note(t().timeline.noClipHere)
}

/** Takes off what of the clip at the playhead lies before it (`start`) or after it (`end`) and closes the gap. The playhead
 *  is at the cut then. */
export function trimHere(edge: 'start' | 'end'): void {
  const n = now()
  if (!n) return
  const by = edge === 'start' ? 'trimBefore' : 'trimAfter'
  if (takeOffer(by)) return
  const at = n.s.playhead
  const item = clipAt(n.seq, at, n.s.selection)
  if (!item || at === item.start) return note(t().timeline.noClipHere)
  const ids = editIds(n.seq, [item.id], n.s.linking)
  const sourceFrames = (id: string) => {
    const a = n.s.project?.assets[id]
    return a && a.kind !== 'image' ? a.durationFrames : undefined
  }
  const make = (seq: Sequence) => trimItems(seq, ids, edge, edge === 'start' ? at - item.start : at - itemEnd(item), { ripple: true, sourceFrames })
  const plan = make(n.seq)
  if (plan.ops.length && edge === 'start') n.s.setPlayhead(item.start)
  applyPlan(n.seq, plan, 'gap', by, make, by)
}

/** Closes the gap the playhead is in, and leaves it at the cut. */
function closeHere(): void {
  const n = now()
  if (!n || takeOffer('deleteClose')) return
  const gap = gapAt(n.seq, n.s.playhead)
  if (!gap) return note(t().timeline.noGapHere)
  const make = (seq: Sequence) => closeGap(seq, gap.track, gap.start)
  const plan = make(n.seq)
  if (plan.ops.length) n.s.setPlayhead(gap.start)
  applyPlan(n.seq, plan, 'gap', 'closeGap', make, 'deleteClose')
}

export function remove(close = false): void {
  const n = now()
  // With transitions chosen it is they that go.
  if (n?.s.cuts.length) return removeCut()
  if (!n) return
  if (!n.ids.length) return close ? closeHere() : void takeOffer('delete')
  const closes = close || n.s.closeGaps
  const plan = closes ? rippleDelete(n.seq, n.ids) : deletePlan(n.seq, n.ids)
  if (applyPlan(n.seq, plan, 'gap', closes ? 'deleteClose' : undefined, closes ? (x) => rippleDelete(x, n.ids) : undefined, close ? 'deleteClose' : 'delete')) keepOnlyLocked(n.seq, n.ids)
}
/** After a delete what is left of the selection is what a locked track kept. */
function keepOnlyLocked(seq: Sequence, ids: readonly string[]): void {
  const left = new Set(placed(seq, ids).flatMap((p) => (p.track.locked ? [p.item.id] : [])))
  const s = useStudio.getState()
  s.setSelection(s.selection.filter((id) => left.has(id)))
}

/** Copying only looks: it works while an agent edits, too. */
export function copy(): boolean {
  const s = useStudio.getState()
  const seq = sequenceShown(s)
  if (!seq) return false
  const clip = copyItems(seq, editIds(seq, s.selection, s.linking))
  if (!clip.items.length) return false
  const first = Math.min(...placed(seq, clip.items.map((i) => i.id)).map((p) => p.item.start))
  useStudio.setState({ clipboard: clip, clipboardAt: s.playhead - first })
  return true
}
export function cut(): void {
  if (now() && copy()) remove()
}
/** At `at`; onto `track` when one was pointed at. */
export function paste(at = useStudio.getState().playhead, track: string | null = null): void {
  const n = now()
  if (!n?.s.clipboard) return
  const plan = pasteItems(n.seq, track === null ? n.s.clipboard : clipOnto(n.seq, n.s.clipboard, track), at)
  if (applyPlan(n.seq, plan, 'gap', 'paste')) n.s.setSelection(plan.created)
}
export function duplicate(): void {
  const n = now()
  if (!n) return
  const plan = duplicateItems(n.seq, n.ids)
  if (applyPlan(n.seq, plan, 'gap', 'duplicate')) n.s.setSelection(plan.created)
}
/** Escape: back to the Select tool, then nothing chosen. */
export function back(): void {
  const s = useStudio.getState()
  if (s.tool !== 'select') s.setTool('select')
  else if (s.selection.length || s.cuts.length) s.setSelection([])
}
export function selectAll(): void {
  const s = useStudio.getState()
  const seq = sequenceShown(s)
  if (seq) s.setSelection(allIds(seq))
}

/** A held key repeats 30 times a second and an edit of a long project takes longer than that: its steps are gathered, so
 *  the clip keeps up with the key. */
const NUDGE_MS = 120
/** The clips a held key moves (those it was pressed for), how far they are moved by now, and what does not show yet. */
let nudged: { seq: string; ids: string[]; by: number; more: number } | null = null
let nudging: ReturnType<typeof setTimeout> | null = null
function showNudge(): void {
  nudging = null
  const n = nudged
  if (!n?.more) return
  useStudio.getState().holdLocal(`nudge ${n.seq} ${n.ids}`, (all, going) => {
    const seq = all.get(n.seq)
    if (!seq) return []
    const plan = moveItems(seq, n.ids, { delta: (going ? n.by : 0) + n.more, trackDelta: 0, keepTracks: true })
    const op = plan.ops[0]
    // As far as it really went, so that the way back from a neighbour starts there.
    n.by = op?.op === 'moveItem' ? op.start - placed(seq, [op.item])[0]!.item.start : 0
    const text = plan.stopped && stoppedText(seq, plan.stopped, plan.ops.length > 0, 'place', false)
    if (text) note(text)
    return plan.ops
  })
  n.more = 0
  nudging = setTimeout(showNudge, NUDGE_MS)
}
function endNudge(): void {
  if (nudging !== null) clearTimeout(nudging)
  showNudge()
  if (nudging !== null) clearTimeout(nudging)
  nudging = null
  nudged = null
  void useStudio.getState().sendHeld()
}
/** Moves what is chosen by `by` frames; all that a held key does is one edit. */
export function nudge(by: number): void {
  const n = now()
  if (!n?.ids.length) return
  if (nudged && (nudged.seq !== n.seq.id || String(nudged.ids) !== String(n.ids))) endNudge()
  if (!nudged) {
    nudged = { seq: n.seq.id, ids: n.ids, by: 0, more: 0 }
    whenLetGo(endNudge)
  }
  nudged.more += by
  if (nudging === null) showNudge()
}

export function goToCut(dir: -1 | 1): void {
  const s = useStudio.getState()
  const seq = sequenceShown(s)
  const to = seq ? nextCut(seq, s.playhead, dir) : null
  if (to !== null) s.setPlayhead(to)
}

export const goToStart = (): void => useStudio.getState().setPlayhead(0)
/** The end of the last clip, where the next one would go. */
export function goToEnd(): void {
  const s = useStudio.getState()
  const seq = sequenceShown(s)
  if (seq) s.setPlayhead(contentEnd(seq.tracks))
}

// Pictures and their sound -----------------------------------------------------------------------------------------

const clipsOf = (seq: Sequence, ids: readonly string[]) => placed(seq, ids).flatMap((p) => (p.item.type === 'clip' ? [{ ...p, item: p.item }] : []))
const hasSound = (s: StudioState) => (asset: string) => {
  const a = s.project?.assets[asset]
  return a?.kind === 'video' && a.hasAudio === true
}

export const canDetach = (s: StudioState): boolean => {
  const seq = sequenceShown(s)
  return !!seq && canEdit(s) && clipsOf(seq, s.selection).some((p) => p.track.kind === 'video' && p.item.audio !== false && hasSound(s)(p.item.asset))
}
export function detach(): void {
  const n = now()
  if (!n) return
  const plan = detachAudio(n.seq, n.s.selection, hasSound(n.s))
  if (applyPlan(n.seq, plan, 'gap', 'detach')) n.s.setSelection([...n.s.selection, ...plan.created])
}
export const canLink = (s: StudioState): boolean => {
  const seq = sequenceShown(s)
  const clips = seq && canEdit(s) ? clipsOf(seq, s.selection) : []
  return clips.length > 1 && !(clips[0]!.item.link !== undefined && clips.every((c) => c.item.link === clips[0]!.item.link))
}
export function link(): void {
  const n = now()
  if (n) applyPlan(n.seq, linkItems(n.seq, n.s.selection), 'gap', 'link')
}
export const canUnlink = (s: StudioState): boolean => {
  const seq = sequenceShown(s)
  return !!seq && canEdit(s) && clipsOf(seq, s.selection).some((c) => c.item.link !== undefined)
}
export function unlink(): void {
  const n = now()
  if (n) applyPlan(n.seq, unlinkItems(n.seq, n.s.selection), 'gap', 'unlink')
}

/** The clip to move so that a chosen one is in step with its partner again, and how far it is off: the sound follows the
 *  picture, which stays in its place among the others; of two of a kind, the chosen one. */
export function outOfStep(s: StudioState): { id: string; by: number } | null {
  const seq = sequenceShown(s)
  if (!seq || !s.selection.length) return null
  const by = drifts(seq)
  const id = s.selection.find((x) => by.has(x))
  if (id === undefined) return null
  const link = clipsOf(seq, [id])[0]?.item.link
  const sound = seq.tracks.flatMap((x) => (x.kind === 'audio' ? x.items : [])).find((i) => i.type === 'clip' && i.link === link && by.has(i.id))
  const move = sound?.id ?? id
  return { id: move, by: by.get(move)! }
}
export function resync(): void {
  const n = now()
  const off = n && outOfStep(n.s)
  if (off) applyPlan(n.seq, moveItems(n.seq, [off.id], { delta: -off.by, trackDelta: 0 }), 'gap', 'resync')
}

// An empty place ---------------------------------------------------------------------------------------------------

export const gapPlan = (seq: Sequence, track: string, at: number): Plan => closeGap(seq, track, at)
export function markerAt(at: number): void {
  const n = now()
  if (n) void n.s.applyLocal([{ op: 'addMarker', sequence: n.seq.id, marker: { id: newId('m'), at: Math.max(0, Math.round(at)), label: '', kind: 'marker' } }])
}

/** Whether the playhead is inside something Split would cut. */
export const canSplit = (s: StudioState): boolean => {
  const seq = sequenceShown(s)
  if (!seq || !canEdit(s)) return false
  const under = (i: { start: number }) => s.playhead > i.start && s.playhead < itemEnd(i as Parameters<typeof itemEnd>[0])
  return s.selection.length ? placed(seq, editIds(seq, s.selection, s.linking)).some((p) => under(p.item)) : seq.tracks.some((x) => !x.locked && x.items.some(under))
}

/** Whether the playhead is inside a clip Q and W would trim. */
export const overClip = (s: StudioState): boolean => {
  const seq = sequenceShown(s)
  const item = seq && clipAt(seq, s.playhead, s.selection)
  return !!item && s.playhead > item.start
}
/** Whether it is in a gap that can be closed. */
export const inGap = (s: StudioState): boolean => {
  const seq = sequenceShown(s)
  return !!seq && gapAt(seq, s.playhead) !== null
}

const steps = new WeakMap<readonly HistoryEntry[], { file: string | null; known: [boolean, boolean] }>()
/** Something of the user's is there to undo (0) or redo (1), as far as this window knows. (The toolbar asks on every
 *  change of the store, so the answer is kept for each history and the file the viewer shows.) */
export function hasStep(entries: readonly HistoryEntry[] | undefined, parity: 0 | 1): boolean {
  if (!entries?.length) return false
  const file = useSource.getState().asset
  let kept = steps.get(entries)
  if (kept?.file !== file) steps.set(entries, (kept = { file, known: [nextStep(entries, 0, file) !== undefined, nextStep(entries, 1, file) !== undefined] }))
  return kept!.known[parity]
}
