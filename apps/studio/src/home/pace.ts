// Whether the home screen draws fast enough here. A screen, or a laptop saving its battery, may show only 30 pictures a
// second: each then takes twice as long, and nothing is slow. So the screen's own beat is taken first, while nothing is drawn.

/** From frames in which nothing was drawn (ms): how long this screen takes from one to the next. */
export function beatOf(bare: readonly number[]): number {
  if (bare.length < 4) return 1000 / 60
  // The quick ones say it: the others had work in them.
  const quick = [...bare].sort((a, b) => a - b)[bare.length >> 2]!
  return quick > 29 && quick < 38 ? 1000 / 30 : 1000 / 60
}

/** Told of every drawn frame; answers `calm` once when plainer pixels are called for, `stop` when those are too slow too. */
export class Pace {
  private frames: number[] = []
  private calmed = false
  constructor(private readonly beat: number) {}
  frame(ms: number): 'calm' | 'stop' | null {
    // (A pause is no slow frame: the window was away, or a project was being read.)
    if (ms > 250) return null
    this.frames.push(ms)
    if (this.frames.length < 40) return null
    const middle = this.frames.sort((a, b) => a - b)[20]!
    this.frames = []
    if (middle <= Math.max(29, this.beat * 1.3)) return null
    if (this.calmed) return 'stop'
    this.calmed = true
    return 'calm'
  }
}

/** Listens to the screen until it is stopped, which answers its beat. */
export function listen(): () => number {
  const bare: number[] = []
  let last = 0
  let raf = requestAnimationFrame(function next(t) {
    if (last) bare.push(t - last)
    last = t
    raf = requestAnimationFrame(next)
  })
  return () => {
    cancelAnimationFrame(raf)
    return beatOf(bare.slice(-60))
  }
}

/** How long, in ms, until a loop `length` seconds long that is at `now` shows the moment `from` again. */
export function untilCover(now: number, from: number, length: number): number {
  return length > 0 ? ((((from - now) % length) + length) % length) * 1000 : 0
}
