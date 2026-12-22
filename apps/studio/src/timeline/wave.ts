// A waveform's peaks at any zoom: the loudest of a range without walking every one of its peaks. A long clip seen from
// afar has thousands of peaks under each pixel, so each list keeps coarser ones above it (the maximum of every 8).
const STEP = 8

const kept = new WeakMap<readonly number[], (readonly number[])[]>()

function levelsOf(peaks: readonly number[]): (readonly number[])[] {
  const have = kept.get(peaks)
  if (have) return have
  const levels: (readonly number[])[] = [peaks]
  for (let from = peaks; from.length > STEP; ) {
    const up: number[] = new Array(Math.ceil(from.length / STEP))
    for (let i = 0; i < up.length; i++) {
      let m = 0
      for (let k = i * STEP; k < Math.min(from.length, (i + 1) * STEP); k++) if (from[k]! > m) m = from[k]!
      up[i] = m
    }
    levels.push(up)
    from = up
  }
  kept.set(peaks, levels)
  return levels
}

/** The loudest peak in [i0, i1), clamped to the list; 0 when the range holds none. A long range is read from a coarser
 *  list, so it may take in a few peaks just outside its ends (well under a pixel's worth). */
export function loudest(peaks: readonly number[], i0: number, i1: number): number {
  let a = Math.max(0, i0)
  let b = Math.min(peaks.length, i1)
  if (b <= a) return 0
  const levels = levelsOf(peaks)
  let level = 0
  while (b - a > STEP * STEP && level + 1 < levels.length) {
    a = Math.floor(a / STEP)
    b = Math.ceil(b / STEP)
    level++
  }
  const list = levels[level]!
  let m = 0
  for (let i = a; i < b; i++) if (list[i]! > m) m = list[i]!
  return m
}
