// @ts-nocheck From our website's first screen (lib/film/tape.ts, checked and tested there with three's types, which OVS does not carry).
// What happened to the film, moment by moment, so that one Undo runs all of it backwards, exactly. Pure.

const clamp = (x: number, a: number, b: number) => Math.max(a, Math.min(b, x));

export class Tape {
  /** The moment at which it tore; -1: it has not. */
  torn = -1;
  private moments: Float32Array[] = [];
  /** Seconds from one moment to the next. */
  private every = 1 / 60;
  private left = 0;

  /** `max`: moments kept. A longer story keeps every other one, and so on: it always has its beginning. */
  constructor(private readonly max = 600) {}

  /** The number of the last moment. */
  get last() {
    return this.moments.length - 1;
  }
  /** How long the story is. */
  get seconds() {
    return Math.max(0, this.last) * this.every;
  }

  /** Goes on by dt; `now` is asked for the moment only when one is due. */
  record(dt: number, now: () => Float32Array) {
    if (this.moments.length && (this.left += dt) < this.every) return;
    this.left = Math.min(this.left - this.every, this.every);
    if (this.moments.length === 0) this.left = 0;
    this.moments.push(now());
    if (this.moments.length <= this.max) return;
    this.moments = this.moments.filter((_, i) => i % 2 === 0);
    this.torn = this.torn < 0 ? -1 : this.torn >> 1;
    this.every *= 2;
  }

  /** From here on it is torn. */
  mark() {
    if (this.torn < 0) this.torn = Math.max(0, this.last);
  }

  /** How it was at `at` (between two moments, between them). */
  read(at: number, out: Float32Array): Float32Array {
    const x = clamp(at, 0, Math.max(0, this.last));
    const i = Math.floor(x);
    const [a, b] = [this.moments[i], this.moments[Math.min(this.last, i + 1)]];
    if (!a || !b) return out;
    for (let k = 0; k < out.length; k++) out[k] = a[k] + (b[k] - a[k]) * (x - i);
    return out;
  }
}

/** Backwards: which moment is shown when x (0..1) of the way back is done. It gathers speed, and comes in softly. */
export function backwards(x: number, last: number): number {
  const e = Math.pow(clamp(x, 0, 1), 0.85);
  return last * (1 - (e < 0.5 ? 4 * e * e * e : 1 - Math.pow(-2 * e + 2, 3) / 2));
}

/** How long the way back takes, in seconds: a long story does not take long. */
export const wayBack = (seconds: number) => clamp(0.75 + seconds / 3.2, 0.9, 2.1);
