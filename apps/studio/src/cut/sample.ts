// The colour of a clip's own picture (before its key, effects and grade) under a place of the frame.
import { itemEnd, type ClipItem } from '@ovs/project'
import type { Found } from '../graph/state'
import type { KeyedItem } from '../graph/values'
import { fitted } from '../preview/shapes'
import type { Pt } from './shapes'

/** How many pixels across are averaged: one alone is noise. */
const ACROSS = 5

/** `q`: project pixels from the middle of the item's picture, before its transform. Null outside the picture, or when it
 *  has none yet. `stage`: the preview's, which holds the clip's element. */
export function sampleAt(stage: Element, item: KeyedItem, q: Pt, W: number, H: number): string | null {
  const el = stage.querySelector<HTMLVideoElement | HTMLImageElement>(`[data-item="${CSS.escape(item.id)}"] :is(video, img)`)
  if (!el || item.type !== 'clip') return null
  const [w, h] = el instanceof HTMLVideoElement ? [el.videoWidth, el.videoHeight] : [el.naturalWidth, el.naturalHeight]
  if (!(w > 0 && h > 0)) return null
  const box = fitted({ w, h }, W, H)
  const u = (item.transform.flipX ? -q.x : q.x) / box.w + 0.5
  const v = (item.transform.flipY ? -q.y : q.y) / box.h + 0.5
  if (u < 0 || u >= 1 || v < 0 || v >= 1) return null
  const c = document.createElement('canvas')
  c.width = c.height = ACROSS
  const g = c.getContext('2d', { willReadFrequently: true })
  if (!g) return null
  const from = (at: number, size: number) => Math.min(Math.max(0, size - ACROSS), Math.max(0, Math.floor(at * size) - (ACROSS >> 1)))
  g.drawImage(el, from(u, w), from(v, h), ACROSS, ACROSS, 0, 0, ACROSS, ACROSS)
  return mean(g.getImageData(0, 0, ACROSS, ACROSS).data)
}

/** The clips under an adjustment clip at a frame, the topmost first. */
export function clipsBeneath({ seq, item }: Pick<Found, 'seq' | 'item'>, frame: number): ClipItem[] {
  const at = seq.tracks.findIndex((t) => t.items.some((i) => i.id === item.id))
  return seq.tracks.slice(0, at).reverse().flatMap((t) => (t.kind === 'video' ? t.items : []).filter((i): i is ClipItem => i.type === 'clip' && i.start <= frame && frame < itemEnd(i)))
}

/** The mean colour of RGBA pixels as `#rrggbb`; null when nothing is there. */
export function mean(px: ArrayLike<number>): string | null {
  const sum = [0, 0, 0]
  let n = 0
  for (let i = 0; i + 3 < px.length; i += 4) {
    if (px[i + 3]! < 128) continue
    n++
    for (let k = 0; k < 3; k++) sum[k]! += px[i + k]!
  }
  return n ? `#${sum.map((s) => Math.round(s / n).toString(16).padStart(2, '0')).join('')}` : null
}
