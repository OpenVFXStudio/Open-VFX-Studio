// The timeline's scroll bars: how far each reaches and where its thumb sits, from the view. The bars are the
// browser's own scrollbars over a spacer as long as this range, so dragging, clicking the track and the wheel all work.
import type { Track } from '@ovs/project'
import { contentEnd, RULER_H, type View } from './hitTest'

/** Horizontal: the content runs to the last item's end plus half a screen (room to add after it), or further when
 * the view is already past that; `leftPx` is the view's start. Both in CSS pixels at the view's zoom. */
export function horizontalRange(view: View, tracks: readonly Track[], widthPx: number): { contentPx: number; leftPx: number } {
  const onScreen = widthPx * view.framesPerPx
  const total = Math.max(contentEnd(tracks) + onScreen / 2, view.startFrame + onScreen)
  return { contentPx: Math.round(total / view.framesPerPx), leftPx: Math.round(view.startFrame / view.framesPerPx) }
}

/** Vertical: the rows, `rowsPx` tall together, under the ruler (the ruler stays put). */
export function verticalRange(view: View, rowsPx: number, heightPx: number): { contentPx: number; viewPx: number; topPx: number } {
  return { contentPx: rowsPx, viewPx: Math.max(0, heightPx - RULER_H), topPx: Math.round(view.scrollY) }
}
