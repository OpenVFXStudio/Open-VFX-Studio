// The clip the Colour tab works on: a clip with a picture, or an adjustment clip.
import { itemEnd, type AdjustmentItem, type Asset, type ClipItem, type Color, type Sequence } from '@ovs/project'
import { itemKeyFrame, itemTimelineFrame } from '@ovs/project/resolve'
import { agentBusy, useStudio, type StudioState } from '../store'
import { holdStep } from '../timeline/held'
import { inspectedOf } from '../workspace/inspected'
import { setItemOp, othersOf, togetherOps, useChosen, type Change, type Chosen } from '../workspace/together'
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
  /** The other chosen clips that take a colour. */
  others: Chosen[]
  /** Changes the clip and the others (`change`: how, together.ts; a value set, unless said). `key`: a step of a held key. */
  send(color: ColorPatch, change?: Partial<Change>, key?: string): void
  /** Changes the clip alone. */
  sendOne(color: ColorPatch): void
  jump(f: number): void
  timelineOf(f: number): number | null
}

/** The colour of the other chosen clips. */
export const colours = (c: ColourTools): (Color | undefined)[] => c.others.map((o) => (o.item as Gradable).color)

/** Whether one of the clips has any of these set. */
export const anyHas = (c: ColourTools, keys: readonly (keyof Color)[]): boolean =>
  [c.item.color, ...colours(c)].some((v) => keys.some((k) => v?.[k] !== undefined && v[k] !== 0))

/** What every section of the Colour tab needs, or null when nothing to grade is selected. */
export function useColourClip(): ColourTools | null {
  const sequence = useStudio((s) => colourClip(s)?.sequence)
  const item = useStudio((s) => colourClip(s)?.item)
  const playhead = useStudio((s) => s.playhead)
  const busy = useStudio(agentBusy)
  useChosen()
  if (!sequence || !item) return null
  const locked = sequence.tracks.some((t) => t.locked && t.items.some((i) => i.id === item.id))
  const ends = [itemKeyFrame(item, 0), itemKeyFrame(item, itemEnd(item) - item.start - 1)]
  const timelineOf = (f: number) => itemTimelineFrame(item, f)
  const keyFrame = itemKeyFrame(item, playhead - item.start)
  const others = othersOf(useStudio.getState(), item.id, (c) => c.looks)
  return {
    sequence,
    item,
    playhead,
    keyFrame,
    others,
    range: { from: Math.min(...ends), to: Math.max(...ends) },
    onItem: playhead >= item.start && playhead < itemEnd(item),
    held: busy || locked,
    send: (color, change, key) => {
      if (!Object.keys(color).length) return
      const ops = togetherOps(sequence.id, item, { color }, { f: keyFrame, how: 'set', ...change }, othersOf(useStudio.getState(), item.id, (c) => c.looks))
      if (key === undefined) void useStudio.getState().applyLocal(ops)
      else holdStep(key, ops)
    },
    sendOne: (color) => void useStudio.getState().applyLocal([setItemOp(sequence.id, item, { color })]),
    jump: (f) => {
      const t = timelineOf(f)
      if (t !== null) useStudio.getState().setPlayhead(t)
    },
    timelineOf,
  }
}
