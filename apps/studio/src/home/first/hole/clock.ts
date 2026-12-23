// @ts-nocheck From our website's first screen (lib/film/hole/clock.ts, checked and tested there with three's types, which OVS does not carry).
// All of the black hole is one line of time, T, from the word to the finished hole; Undo runs T back. After it comes one last
// movement, the eye's: it is first seen along its disc, and then from above, for it is the name's last letter, an O. Pure
// sums, no three.js.
const clamp = (x: number, a: number, b: number) => Math.max(a, Math.min(b, x));
export const lerp = (a: number, b: number, t: number) => a + (b - a) * t;
export const ss = (a: number, b: number, x: number) => {
  const t = clamp((x - a) / (b - a), 0, 1);
  return t * t * (3 - 2 * t);
};

/** All of it, in seconds. */
export const END = 6.4;
/** Then: how long it is seen along its disc, and how long the eye takes to rise above it. */
export const HOLD = 1.7;
export const RISE = 2.5;
/** When the wall begins to give; when the film leaves its loop; how fast it goes in (scene units a second). */
export const PULL = 0.36;
export const LEAVE = 1.15;
export const SPEED = 15;

/** The wall's own time: it tears in full time and is drawn away slowly, as silk is filmed. */
export const silk = (T: number) => {
  const t = T - PULL;
  return t < 0.42 ? t : 0.42 + (t - 0.42) * 0.42;
};
/** How far the film has gone in; `start`: over how much of its length it gathers speed. */
export const drawnIn = (T: number, start: number) => {
  const x = Math.max(0, T - LEAVE);
  const up = (2 * start) / SPEED;
  return x < up ? (x * x * SPEED) / (2 * up) : start + (x - up) * SPEED;
};
/** How the disc lies: turned up from the eye's line and rolled over, in radians. `above`: how far the eye has risen, 0..1. */
export function lies(T: number, above: number, tall: boolean) {
  return {
    tilt: lerp(tall ? 0.62 : 0.5, lerp(tall ? 0.36 : 0.34, 0.88, above), ss(2.6, 5.9, T)),
    roll: lerp(0.05, lerp(tall ? 0.86 : 0.2, tall ? 0.5 : 0.14, above), ss(1.2, 5.6, T)),
  };
}

export class Clock {
  T = 0;
  /** 1: it goes on, -1: it runs back, 0: it is not. */
  dir: -1 | 0 | 1 = 0;
  /** How far the eye has risen, 0..1. */
  risen = 0;
  private since = 0;
  private back = { from: 0, t: 0, quick: 1, rose: 0 };

  /** All of it is there. */
  get full() {
    return this.T >= END && this.dir >= 0;
  }
  go() {
    if (!this.T) [this.T, this.since, this.risen] = [1e-4, 0, 0];
    this.dir = 1;
  }
  recall(quick: number) {
    if (!this.T) return;
    if (this.dir < 0) {
      // (Asked again, more quickly: the rest of it goes so.)
      if (quick < this.back.quick) this.back = { from: this.T, t: 0, quick, rose: this.risen };
      return;
    }
    this.dir = -1;
    this.back = { from: this.T, t: 0, quick, rose: this.risen };
  }
  reset() {
    this.T = this.dir = this.since = this.risen = 0;
  }
  /** Answers whether it has come back to nothing. */
  step(dt: number, still: boolean): boolean {
    if (this.dir > 0) this.T = still ? END : Math.min(END, this.T + dt);
    else if (this.dir < 0) {
      const { back } = this;
      back.t += dt;
      // Time runs back: it hesitates, rushes, and comes in softly.
      const x = still ? 1 : clamp(back.t / ((0.7 + 2.3 * (back.from / END)) * back.quick), 0, 1);
      this.T = back.from * (1 - x * x * (3 - 2 * x) * (0.75 + 0.25 * x));
      if (x >= 1) {
        this.reset();
        return true;
      }
      // (On the way back the eye comes down first.)
      this.risen = back.rose * (1 - ss(0, 0.8 * back.quick, back.t));
      return false;
    }
    this.since = this.full ? this.since + dt : 0;
    const x = still ? 1 : clamp((this.since - HOLD) / RISE, 0, 1);
    // (Called back halfway through Undo: the eye goes on down, and rises again in its time.)
    this.risen = Math.max(this.full ? this.risen : this.risen * Math.exp(-dt * 4), x * x * x * (x * (6 * x - 15) + 10));
    return false;
  }
}
