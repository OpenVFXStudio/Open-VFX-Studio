// The clip the Colour tab works on: one place that looks it up, so it can be swapped for the inspector's own lookup.
import { itemEnd, type Asset, type ClipItem, type Op, type Sequence } from '@ovs/project'
import { itemKeyFrame, itemTimelineFrame } from '@ovs/project/resolve'
import { agentBusy, useStudio, type StudioState } from '../store'
import type { ColorPatch } from './edit'

export type ColourClip = { sequence: Sequence; item: ClipItem; asset: Asset }

const pictured = (a: Asset | undefined): a is Asset => a !== undefined && a.kind !== 'audio'
/** Whether a clip has a picture to grade. */
export const hasPicture =
  (s: StudioState) =>
  (c: ClipItem): boolean =>
    pictured(s.project?.assets[c.asset])

/** The selected clip, when it has a picture to grade. */
export function colourClip(s: StudioState): ColourClip | null {
  const sequence = s.currentSequence ? s.sequences.get(s.currentSequence) : undefined
  const id = s.selection[0]
  if (!sequence || id === undefined) return null
  for (const t of sequence.tracks) {
    if (t.kind !== 'video') continue
    const item = t.items.find((i) => i.id === id)
    if (item?.type !== 'clip') continue
    const asset = s.project?.assets[item.asset]
    return pictured(asset) ? { sequence, item, asset } : null
  }
  return null
}

export type ColourTools = ColourClip & {
  /** The key time under the playhead. */
  keyFrame: number
  /** The key times the clip shows, lowest first. */
  range: { from: number; to: number }
  /** The playhead is on the clip. */
  onItem: boolean
  playhead: number
  /** Edits wait: an agent works, or the track is locked. */
  held: boolean
  send(color: ColorPatch): void
  jump(f: number): void
  timelineOf(f: number): number | null
}

/** What every section of the Colour tab needs, or null when nothing to grade is selected. */
export function useColourClip(): ColourTools | null {
  const sequence = useStudio((s) => colourClip(s)?.sequence)
  const item = useStudio((s) => colourClip(s)?.item)
  const asset = useStudio((s) => colourClip(s)?.asset)
  const playhead = useStudio((s) => s.playhead)
  const busy = useStudio(agentBusy)
  if (!sequence || !item || !asset) return null
  const locked = sequence.tracks.some((t) => t.locked && t.items.some((i) => i.id === item.id))
  const ends = [itemKeyFrame(item, 0), itemKeyFrame(item, itemEnd(item) - item.start - 1)]
  const timelineOf = (f: number) => itemTimelineFrame(item, f)
  return {
    sequence,
    item,
    asset,
    playhead,
    keyFrame: itemKeyFrame(item, playhead - item.start),
    range: { from: Math.min(...ends), to: Math.max(...ends) },
    onItem: playhead >= item.start && playhead < itemEnd(item),
    held: busy || locked,
    send: (color) => {
      if (Object.keys(color).length) void useStudio.getState().applyLocal([{ op: 'setItem', sequence: sequence.id, item: item.id, patch: { color }, expect: item.version } as Op])
    },
    jump: (f) => {
      const t = timelineOf(f)
      if (t !== null) useStudio.getState().setPlayhead(t)
    },
    timelineOf,
  }
}
