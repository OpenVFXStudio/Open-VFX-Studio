// A transition on its way from the library to a cut in the timeline (TransitionsPanel.tsx, Timeline.tsx).
import type { CutChoice } from '../timeline/cuts'

/** dataTransfer type a dragged transition carries: its kind and settings. */
export const CUT_DRAG_TYPE = 'application/x-ovs-transition'

export const giveCutDrag = (d: DataTransfer, c: CutChoice): void => {
  d.setData(CUT_DRAG_TYPE, JSON.stringify(c))
  d.effectAllowed = 'copy'
}
export function takeCutDrag(d: DataTransfer): CutChoice | null {
  try {
    const v = JSON.parse(d.getData(CUT_DRAG_TYPE) || 'null') as CutChoice | null
    return v && typeof v.kind === 'string' ? v : null
  } catch {
    return null
  }
}
