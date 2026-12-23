// Markers, the in / out range and loop: what the ruler, the toolbar, the menus and the keys do with them. Markers are
// the project's (each edit is one batch of ops, so one undo step); the range and loop are this window's alone.
import { create } from 'zustand'
import { newId, type Marker, type MarkerPatch, type Sequence } from '@ovs/project'
import { agentBusy, useStudio, type TimelineRange } from '../store'
import { whenLetGo } from './held'
import { contentEnd, xOf, type View } from './hitTest'

/** From where to where (pixels) something lies over the ruler. */
export type Covered = readonly (readonly [number, number])[]
/** `open`: the marker whose name and colour are being edited on the ruler (RulerMarks), or null. `covered`: what the
 *  markers, their names and the range's ends cover of it now; the canvas draws no time there. */
export const useMarks = create<{ open: string | null; covered: Covered }>(() => ({ open: null, covered: [] }))

const sequence = (): Sequence | undefined => {
  const s = useStudio.getState()
  return s.currentSequence ? s.sequences.get(s.currentSequence) : undefined
}
const byTime = (markers: readonly Marker[]): Marker[] => [...markers].sort((a, b) => a.at - b.at)

/** Puts a marker at the playhead. Where there is one already, that one opens for its name instead. */
export function addMarkerAtPlayhead(): void {
  const s = useStudio.getState()
  const seq = sequence()
  if (!seq || agentBusy(s)) return
  const here = seq.markers.find((m) => m.at === s.playhead)
  if (here) return useMarks.setState({ open: here.id })
  void s.applyLocal([{ op: 'addMarker', sequence: seq.id, marker: { id: newId('m'), at: s.playhead, label: '', kind: 'marker' } }])
}

/** Changes a marker by what of `to` is new (a null colour: the usual one); nothing new is no edit. */
export function saveMarker(sequence: string, marker: Marker, to: { at?: number; label?: string; color?: string | null; kind?: Marker['kind'] }): void {
  const patch: MarkerPatch = {}
  if (to.at !== undefined && to.at !== marker.at) patch.at = to.at
  if (to.label !== undefined && to.label.trim() !== marker.label) patch.label = to.label.trim()
  if (to.color !== undefined && to.color !== (marker.color ?? null)) patch.color = to.color
  if (to.kind !== undefined && to.kind !== marker.kind) patch.kind = to.kind
  if (Object.keys(patch).length) void useStudio.getState().applyLocal([{ op: 'setMarker', sequence, marker: marker.id, patch }])
}
/** Puts a marker at `at` with a key: all that it does while it is held is one edit. */
export function nudgeMarker(sequence: string, marker: string, at: number): void {
  const s = useStudio.getState()
  s.holdLocal(`marker ${marker}`, (all) => {
    const was = all.get(sequence)?.markers.find((k) => k.id === marker)
    return was && was.at !== at ? [{ op: 'setMarker', sequence, marker, patch: { at } }] : []
  })
  whenLetGo(() => void useStudio.getState().sendHeld())
}
export function removeMarker(sequence: string, marker: string): void {
  void useStudio.getState().applyLocal([{ op: 'removeMarker', sequence, marker }])
}

/** The marker nearest `frame` on one side of it (1 after, -1 before). */
export function markBeside(markers: readonly Marker[], frame: number, dir: -1 | 1): Marker | undefined {
  const list = byTime(markers)
  return dir > 0 ? list.find((m) => m.at > frame) : list.reverse().find((m) => m.at < frame)
}
function goBeside(dir: -1 | 1): void {
  const s = useStudio.getState()
  const to = markBeside(sequence()?.markers ?? [], s.playhead, dir)
  if (to) s.setPlayhead(to.at)
}
/** Moves the playhead to the next marker (it stays when there is none). */
export const nextMark = (): void => goBeside(1)
/** Moves the playhead to the marker before it. */
export const prevMark = (): void => goBeside(-1)

const setRange = (range: TimelineRange | null): void => useStudio.setState({ range })
const end = (): number => contentEnd(sequence()?.tracks ?? [])

/** The range starts at the playhead. Without an out point after it, it runs to the end of the video. */
export function setRangeIn(): void {
  const { playhead: at, range } = useStudio.getState()
  if (!sequence()) return
  setRange({ in: at, out: range && range.out > at ? range.out : Math.max(at + 1, end()) })
}

/** The range ends at the playhead (the frame at the playhead is not in it, so an out point on a cut ends on that cut);
 *  on the last frame of the video, it ends with the video. Without an in point before it, it runs from the start. */
export function setRangeOut(): void {
  const { playhead: at, range } = useStudio.getState()
  if (!sequence()) return
  const out = at === end() - 1 ? at + 1 : Math.max(1, at)
  setRange({ in: range && range.in < out ? range.in : 0, out })
}
export const clearRange = (): void => setRange(null)
export const toggleLoop = (): void => useStudio.setState((s) => ({ loop: !s.loop }))

/** The range with one end put at `at`: never empty, never before frame 0. */
export function withEdge(r: TimelineRange, edge: 'in' | 'out', at: number): TimelineRange {
  return edge === 'in' ? { ...r, in: Math.max(0, Math.min(r.out - 1, at)) } : { ...r, out: Math.max(r.in + 1, at) }
}

/** The frames that play, `to` not included: the range as far as the video goes (`end`), or the whole video without a
 *  range, or with one that lies after it. */
export function playSpan(range: TimelineRange | null, end: number): { from: number; to: number } {
  return range && range.in < end ? { from: range.in, to: Math.min(range.out, end) } : { from: 0, to: end }
}

/** Half a marker's width, its gap to its name, and the least room a name is written in. */
const MARK_HALF = 5
const NAME_GAP = 3
const NAME_MIN = 24

/** A marker on the ruler: its place in pixels, and the room its name has before the next marker or end of the range (0:
 *  none is drawn). */
export interface ShownMark {
  marker: Marker
  x: number
  room: number
}

/** The markers in sight, from left to right. `ends`: where (pixels) the ends of the range start. */
export function marksInSight(markers: readonly Marker[], view: View, width: number, ends: readonly number[] = []): ShownMark[] {
  const all = byTime(markers).map((marker) => ({ marker, x: xOf(view, marker.at) }))
  return all.flatMap(({ marker, x }, i) => {
    if (x < -MARK_HALF || x > width + MARK_HALF) return []
    const next = Math.min(all[i + 1]?.x ?? Infinity, ...ends.filter((e) => e > x).map((e) => e + MARK_HALF))
    const room = Math.floor(next - x - 2 * MARK_HALF - NAME_GAP - 2)
    return [{ marker, x, room: marker.label && room >= NAME_MIN ? room : 0 }]
  })
}
