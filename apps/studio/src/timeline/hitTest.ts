// Timeline geometry shared by drawing, hit-testing and the headers. Pixel x maps linearly to frames; y goes through the
// rows (rows.ts), which start under the ruler.
import { itemEnd, type Item, type Track } from '@ovs/project'
import { rowAt, type Row } from './rows'

export const RULER_H = 26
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

/** Room kept after the last item when the whole timeline is fitted, as a share of its length. */
export const FIT_ROOM = 0.05
/** What an empty timeline shows when fitted. */
export const FIT_EMPTY_SEC = 10

/** The last item's end (0 for an empty timeline). */
export function contentEnd(tracks: readonly Track[]): number {
  let end = 0
  for (const t of tracks) {
    const last = t.items[t.items.length - 1]
    if (last) end = Math.max(end, itemEnd(last))
  }
  return end
}

/** The zoom at which the whole timeline shows, with a little room after its end. */
export function fitFramesPerPx(tracks: readonly Track[], fps: number, widthPx: number): number {
  const end = contentEnd(tracks)
  return Math.max(MIN_FRAMES_PER_PX, (end > 0 ? end * (1 + FIT_ROOM) : FIT_EMPTY_SEC * fps) / Math.max(1, widthPx))
}

/** The view after a ctrl+wheel of `deltaY` at pixel `x`: the frame under the pointer stays where it is. `widest`: a
 *  zoom that must stay reachable although it shows more than an hour (a long project, fitted). */
export function zoomView(v: View, deltaY: number, x: number, fps: number, widthPx: number, widest = 0): View {
  return zoomTo(v, v.framesPerPx * Math.exp(deltaY * 0.002), x, fps, widthPx, widest)
}

/** The view at a zoom of `framesPerPx` (held to the closest and the widest), the frame at pixel `x` staying there. */
export function zoomTo(v: View, framesPerPx: number, x: number, fps: number, widthPx: number, widest = 0): View {
  const maxFpp = Math.max(1, (MAX_ZOOM_SEC_ON_SCREEN * fps) / widthPx, widest)
  const next = Math.min(maxFpp, Math.max(MIN_FRAMES_PER_PX, framesPerPx))
  return { ...v, framesPerPx: next, startFrame: Math.max(0, v.startFrame + x * v.framesPerPx - x * next) }
}

/** The zoom slider's place (0: the whole timeline fitted, 1: the closest zoom), even steps in how much closer it gets. */
export const zoomPart = (framesPerPx: number, fitted: number): number => {
  const wide = Math.max(fitted, MIN_FRAMES_PER_PX * 1.001)
  return Math.min(1, Math.max(0, Math.log(wide / framesPerPx) / Math.log(wide / MIN_FRAMES_PER_PX)))
}
export const zoomAtPart = (part: number, fitted: number): number => {
  const wide = Math.max(fitted, MIN_FRAMES_PER_PX * 1.001)
  return wide * (MIN_FRAMES_PER_PX / wide) ** Math.min(1, Math.max(0, part))
}

export type Zone = 'body' | 'startEdge' | 'endEdge'
export interface Hit {
  item: Item
  zone: Zone
  track: Track
  trackIndex: number
  /** It was hit on its closed group's row: it can be selected there, not edited. */
  folded: boolean
}

export const xOf = (view: View, frame: number): number => (frame - view.startFrame) / view.framesPerPx
export const frameAt = (view: View, x: number): number => view.startFrame + x * view.framesPerPx
/** Where a row's top is on the canvas. */
export const rowY = (view: View, row: Row): number => RULER_H + row.top - view.scrollY
/** The part of a row that shows on a canvas `h` high: under the ruler, over the canvas's end (height 0: none of it). */
export function rowShown(view: View, row: Row, h: number): { top: number; height: number } {
  const top = Math.max(RULER_H, rowY(view, row))
  return { top, height: Math.max(0, Math.min(h, rowY(view, row) + row.height) - top) }
}
/** The row at canvas pixel `y`: null on the ruler and below the last row. */
export const rowAtY = (view: View, rows: readonly Row[], y: number): Row | null => (y < RULER_H ? null : rowAt(rows, y - RULER_H + view.scrollY))
/** The track (its index) whose own row is at canvas pixel `y`; null on the ruler, a group's row or the divider. */
export function trackAtY(view: View, rows: readonly Row[], y: number): number | null {
  const row = rowAtY(view, rows, y)
  return row?.kind === 'track' ? row.track : null
}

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

/** What is under a canvas pixel: the item and which part of it, or null. On a closed group's row the topmost item of
 *  its tracks, always by its body. */
export function hitTest(view: View, rows: readonly Row[], tracks: readonly Track[], x: number, y: number): Hit | null {
  const row = rowAtY(view, rows, y)
  if (row?.kind === 'track') return hitTrack(view, tracks, row.track, x, false)
  if (row?.kind !== 'group' || row.open) return null
  // The tracks draw one over another, those that are off underneath (draw.ts): the last one drawn is hit first.
  const order = foldedOrder(tracks, row.tracks)
  for (let k = order.length - 1; k >= 0; k--) {
    const hit = hitTrack(view, tracks, order[k]!, x, true)
    if (hit) return hit
  }
  return null
}

/** The order a closed group's tracks are drawn in on its one row: those that are off first, underneath. */
export const foldedOrder = (tracks: readonly Track[], members: readonly number[]): number[] => [...members.filter((i) => tracks[i]!.muted), ...members.filter((i) => !tracks[i]!.muted)]

function hitTrack(view: View, tracks: readonly Track[], trackIndex: number, x: number, folded: boolean): Hit | null {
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
    const zone: Zone = folded ? 'body' : x - l < edge ? 'startEdge' : r - x < edge ? 'endEdge' : 'body'
    return { item, zone, track, trackIndex, folded }
  }
  return null
}
