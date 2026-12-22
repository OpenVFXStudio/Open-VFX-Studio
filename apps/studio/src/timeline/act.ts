// The timeline's editing commands, as the keys, the toolbar, the menus and the clip menu all run them: each plans one
// batch of ops on the sequence shown, applies it (one undo step) and says in plain words when something was left.
import { closeGap, copyItems, detachAudio, duplicateItems, itemEnd, linkItems, moveItems, newId, pasteItems, rippleDelete, unlinkItems, type Plan, type Sequence, type Stop } from '@ovs/project'
import { agentBusy, useStudio, type HistoryEntry, type StudioState, type ToastAbout } from '../store'
import { t } from '../i18n'
import { allIds, clipOnto, deletePlan, drifts, editIds, nextCut, placed, splitPlan } from './edits'
import { removeCut } from './cuts'
import { EDIT_NAMES, type EditName } from './editNames'
import { nextStep } from './interactions'
import { trackCalled } from './rows'

export const sequenceShown = (s: Pick<StudioState, 'currentSequence' | 'sequences'>): Sequence | undefined => (s.currentSequence ? s.sequences.get(s.currentSequence) : undefined)

/** The project can be edited now: one is open and no agent is at work in it. */
export const canEdit = (s: StudioState): boolean => s.project !== null && !agentBusy(s)

const NOTE_MS = 6000
/** Longer with a button: there is something to decide. */
const ASK_MS = 12000
/** Says why an edit did less than asked. It goes by itself: it covers the tracks, and there is nothing to answer. */
export function note(text: string, about?: ToastAbout): void {
  const s = useStudio.getState()
  s.showToast(text, about)
  setTimeout(() => useStudio.getState().toast === text && s.dismissToast(), about ? ASK_MS : NOTE_MS)
}

/** What stopped an edit, in the user's words. `done`: the rest of it was done. */
function stoppedText(seq: Sequence, stop: Stop, done: boolean, what: 'gap' | 'place'): string | null {
  const m = t().timeline
  const i = seq.tracks.findIndex((x) => x.id === stop.track)
  const name = i >= 0 ? trackCalled(seq.tracks, i) : ''
  if (stop.why === 'locked') return done ? m.leftLocked(name) : m.trackLocked(name)
  if (stop.why === 'collision') return what === 'gap' ? m.gapHeld(name) : m.noPlace(name)
  if (stop.why === 'drifted') return m.linkedStayed(name)
  return null
}

/** Applies a plan as one edit, called `name` in History. False: nothing to do. */
export function applyPlan(seq: Sequence, plan: Plan, what: 'gap' | 'place' = 'gap', name?: EditName): boolean {
  const s = useStudio.getState()
  const done = plan.ops.length > 0
  const text = plan.stopped && stoppedText(seq, plan.stopped, done, what)
  if (done) void s.applyLocal(plan.ops, name && EDIT_NAMES[name])
  // A ripple that a clip of another track held up: that track can be left out of it.
  const follow = plan.stopped?.why === 'collision' && what === 'gap' && plan.stopped.track ? { sequence: seq.id, track: plan.stopped.track } : undefined
  if (text) note(text, follow && { follow })
  return done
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

export function remove(close = false): void {
  const n = now()
  // With transitions chosen it is they that go.
  if (n?.s.cuts.length) return removeCut()
  if (!n || !n.ids.length) return
  const closes = close || n.s.closeGaps
  const plan = closes ? rippleDelete(n.seq, n.ids) : deletePlan(n.seq, n.ids)
  if (applyPlan(n.seq, plan, 'gap', closes ? 'deleteClose' : undefined)) keepOnlyLocked(n.seq, n.ids)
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
  const clip = seq && copyItems(seq, editIds(seq, s.selection, s.linking))
  if (!clip?.items.length) return false
  useStudio.setState({ clipboard: clip })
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

/** A held key repeats 30 times a second and an edit of a long project takes longer than that: the steps of one hold are
 *  gathered, so the clip keeps up with the key. */
const NUDGE_MS = 120
let gathered = 0
let nudging: ReturnType<typeof setTimeout> | null = null
function flushNudge(): void {
  nudging = null
  const n = now()
  const delta = gathered
  gathered = 0
  if (!n || !delta || !n.ids.length) return
  applyPlan(n.seq, moveItems(n.seq, n.ids, { delta, trackDelta: 0, keepTracks: true }), 'place')
  nudging = setTimeout(flushNudge, NUDGE_MS)
}
export function nudge(by: number): void {
  gathered += by
  if (nudging === null) flushNudge()
}

export function goToCut(dir: -1 | 1): void {
  const s = useStudio.getState()
  const seq = sequenceShown(s)
  const to = seq ? nextCut(seq, s.playhead, dir) : null
  if (to !== null) s.setPlayhead(to)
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

const steps = new WeakMap<readonly HistoryEntry[], [boolean, boolean]>()
/** Something of the user's is there to undo (0) or redo (1), as far as this window knows. (The toolbar asks on every
 *  change of the store, so the answer is kept for each history.) */
export function hasStep(entries: readonly HistoryEntry[] | undefined, parity: 0 | 1): boolean {
  if (!entries?.length) return false
  let known = steps.get(entries)
  if (!known) steps.set(entries, (known = [nextStep(entries, 0) !== undefined, nextStep(entries, 1) !== undefined]))
  return known[parity]
}
