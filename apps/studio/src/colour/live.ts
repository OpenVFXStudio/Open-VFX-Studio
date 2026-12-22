// What the preview shows of a clip's colour that is not in the project (pro editor, stage 4): a control being dragged,
// before it is one edit, and before/after. Window state: a render never sees it.
import { create } from 'zustand'
import { CHANNELS, CURVE_KEYS, WHEELS, type CurveKey, type CurvePoint, type GradeValues, type WheelKey } from '@ovs/project/grade'
import type { FrameValues } from '@ovs/project/values'

/** Values of a colour block as they are being dragged: plain numbers and curves over the clip's own. */
export type Draft = Partial<Record<WheelKey, number>> & Partial<Record<CurveKey, CurvePoint[] | null>>
export type Live = {
  /** The clip shown without its colour block, or null. */
  before: string | null
  /** The clip shown with what its one colour picks as it is and the rest dark and grey, or null. */
  picked: string | null
  draft: { item: string; values: Draft } | null
}

export const useColourLive = create<Live>(() => ({ before: null, picked: null, draft: null }))
export const showBefore = (item: string | null): void => {
  if (useColourLive.getState().before !== item) useColourLive.setState({ before: item })
}
export const showPicked = (item: string | null): void => {
  if (useColourLive.getState().picked !== item) useColourLive.setState({ picked: item })
}
export const showDraft = (item: string, values: Draft): void => useColourLive.setState({ draft: { item, values } })
export const endDraft = (): void => {
  if (useColourLive.getState().draft) useColourLive.setState({ draft: null })
}

/** A frame's values with the draft over them. */
export function withDraft(v: FrameValues, draft: Draft): FrameValues {
  const g = v.grade
  const wheel = (w: (typeof WHEELS)[number]) => CHANNELS.map((c, i) => draft[`${w}${c}`] ?? g?.[w][i] ?? 0) as [number, number, number]
  const grade: GradeValues = { ...(g ?? { lutStrength: 1 }), lift: wheel('lift'), gamma: wheel('gamma'), gain: wheel('gain') }
  for (const k of CURVE_KEYS) {
    const c = draft[k]
    if (c) grade[k] = c
    else if (c === null) delete grade[k]
  }
  return { ...v, grade }
}

/** A frame's values without the colour block: washes stay, they are an effect. */
export function withoutColour({ grade: _, pick: __, ...v }: FrameValues): FrameValues {
  return { ...v, exposure: 0, contrast: 0, saturation: 0, temperature: 0, vibrance: 0 }
}

/** What a clip's one colour picks, shown by a grade: everything else dark and grey. */
export function withPicked(v: FrameValues): FrameValues {
  return v.pick ? { ...withoutColour(v), saturation: -1, exposure: -2, pick: { ...v.pick, invert: !v.pick.invert } } : v
}

/** The values the preview shows of clip `item` now. */
export function useLiveValues(item: string | undefined, v: FrameValues): FrameValues {
  const before = useColourLive((s) => item !== undefined && s.before === item)
  const draft = useColourLive((s) => (item !== undefined && s.draft?.item === item ? s.draft.values : null))
  const picked = useColourLive((s) => item !== undefined && s.picked === item)
  return before ? withoutColour(v) : picked && v.pick ? withPicked(v) : draft ? withDraft(v, draft) : v
}

/** Whether a clip is drawn through the grade shader: its own colour or flash, or one being dragged. */
export function useGraded(layer: { itemId: string; graded?: boolean }): boolean {
  return useColourLive((s) => s.draft?.item === layer.itemId || s.picked === layer.itemId) || !!layer.graded
}
