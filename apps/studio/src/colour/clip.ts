// The clip the Colour tab works on: a clip with a picture, or an adjustment clip.
import { itemEnd, type AdjustmentItem, type Asset, type ClipItem, type Op, type Sequence } from '@ovs/project'
import { itemKeyFrame, itemTimelineFrame } from '@ovs/project/resolve'
import { agentBusy, useStudio, type StudioState } from '../store'
import { holdStep } from '../timeline/held'
import { inspectedOf } from '../workspace/inspected'
import type { ColorPatch } from './edit'

export type Gradable = ClipItem | AdjustmentItem
export type ColourClip = { sequence: Sequence; item: Gradable }

const pictured = (a: Asset | undefined): a is Asset => a !== undefined && a.kind !== 'audio'
/** Whether a clip has a picture to grade; an adjustment clip has the one beneath it. */
export const hasPicture =
  (s: StudioState) =>
  (c: Gradable): boolean =>
    c.type === 'adjustment' || pictured(s.project?.assets[c.asset])

/** The selected clip, when it has a picture to grade. */
export function colourClip(s: StudioState): ColourClip | null {
  const is = inspectedOf(s)
  return is?.looks && (is.item.type === 'clip' || is.item.type === 'adjustment') ? { sequence: is.sequence, item: is.item } : null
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
  /** `key`: a step of a held key. */
  send(color: ColorPatch, key?: string): void
  jump(f: number): void
  timelineOf(f: number): number | null
}

/** What every section of the Colour tab needs, or null when nothing to grade is selected. */
export function useColourClip(): ColourTools | null {
  const sequence = useStudio((s) => colourClip(s)?.sequence)
  const item = useStudio((s) => colourClip(s)?.item)
  const playhead = useStudio((s) => s.playhead)
  const busy = useStudio(agentBusy)
  if (!sequence || !item) return null
  const locked = sequence.tracks.some((t) => t.locked && t.items.some((i) => i.id === item.id))
  const ends = [itemKeyFrame(item, 0), itemKeyFrame(item, itemEnd(item) - item.start - 1)]
  const timelineOf = (f: number) => itemTimelineFrame(item, f)
  return {
    sequence,
    item,
    playhead,
    keyFrame: itemKeyFrame(item, playhead - item.start),
    range: { from: Math.min(...ends), to: Math.max(...ends) },
    onItem: playhead >= item.start && playhead < itemEnd(item),
    held: busy || locked,
    send: (color, key) => {
      if (!Object.keys(color).length) return
      const ops = [{ op: 'setItem', sequence: sequence.id, item: item.id, patch: { color }, expect: item.version } as Op]
      if (key === undefined) void useStudio.getState().applyLocal(ops)
      else holdStep(key, ops)
    },
    jump: (f) => {
      const t = timelineOf(f)
      if (t !== null) useStudio.getState().setPlayhead(t)
    },
    timelineOf,
  }
}
