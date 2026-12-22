// Transitions and fades on the timeline's canvas, over the clips of a row (draw.ts calls it once for each track in sight).
// A transition is a box across its cut, as wide as it plays, under the clips' names: two crossing lines, its name where it
// fits, amber along the top where a picture has no footage left and stands still. A fade is the clip's own corner darkened
// under a line that rises (or falls) to full; its handle shows on the clip under the pointer and on chosen ones.
import { itemEnd, type Item, type Track } from '@ovs/project'
import { canCut, trackCuts, type Cut } from '@ovs/project/cuts'
import { cutsOn, CUT_MIN_PX, FADE_MIN_PX, fadeHandleX } from './cuts'
import type { Ghost } from './dragPlan'
import type { Palette } from './draw'
import { visibleRange, xOf, type View } from './hitTest'
import { fitText, textWidth } from './text'

/** What the timeline tells the painter about them. */
export interface CutsShown {
  /** The chosen transitions, by the item before each. */
  chosen?: readonly string[]
  /** What a kind is called. */
  name?(kind: string): string
  /** The frames of it for which a picture stands still, null for none. */
  held?(cut: Cut): { from: number; to: number } | null
  /** The clip under the pointer: its fade handles show. */
  hover?: string | null
  /** A transition is dragged from the library over the cut after this item. */
  over?: string | null
}

export interface CutsPaint {
  ctx: CanvasRenderingContext2D
  view: View
  width: number
  pal: Palette
  hair: number
  snap(v: number): number
  selected: ReadonlySet<string>
  moved: ReadonlyMap<string, Ghost>
  shown?: ReadonlyMap<string, Item>
  opts: CutsShown
}

/** An item as a drag would leave it, long enough for where its ends are. */
function placed(item: Item, g: Ghost): Item {
  const len = g.end - g.start
  if (item.type === 'clip' && item.duration === undefined) return { ...item, start: g.start, out: item.in + len }
  return { ...item, start: g.start, duration: len } as Item
}

/** The track as it is shown now: what is dragged stands where it would land. */
function trackShown(p: CutsPaint, track: Track, all: readonly Track[]): Track {
  const touched = p.shown?.size || p.moved.size
  if (!touched) return track
  const items = track.items.filter((i) => !p.moved.has(i.id)).map((i) => p.shown?.get(i.id) ?? i)
  if (p.moved.size) {
    const from = new Map(all.flatMap((t) => t.items.map((i) => [i.id, i] as const)))
    for (const g of p.moved.values()) if (g.track === track.id) items.push(placed(from.get(g.item.id) ?? g.item, g))
    items.sort((a, b) => a.start - b.start)
  }
  return { ...track, items }
}

/** `box`: the clips' box on the row; `strip`: the height of their name strip, or of half the row where that is all. */
export function drawCuts(p: CutsPaint, track: Track, tracks: readonly Track[], box: { y: number; h: number }, stripOnly: boolean, stripH: number): void {
  const now = trackShown(p, track, tracks)
  const cuts = now === track ? cutsOn(track) : trackCuts(now)
  const top = box.y + (stripOnly ? p.snap(box.h / 2) : stripH)
  const h = box.y + box.h - top
  if (h < 4) return
  const { view, width } = p
  const [lo, hi] = visibleRange(now.items, view.startFrame, view.startFrame + width * view.framesPerPx)
  const edges = { into: new Set([...cuts.values()].map((c) => c.to.id)), out: new Set(cuts.keys()) }
  for (let k = lo; k < hi; k++) {
    const item = now.items[k]!
    if (!canCut(track, item)) continue
    drawFade(p, item, 'start', edges.into.has(item.id) ? null : (item.fadeIn ?? 0), top, h, stripOnly)
    drawFade(p, item, 'end', edges.out.has(item.id) ? null : (item.fadeOut ?? 0), top, h, stripOnly)
  }
  for (const cut of cuts.values()) drawCut(p, cut, top, h)
  if (p.opts.over) {
    const i = now.items.findIndex((x) => x.id === p.opts.over)
    if (i >= 0) {
      const x = p.snap(xOf(view, itemEnd(now.items[i]!)))
      p.ctx.fillStyle = p.pal.key
      p.ctx.fillRect(x - 2 * p.hair, box.y, 4 * p.hair, box.h)
    }
  }
}

function drawFade(p: CutsPaint, item: Item, edge: 'start' | 'end', frames: number | null, top: number, h: number, stripOnly: boolean): void {
  if (frames === null) return
  const { ctx, view, pal, hair, snap } = p
  const [l, r] = [snap(xOf(view, item.start)), snap(xOf(view, itemEnd(item))) - hair]
  if (r - l < 6) return
  const at = edge === 'start' ? l : r
  if (frames > 0) {
    const w = Math.min(r - l, frames / view.framesPerPx)
    const inner = edge === 'start' ? l + w : r - w
    ctx.beginPath()
    ctx.moveTo(at, top)
    ctx.lineTo(inner, top)
    ctx.lineTo(at, top + h)
    ctx.closePath()
    ctx.fillStyle = pal.cutGround
    ctx.fill()
    ctx.beginPath()
    ctx.moveTo(inner, top)
    ctx.lineTo(at, top + h)
    ctx.strokeStyle = pal.cutLine
    ctx.lineWidth = hair
    ctx.stroke()
  }
  if (stripOnly || r - l < FADE_MIN_PX || (!p.selected.has(item.id) && p.opts.hover !== item.id)) return
  const x = fadeHandleX(view, item, edge, frames)
  ctx.beginPath()
  ctx.arc(x, top + 2, 4, 0, Math.PI * 2)
  ctx.fillStyle = pal.cutHandle
  ctx.fill()
  ctx.strokeStyle = pal.keyEdge
  ctx.lineWidth = 1
  ctx.stroke()
}

function drawCut(p: CutsPaint, cut: Cut, top: number, h: number): void {
  const { ctx, view, pal, hair, snap, opts } = p
  const [l, r] = [snap(xOf(view, cut.start)), snap(xOf(view, cut.end))]
  if (r < 0 || l > p.width) return
  const w = Math.max(r - l, 2 * hair)
  const on = opts.chosen?.includes(cut.from.id)
  ctx.fillStyle = w < CUT_MIN_PX ? pal.cutLine : pal.cutGround
  if (w < CUT_MIN_PX) return ctx.fillRect(l, top, w, h)
  const y = top + hair
  const tall = h - 2 * hair
  ctx.save()
  ctx.beginPath()
  if (typeof ctx.roundRect === 'function') ctx.roundRect(l, y, w, tall, 3)
  else ctx.rect(l, y, w, tall)
  ctx.fill()
  ctx.strokeStyle = on ? pal.selection : pal.cutLine
  ctx.lineWidth = on ? 2 * hair : hair
  ctx.stroke()
  ctx.clip()
  // One picture going down as the other comes up.
  const name = opts.name?.(cut.transition.kind) ?? ''
  const worded = w >= textWidth(ctx, name) + 14 && tall >= 14 && name !== '' && cut.track.kind !== 'audio'
  ctx.strokeStyle = pal.cutLine
  ctx.lineWidth = hair
  const alpha = ctx.globalAlpha
  if (worded) ctx.globalAlpha = alpha * 0.35
  ctx.beginPath()
  ctx.moveTo(l, y)
  ctx.lineTo(l + w, y + tall)
  ctx.moveTo(l, y + tall)
  ctx.lineTo(l + w, y)
  ctx.stroke()
  ctx.globalAlpha = alpha
  const held = opts.held?.(cut)
  if (held) {
    ctx.fillStyle = pal.locked
    const px = (n: number) => n / view.framesPerPx
    if (held.to) ctx.fillRect(l, y, px(held.to), 3)
    if (held.from) ctx.fillRect(l + w - px(held.from), y, px(held.from), 3)
  }
  if (worded) {
    const text = fitText(ctx, name, w - 10)
    ctx.fillStyle = pal.cutInk
    ctx.fillText(text, snap(l + (w - textWidth(ctx, text)) / 2), snap(y + tall / 2 + 0.5))
  }
  ctx.restore()
}
