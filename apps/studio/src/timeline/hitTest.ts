// Timeline geometry shared by drawing and hit-testing. Pixel x maps linearly to frames; rows are fixed height.
import { itemEnd, type Item, type Track } from '@ovs/project'

export const RULER_H = 22
export const TRACK_H = 56
export const EDGE_PX = 6

export interface View {
  /** Frame at the left edge of the canvas. */
  startFrame: number
  /** Zoom: frames per CSS pixel (from 1/8, 8 px a frame, up to one hour on a screen). */
  framesPerPx: number
  scrollY: number
}

/** The closest zoom: 8 px a frame, so the keys of a clip a few seconds long stand apart. */
export const MIN_FRAMES_PER_PX = 1 / 8
/** The widest zoom: an hour on the screen. */
export const MAX_ZOOM_SEC_ON_SCREEN = 3600

/** The view after a ctrl+wheel of `deltaY` at pixel `x`: the frame under the pointer stays where it is. */
export function zoomView(v: View, deltaY: number, x: number, fps: number, widthPx: number): View {
  const maxFpp = Math.max(1, (MAX_ZOOM_SEC_ON_SCREEN * fps) / widthPx)
  const framesPerPx = Math.min(maxFpp, Math.max(MIN_FRAMES_PER_PX, v.framesPerPx * Math.exp(deltaY * 0.002)))
  const anchor = v.startFrame + x * v.framesPerPx
  return { ...v, framesPerPx, startFrame: Math.max(0, anchor - x * framesPerPx) }
}

export type Zone = 'body' | 'startEdge' | 'endEdge'
export interface Hit {
  item: Item
  zone: Zone
  track: Track
  trackIndex: number
}

export const xOf = (view: View, frame: number): number => (frame - view.startFrame) / view.framesPerPx
export const frameAt = (view: View, x: number): number => view.startFrame + x * view.framesPerPx
export const trackTop = (view: View, index: number): number => RULER_H + index * TRACK_H - view.scrollY
export const trackIndexAt = (view: View, y: number): number => (y < RULER_H ? -1 : Math.floor((y - RULER_H + view.scrollY) / TRACK_H))

/**
 * Index range [lo, hi) of the items intersecting frames [from, to). Items within a track are sorted by start and do
 * not overlap, so their ends are sorted too: two binary searches, O(log n).
 */
export function visibleRange(items: readonly Item[], from: number, to: number): [number, number] {
  let a = 0
  let b = items.length
  while (a < b) {
    const m = (a + b) >> 1
    if (itemEnd(items[m]!) <= from) a = m + 1
    else b = m
  }
  const lo = a
  b = items.length
  while (a < b) {
    const m = (a + b) >> 1
    if (items[m]!.start < to) a = m + 1
    else b = m
  }
  return [lo, Math.max(lo, a)]
}

export function hitTest(view: View, tracks: readonly Track[], x: number, y: number): Hit | null {
  const trackIndex = trackIndexAt(view, y)
  const track = tracks[trackIndex]
  if (!track) return null
  const f = frameAt(view, x)
  const [lo, hi] = visibleRange(track.items, f, f + view.framesPerPx)
  for (let i = lo; i < hi; i++) {
    const item = track.items[i]!
    const l = xOf(view, item.start)
    const r = xOf(view, itemEnd(item))
    if (x < l || x > r) continue
    const edge = Math.min(EDGE_PX, (r - l) / 3)
    const zone: Zone = x - l < edge ? 'startEdge' : r - x < edge ? 'endEdge' : 'body'
    return { item, zone, track, trackIndex }
  }
  return null
}
