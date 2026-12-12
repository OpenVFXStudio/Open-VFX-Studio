// Paths and masks: stroke draw-on, morphing between two paths of the same shape, a circular reveal.
export function drawOn(length: number, progress: number): { strokeDasharray: string; strokeDashoffset: number } {
  const p = Math.min(1, Math.max(0, progress))
  return { strokeDasharray: String(length), strokeDashoffset: length * (1 - p) }
}

type Cmd = { cmd: string; nums: number[] }

function parsePath(d: string): Cmd[] {
  const out: Cmd[] = []
  const re = /([MmLlHhVvCcSsQqTtAaZz])|(-?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?)/g
  for (const m of d.matchAll(re)) {
    if (m[1]) out.push({ cmd: m[1], nums: [] })
    else if (out.length) out[out.length - 1]!.nums.push(parseFloat(m[2]!))
  }
  return out
}

const fmt = (v: number) => String(Math.round(v * 1000) / 1000)

/** The path between `from` and `to` at t 0..1. Both need the same commands with the same numbers of values. */
export function morph(from: string, to: string, t: number): string {
  const a = parsePath(from), b = parsePath(to)
  const shape = (p: Cmd[]) => p.map((c) => c.cmd).join(' ')
  if (shape(a) !== shape(b) || a.some((c, i) => c.nums.length !== b[i]!.nums.length)) {
    throw new Error(`morph: the paths do not have the same commands ("${shape(a)}" vs "${shape(b)}")`)
  }
  // An arc's large-arc and sweep flags (values 4 and 5 of each 7) are 0 or 1: they switch at the middle.
  const flag = (cmd: string, k: number) => (cmd === 'A' || cmd === 'a') && (k % 7 === 3 || k % 7 === 4)
  return a
    .map((c, i) =>
      c.cmd +
      c.nums
        .map((n, k) => {
          const to = b[i]!.nums[k]!
          return fmt(flag(c.cmd, k) ? (t < 0.5 ? n : to) : n + (to - n) * t)
        })
        .join(' '),
    )
    .join(' ')
}

/** A circle mask growing from (x, y) that covers the whole layer at progress 1. */
export function circleReveal(progress: number, at: { x?: string; y?: string } = {}): { clipPath: string } {
  const p = Math.min(1, Math.max(0, progress))
  return { clipPath: `circle(${Math.round(p * 142)}% at ${at.x ?? '50%'} ${at.y ?? '50%'})` }
}
