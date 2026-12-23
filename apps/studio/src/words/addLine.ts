// A new caption line: on the track chosen, else the first caption track that takes edits, else a new one.
import { newId, type CaptionItem, type Op, type Sequence, type Track } from '@ovs/project'
import { freshLook } from '@ovs/scene/caption'
import { newTrackName, newTrackOps } from '../timeline/trackEdits'
import { placeFor } from './lines'

/** Why there is no line: the track is locked, or there is no room at the frame. */
export type NoLine = { locked: string } | 'full'

/** `project`: its picture decides the look a new track gets. */
export function addLinePlan(seq: Sequence, track: string | null, frame: number, project: { fps: number; width: number; height: number }): { ops: Op[]; id: string; start: number } | NoLine {
  const look = freshLook(project)
  const ops: Op[] = []
  let to: Track | undefined = seq.tracks.find((t) => t.id === track) ?? seq.tracks.find((t) => t.kind === 'caption' && !t.locked)
  if (!to) {
    const id = newId('t')
    const name = newTrackName(seq.tracks, 'caption')
    ops.push(...newTrackOps(seq.id, seq.tracks, { kind: 'caption', name, id, patch: { look } }))
    to = { id, kind: 'caption', name, muted: false, look, items: [] }
  }
  if (to.locked) return { locked: to.id }
  const place = placeFor(to, frame, project.fps)
  if (!place) return 'full'
  // The first line of a track has a look, so it is drawn alike in the preview and the render; lines from before looks
  // were there keep the plain text they always had.
  if (!to.items.length && !to.look) ops.push({ op: 'setTrack', sequence: seq.id, track: to.id, patch: { look } })
  const item: Omit<CaptionItem, 'version'> = { id: newId('i'), type: 'caption', ...place, text: '', style: 'default' }
  ops.push({ op: 'addItem', sequence: seq.id, track: to.id, item })
  return { ops, id: item.id, start: place.start }
}
