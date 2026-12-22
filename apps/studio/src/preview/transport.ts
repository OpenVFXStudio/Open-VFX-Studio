// Where playback goes: on, to the end of what plays, or round again. And what waits at the start of a loop.
//
// A loop without a gap: an element that seeks back while it plays is silent and shows its old picture until the seek
// lands. So in the last seconds of a round, whatever shows at the loop's start gets a second element, paused and silent
// on that frame; when the loop starts again the two change places (`swapTwins`): the waiting one plays, the old one is
// paused, goes back to the start and waits for the next round.
import { create } from 'zustand'

/** The frames that play, `to` not included (timeline/marks.ts `playSpan`). */
export type Span = { from: number; to: number }
/** `stop`: playback ended there. `wrapped`: the loop started again. */
export type Advance = { pos: number; stop?: true; wrapped?: true }

/** How long before the loop starts again its first frames are made ready, in real seconds. */
const READY_SEC = 4

/**
 * The transport's place after `by` frames (negative: backwards) from `pos`. It ends where it crosses the end of
 * `span`, or at the end of the video (`end`, 0 for none) when the user took it past the span. Looping, the frames it ran
 * over are played from the other end, so every round has the same length.
 */
export function advance(pos: number, by: number, span: Span, end: number, loop: boolean): Advance {
  const next = pos + by
  if (end <= 0) return next < 0 ? { pos: 0, stop: true } : { pos: next }
  const length = Math.max(1, span.to - span.from)
  if (by >= 0) {
    const limit = pos < span.to ? span.to : end
    if (next < limit) return { pos: next }
    return loop ? { pos: span.from + ((next - limit) % length), wrapped: true } : { pos: Math.max(0, limit - 1), stop: true }
  }
  const limit = pos > span.from ? span.from : 0
  if (next > limit) return { pos: next }
  // Never the very end of the span, which is the frame after it.
  return loop ? { pos: span.to - Math.max(1e-3, (limit - next) % length), wrapped: true } : { pos: limit, stop: true }
}

/** Where Play starts from `at`: the span's start when the playhead is outside it, or on its last frame. */
export const playFrom = (at: number, span: Span): number => (span.to > 0 && (at < span.from || at >= span.to - 1) ? span.from : at)

/** Real seconds until a loop playing forward starts again. */
export const loopIn = (at: number, rate: number, span: Span, end: number, fps: number): number =>
  rate > 0 && end > 0 ? ((at < span.to ? span.to : end) - at) / (fps * rate) : Infinity
/** Whether it is near enough to its end for its start to be made ready. */
export const nearLoop = (at: number, rate: number, span: Span, end: number, fps: number): boolean => loopIn(at, rate, span, end, fps) <= READY_SEC

/** The items whose second element is the one that plays. In a store, not in the preview's own state: it changes in the
 *  same render as the playhead. */
export const useTwins = create<{ second: Readonly<Record<string, true>> }>(() => ({ second: {} }))
/** A media element on the stage, for the moment the loop starts again: it is told there and then, since the render that
 *  follows (new pictures, scenes) takes a frame or two, which is heard as a gap. `start` more than once is once. */
export type Hand = { item: string; parked: boolean; start(rate: number): void; stop(): void }
export const hands = new Set<Hand>()

/** What Chromium takes from `play()` to the first sound of a loaded element (15 to 35 ms, measured in the app): the
 *  waiting ones are started this much before the loop starts again. */
export const LEAD_SEC = 0.025
/** Starts the items' waiting elements in `sec` real seconds (0: at once). What it returns ends that: with `back` the loop
 *  does not come after all (a pause, a seek), and what has started waits again. */
export function startWaiting(ids: () => readonly string[], rate: number, sec: number): (back: boolean) => void {
  const start = () => {
    const now = ids()
    for (const h of hands) if (h.parked && now.includes(h.item)) h.start(rate)
  }
  const t = sec > 0 ? setTimeout(start, sec * 1000) : undefined
  if (t === undefined) start()
  return (back) => {
    clearTimeout(t)
    if (back) for (const h of hands) if (h.parked && ids().includes(h.item)) h.stop()
  }
}

/** The items' waiting elements play now (at the transport's `rate`), and the ones that played wait. */
export function swapTwins(ids: readonly string[], rate: number): void {
  if (!ids.length) return
  const now = [...hands].filter((h) => ids.includes(h.item))
  for (const h of now) if (h.parked) h.start(rate)
  for (const h of now) if (!h.parked) h.stop()
  const second = { ...useTwins.getState().second }
  for (const id of ids) {
    if (second[id]) delete second[id]
    else second[id] = true
  }
  useTwins.setState({ second })
}
