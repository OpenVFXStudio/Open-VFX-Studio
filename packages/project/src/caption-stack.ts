// Captions shown at the same time stand over each other instead of being drawn into each other. Where each goes is
// decided once for as long as it shows, over the whole timeline, so none jumps while it is read and the preview, a frame
// and every part of a render agree. Lengths are project pixels. The Rust twin is ovs-render caption_stack.rs;
// conformance/captions/stack.json pins both.
import { freshDy } from './caption-fresh.js'
import type { Layer } from './resolve.js'
import type { CaptionLook, Sequence } from './schema.js'

export type StackBox = { x: number; y: number; w: number; h: number }

/** A caption as the stack sees it, in the order they are drawn (the first caption track first). */
export type StackLine = {
  start: number
  end: number
  place: 'top' | 'middle' | 'bottom'
  /** Put where it is by hand (its look has a `dx` or `dy`): it stays there and the others step around it. */
  fixed: boolean
}

/** For each line, those that keep their place before it does: the ones shown at some moment with it that are put by hand,
 *  and those drawn before it. Empty for a line that is put by hand, and for one nobody shares a moment with. */
export function stackUnder(lines: readonly StackLine[]): number[][] {
  const out: number[][] = lines.map(() => [])
  const order = lines.map((_, i) => i).sort((a, b) => lines[a]!.start - lines[b]!.start || a - b)
  let open: number[] = []
  for (const i of order) {
    open = open.filter((j) => lines[j]!.end > lines[i]!.start)
    for (const j of open) {
      // `later` waits for `first`: a hand-put one is first, then the one drawn first.
      const [first, later] = lines[i]!.fixed === lines[j]!.fixed ? [Math.min(i, j), Math.max(i, j)] : lines[i]!.fixed ? [i, j] : [j, i]
      if (!lines[later]!.fixed) out[later]!.push(first)
    }
    open.push(i)
  }
  return out.map((u) => u.sort((a, b) => a - b))
}

/** Between two captions that stand over each other. */
const gapOf = (height: number): number => Math.max(2, Math.round(height * 0.008))

const meet = (a: StackBox, b: StackBox): boolean => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h

/** How far down (up below 0) `box` goes to be clear of `taken`: away from its edge of the frame, else the other way where
 *  that fits, else as far as the frame lets it. 0 when it is clear where it is. */
export function clearShift(box: StackBox, place: StackLine['place'], taken: readonly StackBox[], height: number): number {
  const gap = gapOf(height)
  const run = (up: boolean): number => {
    let y = box.y
    for (;;) {
      const hit = taken.find((t) => meet({ ...box, y }, t))
      if (!hit) return y
      y = up ? hit.y - gap - box.h : hit.y + hit.h + gap
    }
  }
  const fits = (y: number) => y >= 0 && y + box.h <= height
  if (!taken.some((t) => meet(box, t))) return 0
  const up = place === 'bottom'
  const first = run(up)
  if (fits(first)) return first - box.y
  const other = run(!up)
  if (fits(other)) return other - box.y
  return Math.max(0, Math.min(height - box.h, first)) - box.y
}

/** The shift of each line, worked out when asked for: `boxOf` measures a line where it stands alone, null when there is
 *  nothing to see of it. Only the lines one waits for are measured with it. */
export function stackShifts(lines: readonly StackLine[], boxOf: (i: number) => StackBox | null, height: number): (i: number) => number {
  const under = stackUnder(lines)
  const known = new Map<number, number>()
  const shift = (i: number): number => {
    const had = known.get(i)
    if (had !== undefined) return had
    let out = 0
    const box = under[i]!.length ? boxOf(i) : null
    if (box) {
      const taken = under[i]!.flatMap((j) => {
        const b = boxOf(j)
        return b ? [{ ...b, y: b.y + shift(j) }] : []
      })
      out = clearShift(box, lines[i]!.place, taken, height)
    }
    known.set(i, out)
    return out
  }
  return shift
}

/** Whether captions can meet at all: two caption tracks with lines on them that are shown. Asked before the whole
 *  timeline is resolved for them. */
export function mayStack(sequences: Iterable<Sequence>): boolean {
  let n = 0
  for (const s of sequences) for (const t of s.tracks) if (t.kind === 'caption' && !t.muted && t.items.length && ++n > 1) return true
  return false
}

/** `frame`: the project's picture; where a new track's words stand in it is nobody's own choice. */
export function stackLine(l: { start: number; end: number }, look: CaptionLook | undefined, frame: { width: number; height: number }): StackLine {
  const place = look?.place ?? 'bottom'
  const [dx, dy] = [look?.dx ?? 0, look?.dy ?? 0]
  return { start: l.start, end: l.end, place, fixed: dx !== 0 || (dy !== 0 && dy !== freshDy(place, frame)) }
}

/** The captions among a whole timeline's layers, in the order they are drawn. */
export const captionLayers = (layers: readonly Layer[]): Layer[] => layers.filter((l) => l.kind === 'caption')

/** Where the render writes a caption without a look (`drawtext`, compose/graph.rs), near enough to stack it: 56 px, never
 *  wrapped, its last line 12 % above the bottom, as wide as the frame. */
export function plainBox(text: string, frame: { width: number; height: number }): StackBox | null {
  if (!text.trim()) return null
  const h = text.split('\n').length * 74
  return { x: 0, y: Math.round(frame.height * 0.88) - h + 9, w: frame.width, h: h - 18 }
}
