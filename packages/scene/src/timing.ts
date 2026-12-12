// Pure sequencing helpers, shared by React (Series, Loop) and HTML scenes.
/** Which item of back-to-back durations plays at `frame`, and the frame inside it; null after the end. */
export function seriesAt(durations: number[], frame: number): { index: number; frame: number } | null {
  if (frame < 0) return null
  let from = 0
  for (let index = 0; index < durations.length; index++) {
    const d = durations[index]!
    if (frame < from + d) return { index, frame: frame - from }
    from += d
  }
  return null
}

/** The frame inside a loop of `duration` frames; null once `times` loops have played. */
export function loopFrame(frame: number, duration: number, times?: number): number | null {
  if (!(duration > 0)) return null
  if (times !== undefined && frame >= duration * times) return null
  return ((frame % duration) + duration) % duration
}

/** Start frame of item `index` when each starts `each` frames after the one before. */
export function stagger(index: number, each: number, start = 0): number {
  return start + index * each
}

/** Progress 0..1 of item `index` in a staggered reveal. */
export function staggerProgress(
  frame: number,
  index: number,
  opts: { each: number; duration: number; start?: number; easing?: (t: number) => number },
): number {
  const t = Math.min(1, Math.max(0, (frame - stagger(index, opts.each, opts.start ?? 0)) / opts.duration))
  return opts.easing ? opts.easing(t) : t
}
