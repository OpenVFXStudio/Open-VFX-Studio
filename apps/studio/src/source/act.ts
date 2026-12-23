// What is done with a file in the viewer: showing it, going back to the timeline, playing it, marking a part of it, and
// putting that part on the timeline (the planner is @ovs/project place.ts).
import { applyOps, markedPart, newId, placeClip, type Asset, type Op, type PlaceMode } from '@ovs/project'
import { useCut } from '../cut/state'
import { newClipOf, partOf } from '../media'
import { isBusy } from '../recording'
import { agentBusy, HUMAN, useStudio, type StudioState } from '../store'
import { applyPlan, canEdit, sequenceShown } from '../timeline/act'
import { EDIT_NAMES } from '../timeline/editNames'
import { trackFor } from '../timeline/edits'
import { focusTimeline } from '../timeline/focus'
import { whenLetGo } from '../timeline/held'
import { newTrackName, newTrackOps } from '../timeline/trackEdits'
import { clearShown, fileShown, useSource } from './shown'

const MAX_RATE = 8

/** The file in the viewer, or undefined. */
export function shownFile(s: Pick<StudioState, 'project'> = useStudio.getState()): Asset | undefined {
  const id = useSource.getState().asset
  return id === null ? undefined : s.project?.assets[id]
}
/** It has a length, so a part of it can be marked. */
export const hasTime = (a: Asset | undefined): a is Asset => !!a && a.kind !== 'image' && a.durationFrames > 0
const fpsNow = (): number => useStudio.getState().project?.fps ?? 30

// To the file and back ---------------------------------------------------------------------------------------------

/** Something else needs the viewer. */
const taken = (s: StudioState): boolean => s.controlEdit !== null || s.vfxPick !== null || isBusy(s.recording?.phase) || useCut.getState().tool !== null

/** Shows a file in the viewer, at its in mark; the one already there stays as it is. False: it cannot be shown now. */
export function showSource(id: string): boolean {
  const s = useStudio.getState()
  const a = s.project?.assets[id]
  if (!a || a.missing || agentBusy(s) || taken(s)) return false
  if (useSource.getState().asset === id) return true
  useSource.setState((was) => ({ asset: id, at: markedPart(a.marks, fpsNow(), a.durationFrames)?.in ?? 0, rate: 0, seeks: was.seeks + 1, picture: true, sound: true }))
  return true
}
export const closeSource = (): void => {
  if (fileShown()) clearShown()
}

/** Back by the viewer's own button or Escape: the timeline has the keys then. */
export function leaveSource(): void {
  closeSource()
  focusTimeline()
}

/** An edit made from here moves the playhead and the selection too; that is no way back. */
let own = false
useStudio.subscribe((s, was) => {
  if (!fileShown() || own) return
  const a = shownFile(s)
  const moved = s.playhead !== was.playhead || s.currentSequence !== was.currentSequence || (s.selection !== was.selection && s.selection.length > 0)
  if (!a || a.missing || moved || taken(s)) closeSource()
})
useCut.subscribe((s) => s.tool && closeSource())

// Playing ----------------------------------------------------------------------------------------------------------

export function seekSource(to: number): void {
  const a = shownFile()
  if (a) useSource.setState((s) => ({ at: Math.max(0, Math.min(a.durationFrames - 1, Math.round(to))), rate: 0, seeks: s.seeks + 1 }))
}
export const stepSource = (by: number): void => seekSource(useSource.getState().at + by)
/** K: it stands still, on the frame it says. */
export const pauseSource = (): void => useSource.setState((s) => ({ rate: 0, seeks: s.seeks + 1 }))
/** L and J: plays on or back, twice as fast at each further press. */
export function shuttleSource(dir: 1 | -1): void {
  const a = shownFile()
  if (!hasTime(a)) return
  useSource.setState((s) => {
    if (s.rate * dir > 0) return { rate: dir * Math.min(MAX_RATE, Math.abs(s.rate) * 2) }
    // From its last frame on, it starts again.
    return dir > 0 && s.at >= a.durationFrames - 1 ? { at: 0, rate: 1, seeks: s.seeks + 1 } : { rate: dir }
  })
}
export const toggleSource = (): void => (useSource.getState().rate !== 0 ? pauseSource() : shuttleSource(1))

/** The viewer's keys while a file is there; false: not one of them. */
export function sourceKey(e: { key: string; shiftKey: boolean }): boolean {
  const k = e.key.toLowerCase()
  if (k === 'k') pauseSource()
  else if (k === 'l') shuttleSource(1)
  else if (k === 'j') shuttleSource(-1)
  else if (e.key === 'ArrowLeft') stepSource(e.shiftKey ? -10 : -1)
  else if (e.key === 'ArrowRight') stepSource(e.shiftKey ? 10 : 1)
  else if (e.key === 'Escape') leaveSource()
  else return false
  return true
}

// Marks ------------------------------------------------------------------------------------------------------------

/** The part with one end put at `at`: never empty, within the file. `null`: all of it. */
export function withMark(part: { in: number; out: number }, end: 'in' | 'out', at: number, length: number): { in: number; out: number } | null {
  const p = end === 'in' ? { in: Math.max(0, Math.min(part.out - 1, at)), out: part.out } : { in: part.in, out: Math.min(length, Math.max(part.in + 1, at)) }
  return p.in === 0 && p.out === length ? null : p
}
const markOps = (a: Asset, part: { in: number; out: number } | null): Op[] => {
  const fps = fpsNow()
  const now = markedPart(a.marks, fps, a.durationFrames)
  if (part ? now?.in === part.in && now.out === part.out : !a.marks) return []
  return [{ op: 'setAsset', asset: a.id, patch: { marks: part && { in: part.in / fps, out: part.out / fps } } }]
}
function mark(a: Asset, part: { in: number; out: number } | null): void {
  const ops = markOps(a, part)
  if (ops.length) void useStudio.getState().applyLocal(ops, EDIT_NAMES.marks)
}
export const canMark = (s: StudioState): boolean => canEdit(s) && hasTime(shownFile(s))

/** The part starts at the frame shown. Without an out mark after it, it runs to the end of the file. */
export function markIn(): void {
  const a = shownFile()
  if (!hasTime(a)) return
  const { at } = useSource.getState()
  const p = partOf(a, fpsNow())
  mark(a, withMark({ in: 0, out: p.out > at ? p.out : a.durationFrames }, 'in', at, a.durationFrames))
}
/** The part ends at the frame shown, which is not in it (as the timeline's range); on the last frame, it ends with the
 *  file. Without an in mark before it, it runs from the start. */
export function markOut(): void {
  const a = shownFile()
  if (!hasTime(a)) return
  const { at } = useSource.getState()
  const out = at === a.durationFrames - 1 ? at + 1 : Math.max(1, at)
  const p = partOf(a, fpsNow())
  mark(a, withMark({ in: p.in < out ? p.in : 0, out }, 'out', out, a.durationFrames))
}
export function clearMarks(): void {
  const a = shownFile()
  if (a) mark(a, null)
}
/** Moves one mark. By a held key all it does is one edit. */
export function moveMark(a: Asset, end: 'in' | 'out', at: number, byKey = false): void {
  const part = withMark(partOf(a, fpsNow()), end, at, a.durationFrames)
  if (!byKey) return mark(a, part)
  const s = useStudio.getState()
  s.holdLocal(`marks ${a.id}`, () => [{ op: 'setAsset', asset: a.id, patch: { marks: part && { in: part.in / fpsNow(), out: part.out / fpsNow() } } }], EDIT_NAMES.marks)
  whenLetGo(() => void useStudio.getState().sendHeld())
}

/** Turns the picture or the sound on or off. One of them always goes along: the only one cannot be turned off. */
export const flipSide = (side: 'picture' | 'sound'): void =>
  useSource.setState((s) => {
    const next = { picture: s.picture, sound: s.sound, [side]: !s[side] }
    return next.picture || next.sound ? next : s
  })

// Onto the timeline ------------------------------------------------------------------------------------------------

export const canPlace = (s: StudioState): boolean => canEdit(s) && !!sequenceShown(s) && !!shownFile(s)

/** Puts the part at the playhead: `insert` pushes what follows on, `overwrite` takes the place of what is there. The new
 *  clip is chosen and the playhead is at its end, so the next one can follow; the file stays in the viewer. */
export function placeSource(mode: PlaceMode): void {
  const s = useStudio.getState()
  const [a, seq, project] = [shownFile(s), sequenceShown(s), s.project]
  if (!a || !seq || !project || !canEdit(s)) return
  const { kind, clip } = newClipOf(a, project.fps)
  const at = s.playhead
  let state = { project, sequences: new Map([[seq.id, seq]]) }
  let track = trackFor(seq, kind, at, s.selection)?.id
  let first: Op[] = []
  if (track === undefined) {
    track = newId('t')
    first = newTrackOps(seq.id, seq.tracks, { kind, name: newTrackName(seq.tracks, kind), id: track })
    const r = applyOps(state, first, HUMAN, new Map())
    if (!r.ok) return
    state = r.state
  }
  const plan = placeClip(state, seq.id, track, { ...clip, start: at }, mode, { linked: s.linking })
  own = true
  try {
    if (!applyPlan(seq, plan.ops.length ? { ...plan, ops: [...first, ...plan.ops] } : plan, 'gap', mode)) return
    s.setSelection(plan.created)
    s.setPlayhead(at + clip.out - clip.in)
  } finally {
    own = false
  }
}
