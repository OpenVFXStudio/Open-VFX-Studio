// How much work the opening's film may be here: chosen from test drawings before it starts, lowered while it runs. Pure.

/** The levels tried, dearest first (scene.d.ts `draw`). */
export const LEVELS = [1, 0.6, 0.35, 0.15, 0] as const
/** One picture may take this long on the card (ms): two thirds of a 60 Hz picture. */
export const ROOM = 11
/** The cheapest one slower than this: no film here. */
export const TOO_SLOW = 14

/** `probe` draws the dearest moment at a level and gives its time in ms. Null: too slow for the film. The cheapest goes
 *  first: on a card that cannot do it, that is the only one that costs. */
export function levelFor(probe: (level: number) => number): number | null {
  const least = probe(0)
  if (least > TOO_SLOW) return null
  // Not even near: the dearer ones would only cost time.
  if (least > ROOM / 2) return 0
  for (const level of LEVELS) if (level === 0 || probe(level) <= ROOM) return level
  return 0
}

/** Watches the pictures come: three slow ones close together and the film does with less. */
export class Pace {
  private slow = 0
  constructor(
    public level: number,
    private readonly beat = 1000 / 60,
  ) {}
  /** `gap`: ms since the picture before. */
  frame(gap: number): number {
    this.slow = gap > this.beat * 1.6 ? this.slow + 1 : Math.max(0, this.slow - 0.25)
    if (this.slow >= 3) {
      this.slow = 0
      this.level = LEVELS.find((l) => l < this.level) ?? 0
    }
    return this.level
  }
}

/** The film's clock: a picture that was long in coming moves it by two of a screen's pictures, no more, so that nothing of
 *  the winding is skipped. */
export const STEP = 1 / 30
export const tick = (t: number, gapMs: number): number => t + Math.min(gapMs / 1000, STEP)

/** What Electron gives (blue, green, red, alpha) as a canvas takes it. In place. */
export function toRgba(bgra: Uint8Array): Uint8ClampedArray {
  const px = new Uint32Array(bgra.buffer, bgra.byteOffset, bgra.byteLength >> 2)
  for (let i = 0; i < px.length; i++) {
    const v = px[i]!
    px[i] = (v & 0xff00ff00) | ((v & 0xff) << 16) | ((v >>> 16) & 0xff)
  }
  return new Uint8ClampedArray(bgra.buffer, bgra.byteOffset, bgra.byteLength)
}
