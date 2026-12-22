// Planning timeline edits: snapping, ripple, moving many items, paste, reorder, detached sound and links. Pure and
// browser-safe. A plan is a list of ops that `applyOps` takes as one batch; it never throws.
// Runtime imports: schema.ts and timemap.ts only.
import { itemEnd, type Item } from './schema.js'
import { clipSpeedMap, isReverse, keyTime, shownFrame } from './timemap.js'

/** The earliest frame a clip's start may be trimmed back out to: where the source begins. A clip with speed goes through
 *  its map: the start moves back `k` frames as its `speedCut` does, and is held at the last `k` whose first shown
 *  frame is still in the source (forward: >= 0; reversed: below `sourceFrames`, when known). */
export function startTrimLower(item: Item, sourceFrames?: number): number {
  if (item.type === 'clip') {
    const map = clipSpeedMap(item)
    if (map) {
      const rev = isReverse(map.speed)
      const ok = (k: number): boolean => {
        try {
          const f = shownFrame(rev, keyTime({ ...map, cut: map.cut - k }, 0))
          return rev ? sourceFrames === undefined || f <= sourceFrames - 1 : f >= 0
        } catch {
          return false
        }
      }
      // The first shown frame moves monotonically with k: the largest k (up to the timeline's start) that keeps it in.
      let lo = 0
      let hi = item.start
      if (ok(hi)) return 0
      while (hi - lo > 1) {
        const mid = lo + Math.floor((hi - lo) / 2)
        if (ok(mid)) lo = mid
        else hi = mid
      }
      return item.start - lo
    }
  }
  return item.type === 'clip' || item.type === 'sequence' ? Math.max(0, item.start - item.in) : 0
}

/** The latest frame a clip's end may be trimmed out to: where its source ends (`sourceFrames`). A clip with speed goes
 *  through its map: the largest length whose last shown frame is still in the source (forward: below `sourceFrames`,
 *  when known; reversed: >= 0). Other items, and a clip whose source length is not given, are not held. */
export function endTrimUpper(item: Item, sourceFrames?: number): number {
  if (item.type !== 'clip') return Infinity
  const map = clipSpeedMap(item)
  if (!map) return sourceFrames === undefined ? Infinity : item.start + (sourceFrames - item.in)
  const rev = isReverse(map.speed)
  if (!rev && sourceFrames === undefined) return Infinity
  const ok = (len: number): boolean => {
    try {
      const f = shownFrame(rev, keyTime(map, len - 1))
      return rev ? f >= 0 : f <= (sourceFrames as number) - 1
    } catch {
      return false
    }
  }
  const len = itemEnd(item) - item.start
  if (!ok(len)) return itemEnd(item) // already at (or past) the edge: never shrink it here
  // The last shown frame moves monotonically with the length: double past the edge, then halve back to it.
  let lo = len
  let hi = len * 2
  while (ok(hi) && hi < 2 ** 31) {
    lo = hi
    hi *= 2
  }
  while (hi - lo > 1) {
    const mid = lo + Math.floor((hi - lo) / 2)
    if (ok(mid)) lo = mid
    else hi = mid
  }
  return item.start + lo
}
