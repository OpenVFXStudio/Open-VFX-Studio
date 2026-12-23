// @ts-nocheck From our website's first screen (lib/film/flood/drops.ts, checked and tested there with three's types, which OVS does not carry).
// Drops in the air. Each is thrown once, and where it is follows from the clock alone, forwards as backwards; so nothing is
// worked out for one that flies. Kept in a ring: the oldest makes room. Pure numbers; spray.ts draws them.

/** How things fall here, units a second a second. */
export const FALL = 15;

export class Drops {
  /** x, y, z and when; how it was flung and how large it is. */
  readonly from: Float32Array;
  readonly flung: Float32Array;
  /** How many were thrown in all. */
  thrown = 0;
  /** What was written since the last look: from which drop, how many (it may go round the end). */
  private fresh = 0;

  constructor(readonly most: number) {
    this.from = new Float32Array(most * 4);
    this.flung = new Float32Array(most * 4);
  }

  /** How many there are to be drawn. */
  get count() {
    return Math.min(this.thrown, this.most);
  }

  throw(x: number, y: number, z: number, vx: number, vy: number, vz: number, r: number, clock: number) {
    const o = (this.thrown++ % this.most) * 4;
    const { from, flung } = this;
    from[o] = x;
    from[o + 1] = y;
    from[o + 2] = z;
    from[o + 3] = clock;
    flung[o] = vx;
    flung[o + 1] = vy;
    flung[o + 2] = vz;
    flung[o + 3] = r;
    this.fresh = Math.min(this.most, this.fresh + 1);
  }

  /** Tells the pieces that were written since the last time, so that only they go to the graphics chip. */
  written(each: (first: number, count: number) => void) {
    const { fresh, most, thrown } = this;
    if (!fresh) return;
    this.fresh = 0;
    const end = ((thrown - 1) % most) + 1;
    if (end >= fresh) return each(end - fresh, fresh);
    each(0, end);
    each(most - (fresh - end), fresh - end);
  }

  /** It begins now: what was thrown while it was awaited, `ago` seconds long, flies on, on the new clock. */
  begin(ago: number) {
    this.thrown = ago > 0 ? this.count : 0;
    for (let i = 0; i < this.thrown; i++) this.from[i * 4 + 3] -= ago;
    this.flung.fill(0, this.thrown * 4);
    this.fresh = this.most;
  }
  /** It is run back: what was thrown before it began has no place in that. Or it comes again from the moment `after`: nor has what was thrown later. */
  forget(after = Infinity) {
    for (let o = 0; o < this.most * 4; o += 4) if (this.from[o + 3] < 0 || this.from[o + 3] > after) this.flung[o + 3] = 0;
    this.fresh = this.most;
  }
  clear() {
    this.thrown = 0;
    this.flung.fill(0);
    this.fresh = this.most;
  }
}
