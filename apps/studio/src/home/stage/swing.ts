// How the letters of the name move: thirteen heavy things, each on a spring of its own in all six ways it can move. Pure
// sums: stage.ts stands the shapes where this says. A hand goes through them: near it a letter turns away and
// tips back; what it brings in speed goes into them, along its whole way, so that the fastest sweep misses none. They ring
// out in two or three swings, and always come home.

/** Tipped (about x), turned (about y), rolled (about z), and moved along x, y, z. */
export const WAYS = 6;
/** How fast each swings (radians a second, for a letter of common weight), how much of it is lost, how far it may go. */
const FAST = [13, 13, 15, 17, 17, 14];
const LOST = [0.23, 0.21, 0.26, 0.3, 0.3, 0.26];
const MAX = [0.95, 1.1, 0.5, 1.5, 1.5, 2.2];
/** How much of its neighbours' movement a letter takes on. */
const LINK = [0.2, 0.42, 0, 0.12, 0, 0.3];
/** Its weight: how much of a block there is of it. */
const HEAVY: Record<string, number> = { I: 0.55, V: 0.85, F: 0.85, T: 0.85, X: 0.95, E: 1, P: 1, S: 1.05, N: 1.1, U: 1.2, D: 1.3, O: 1.35 };
/** Pressed: how deep, for how long at least (a tap is felt too), and from how far on it is dragged. */
const DEEP = -1.75;
const DOWN = 0.085;
const DRAG = 0.22;

export interface Body {
  /** Its middle and size; the line it is in; its place in the name. */
  x: number;
  y: number;
  w: number;
  h: number;
  row: number;
  order: number;
  heavy: number;
  /** Where it is in each of its ways, and how fast. */
  q: number[];
  v: number[];
  /** Until it is told of again that it was struck. */
  quiet: number;
  /** What holds it away from its place, by name: six numbers each, one for every way it can move. */
  forces?: Record<string, readonly number[]>;
}
export interface Hand {
  x: number;
  y: number;
  vx: number;
  vy: number;
}

const clamp = (x: number, a: number, b: number) => Math.max(a, Math.min(b, x));
const smooth = (x: number) => {
  const t = clamp(x, 0, 1);
  return t * t * (3 - 2 * t);
};
export const weigh = (c: string) => HEAVY[c] ?? 1;

const ZERO: readonly number[] = new Array<number>(WAYS).fill(0);

export class Swing<B extends Body = Body> {
  all: B[] = [];
  /** How much of a hand they feel (a happening may be the stronger of the two), 0..1. */
  touch = 1;
  /** What they stand in, if not air: so much of their springs is left in it, and of what those lose. */
  medium: { stiff: number; lost: number } | null = null;
  /** A letter was struck, this hard (1: a sweep goes by; 3: about the most). */
  onStruck: (l: B, hard: number) => void = () => {};
  /** The letter that is held down, since when, from where, where to; let go, but not yet down long enough. */
  private held: { l: B; t: number; x: number; y: number; dx: number; dy: number; off: boolean } | null = null;
  private was: { x: number; y: number } | null = null;
  /** The ripple that shows, once, that they are loose: how far it has come. */
  private wave = -1;
  /** Nothing moves. */
  asleep = true;
  /** Under a hand that rests they lean, but none moves any more: nothing new to draw. */
  still = false;

  /**
   * Holds a letter away from its place, under a name: where its springs come to rest by it, in each of its six ways. All the
   * forces on it are added up, and the hand's own on top of them. Null: that force is gone, and it swings back.
   */
  force(l: B, name: string, six: readonly number[] | null) {
    if (six) (l.forces ??= {})[name] = six;
    else if (l.forces && name in l.forces) {
      delete l.forces[name];
      if (!Object.keys(l.forces).length) delete l.forces;
    } else return;
    this.asleep = false;
  }

  get pressed() {
    return this.held !== null && !this.held.off;
  }

  at(x: number, y: number) {
    return this.all.find((b) => Math.abs(x - b.x) < b.w * 0.55 && Math.abs(y - b.y) < b.h * 0.53);
  }
  /** Presses the letter at x, y; answers whether there is one. */
  press(x: number, y: number): boolean {
    const l = this.at(x, y);
    if (!l) return false;
    this.held = { l, t: 0, x, y, dx: 0, dy: 0, off: false };
    l.v[5]! -= 16;
    // (The side it is pressed on goes back the most.)
    l.v[0]! -= clamp((y - l.y) / l.h, -0.5, 0.5) * 9;
    l.v[1]! += clamp((x - l.x) / l.w, -0.5, 0.5) * 9;
    this.asleep = false;
    this.struck(l, 1.6);
    return true;
  }
  /** Lets it go: it springs out, and those beside it feel it. */
  release() {
    if (this.held) this.held.off = true;
  }

  /** A small wave from the first letter to the last, once; not while anything moves. Answers whether it goes. */
  ripple() {
    if (this.held || !this.asleep) return false;
    this.wave = 0;
    this.asleep = false;
    return true;
  }

  private struck(l: B, hard: number) {
    if (l.quiet > 0) return;
    l.quiet = 0.28;
    this.onStruck(l, Math.min(3, hard));
  }

  step(dt: number, hand: Hand | null) {
    const { all } = this;
    if (dt <= 0) return;
    if (!hand || !this.was) this.was = hand && { x: hand.x, y: hand.y };
    if (this.asleep && !hand && !this.medium) return;
    this.asleep = false;
    if (this.held) this.hold(dt, hand);
    if (hand && this.was && !this.held) this.sweep(hand, this.was);
    if (hand) this.was = { x: hand.x, y: hand.y };
    if (this.wave >= 0) this.roll(dt);

    // Where each would rest, by all that holds it.
    const rests = all.map(({ forces }) => {
      const list = forces ? Object.values(forces) : [];
      return list.length ? ZERO.map((_, k) => list.reduce((sum, f) => sum + f[k]!, 0)) : ZERO;
    });
    // Never more than a few of them far out: the more there are, the sooner they are taken home.
    const out = all.reduce((n, l, i) => n + smooth((Math.abs(l.q[1]! - rests[i]![1]!) + Math.abs(l.q[0]! - rests[i]![0]!) - 0.35) / 0.35), 0);
    const calmer = 1 + 0.5 * Math.max(0, out - 3);
    const { stiff, lost } = this.medium ?? { stiff: 1, lost: 1 };
    const n = Math.max(2, Math.ceil(dt / 0.008));
    const h = dt / n;
    let most = this.medium || rests.some((r) => r !== ZERO) ? 1 : 0;
    for (let s = 0; s < n; s++)
      for (let i = 0; i < all.length; i++) {
        const l = all[i]!;
        const [a, b] = [all[i - 1]?.row === l.row ? all[i - 1]! : null, all[i + 1]!?.row === l.row ? all[i + 1]! : null];
        const at = rests[i]!;
        const [want, held] = this.wants(l, hand, !!a && !!b);
        for (let k = 0; k < WAYS; k++) {
          const w = FAST[k]! / Math.sqrt(l.heavy);
          const kk = w * w * (held && k > 2 ? 2.2 : 1) * stiff;
          let f = kk * (want[k]! + at[k]! - l.q[k]!) - 2 * (held ? 0.55 : LOST[k]! * calmer) * lost * w * l.v[k]!;
          // (Turned so far that it can hardly be read, it is held back the harder.)
          if (k < 2 && Math.abs(l.q[k]!) > 0.72) f -= w * w * 4 * (l.q[k]! - Math.sign(l.q[k]!) * 0.72);
          if (LINK[k] && !held) for (const [o, r] of [[a, rests[i - 1]], [b, rests[i + 1]]] as const) if (o && r) f += w * w * stiff * LINK[k]! * (o.q[k]! - r[k]! - (l.q[k]! - at[k]!));
          l.v[k]! += f * h;
          l.q[k]! += l.v[k]! * h;
          if (Math.abs(l.q[k]!) > MAX[k]!) {
            l.q[k] = Math.sign(l.q[k]!) * MAX[k]!;
            l.v[k]! *= -0.25;
          }
        }
      }
    let fastest = 0;
    for (const l of all) {
      l.quiet -= dt;
      for (const v of l.v) fastest = Math.max(fastest, Math.abs(v));
      for (let k = 0; k < WAYS; k++) most = Math.max(most, Math.abs(l.q[k]!) * 4, Math.abs(l.v[k]!));
    }
    this.still = !this.medium && this.wave < 0 && fastest < 0.012;
    if (!hand && !this.held && this.wave < 0 && most < 0.012) {
      for (const l of all) [l.q, l.v] = [l.q.fill(0), l.v.fill(0)];
      this.asleep = true;
    }
  }

  private readonly want = new Array<number>(WAYS).fill(0);
  /** Where it would be, by the hand that is near it or on it. */
  private wants(l: B, hand: Hand | null, beside: boolean): [number[], boolean] {
    const { want: t, held } = this;
    t.fill(0);
    if (held?.l === l) {
      const far = Math.hypot(held.dx, held.dy);
      const k = 1 / (1 + far / 2.6);
      const drawn = smooth((far - DRAG) / 0.5);
      [t[3], t[4]] = [held.dx * k * drawn, held.dy * k * drawn];
      t[5] = DEEP + (0.75 - DEEP) * drawn;
      t[2] = -held.dx * 0.09 * drawn;
      t[1] = held.dx * 0.3 * drawn;
      t[0] = -held.dy * 0.2 * drawn;
      return [t, true];
    }
    if (!hand || held) return [t, false];
    const [dx, dy] = [(hand.x - l.x) / (l.w * 0.62), (hand.y - l.y) / (l.h * 0.62)];
    const r = dx * dx + dy * dy;
    if (r > 9) return [t, false];
    const g = Math.exp(-r * 0.85) * this.touch;
    // The side the hand is on goes back.
    // (One at an end of its line has a neighbour on one side only to hold it back.)
    t[0] = -dy * 1.6 * g * (beside ? 1 : 0.86);
    t[1] = dx * 2.5 * g * (beside ? 1 : 0.77);
    t[3] = -dx * 0.2 * g;
    t[4] = -dy * 0.1 * g;
    t[5] = -0.75 * g;
    return [t, false];
  }

  /** What a hand brings in speed, along the way it came since the last frame. */
  private sweep(hand: Hand, from: { x: number; y: number }) {
    const [sx, sy] = [hand.x - from.x, hand.y - from.y];
    const way = Math.hypot(sx, sy);
    if (way < 1e-4) return;
    const speed = Math.hypot(hand.vx, hand.vy);
    const n = Math.min(12, Math.ceil(way / 0.3));
    for (const l of this.all) {
      let along = 0;
      let [ox, oy] = [0, 0];
      for (let i = 1; i <= n; i++) {
        const [dx, dy] = [(from.x + (sx * i) / n - l.x) / l.w, (from.y + (sy * i) / n - l.y) / l.h];
        const g = Math.exp(-(dx * dx + dy * dy) * 2.6);
        along += g / n;
        ox += (dx * g) / n;
        oy += (dy * g) / n;
      }
      if (along < 0.01) continue;
      const k = (Math.min(way, 4) * along * this.touch) / l.heavy;
      const { v } = l;
      v[0] = clamp(v[0]! - hand.vy * k * 0.34, -12, 12);
      v[1] = clamp(v[1]! + hand.vx * k * 0.42, -16, 16);
      v[2] = clamp(v[2]! + ((ox * hand.vy - oy * hand.vx) / along) * k * 0.26, -6, 6);
      v[3] = clamp(v[3]! + hand.vx * k * 0.06, -5, 5);
      v[4] = clamp(v[4]! + hand.vy * k * 0.05, -4, 4);
      v[5] = clamp(v[5]! - speed * k * 0.24, -14, 14);
      if (speed * along > 6) this.struck(l, (speed * along) / 9);
    }
  }

  private hold(dt: number, hand: Hand | null) {
    const p = this.held!;
    p.t += dt;
    if (hand && !p.off) [p.dx, p.dy] = [hand.x - p.x, hand.y - p.y];
    if (!hand) p.off = true;
    if (!p.off || p.t < DOWN) return;
    // Let go: it brings its own spring out; the ones beside it are knocked, away from it.
    const { l } = p;
    this.held = null;
    this.was = hand && { x: hand.x, y: hand.y };
    const back = Math.min(1, Math.abs(l.q[5]!) / 1.4 + Math.hypot(l.q[3]!, l.q[4]!) / 1.6);
    this.strike(l.x, l.y, 0, 0, 0, 1, (o, g, ox) => {
      if (o === l) return;
      o.v[1]! -= Math.sign(ox) * 15 * back * g;
      o.v[3]! -= Math.sign(ox) * 1.6 * back * g;
      o.v[5]! += 8 * back * g;
    });
    this.struck(l, 1 + 2 * back);
  }

  private roll(dt: number) {
    const was = this.wave;
    this.wave += dt * 15;
    for (const l of this.all) {
      if (l.order < was || l.order >= this.wave) continue;
      l.v[1]! += 4.4;
      l.v[0]! -= 1.2;
      l.v[5]! += 2.6;
    }
    if (this.wave > this.all.length) this.wave = -1;
  }

  /** Something at x, y strikes with this: a push along x, y, z. The nearer, the more. (Or `each` says what it does.) */
  strike(x: number, y: number, px: number, py: number, pz: number, reach = 1, each?: (l: B, g: number, dx: number) => void) {
    this.asleep = false;
    for (const l of this.all) {
      const dx = (x - l.x) / (l.w * reach);
      const dy = (y - l.y) / (l.h * reach);
      const g = Math.exp(-(dx * dx + dy * dy) * (each ? 0.9 : 2.4));
      if (g < 0.02) continue;
      if (each) {
        each(l, g, dx);
        continue;
      }
      const [ox, oy] = [clamp((x - l.x) / l.w, -0.5, 0.5), clamp((y - l.y) / l.h, -0.5, 0.5)];
      l.v[0]! += (oy * pz * 1.5 - py * 0.35) * g;
      l.v[1]! += (-ox * pz * 1.5 + px * 0.5) * g;
      l.v[2]! += (ox * py - oy * px) * 0.45 * g;
      l.v[3]! += px * 0.22 * g;
      l.v[4]! += py * 0.22 * g;
      l.v[5]! += pz * g;
    }
  }
}
