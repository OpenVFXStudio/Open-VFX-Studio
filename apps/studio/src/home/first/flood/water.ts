// @ts-nocheck From our website's first screen (lib/film/flood/water.ts, checked and tested there with three's types, which OVS does not carry).
// The water, seen from the side: columns that stand beside one another and push. It breaks in on the right along the floor,
// runs across, comes back as a wave, and fills up; the letters stand in its way. All of the rise is kept, so that Undo is the
// same thing run back. Pure sums: what it throws up and what it strikes it only says.
import { between, clamp, lerp, ss, type Chance } from './sums';

/** The clock's marks, in seconds: it comes in; the line leaves over the top; all is sea. */
export const IN = 0.16;
export const OVER = 3.55;
export const END = 5.9;
/** So long the water itself is worked out. */
export const FILLS = OVER + 0.5;
/** Where the front glass stands. */
export const GLASS = 2.75;
const G = 25;
const FASTEST = 19;
/** So many rows a second are kept of the rise. */
const KEEPS = 61;

/** The tank: half its width, its floor, and how high it stands when it is over the top. */
export interface Tank {
  half: number;
  floor: number;
  full: number;
}
/** What stands in its way: a letter, its middle and its size. */
export interface Post {
  x: number;
  y: number;
  w: number;
  h: number;
}
export interface Told {
  /** A drop flies. */
  throw: (x: number, y: number, z: number, vx: number, vy: number, vz: number, r: number) => void;
  /** The water has come to the foot of a post, rising so fast. */
  strike: (i: number, up: number) => void;
}

export class Water {
  /** Each column: how high, how foamy; and how fast it goes from the one before into it. */
  readonly h: Float32Array;
  readonly v: Float32Array;
  readonly foam: Float32Array;
  /** How high each is seen to stand: the sums throw it up a wall from one picture to the next, and it climbs there. */
  private readonly seen: Float32Array;
  /** The line as it is drawn: heights in the scene, with the hollow curve that a front has. */
  readonly line: Float32Array;
  /** How far a front leans over, -1 to 1. */
  tilt = 0;
  tank: Tank = { half: 8, floor: -5, full: 10 };
  private posts: Post[] = [];

  private readonly was: Float32Array;
  private readonly into: Float32Array;
  private readonly flux: Float32Array;
  private readonly spare: Float32Array;
  private readonly hit = new Set<number>();
  /** The rise, kept: when, how it leaned, all heights, all foam and all that was seen of the heights; one row after another. */
  private readonly when: Float32Array;
  private readonly leant: Float32Array;
  private readonly kept: Float32Array;
  private rows = 0;

  constructor(
    /** How many columns. */
    readonly n: number,
    private readonly lite: boolean,
    private readonly told: Told,
    private readonly chance: Chance = Math.random,
  ) {
    const arr = (k = n) => new Float32Array(k);
    this.seen = arr();
    [this.h, this.v, this.foam, this.line, this.was, this.into, this.flux, this.spare] = [arr(), arr(n + 1), arr(), arr(), arr(), arr(), arr(n + 1), arr()];
    const rows = Math.ceil(FILLS * KEEPS) + 4;
    [this.when, this.leant, this.kept] = [arr(rows), arr(rows), arr(rows * n * 3)];
  }

  /** The tank has another size (the window has): what is in it, and what is kept of it, stands as high as it did for that. */
  size(tank: Tank, posts: Post[]) {
    const k = tank.full / this.tank.full;
    for (let i = 0; i < this.n; i++) [this.h[i], this.seen[i]] = [this.h[i] * k, this.seen[i] * k];
    for (let r = 0; r < this.rows; r++) for (const part of [0, 2]) for (let i = 0; i < this.n; i++) this.kept[(r * 3 + part) * this.n + i] *= k;
    [this.tank, this.posts] = [tank, posts];
    for (let i = 0; i < this.n; i++) this.was[i] = tank.floor + this.h[i];
  }

  /** Dry, at once. */
  reset() {
    this.h.fill(0);
    this.seen.fill(0);
    this.v.fill(0);
    this.foam.fill(0);
    this.was.fill(this.tank.floor);
    this.line.fill(this.tank.floor);
    this.hit.clear();
    this.rows = 0;
    this.tilt = 0;
  }
  empty() {
    this.h.fill(0);
    this.seen.fill(0);
    this.foam.fill(0);
  }
  /** Over the top everywhere; its foam goes. */
  stand(dt: number) {
    const e = Math.exp(-dt * 2);
    this.h.fill(this.tank.full * 1.12);
    this.climb(dt);
    for (let i = 0; i < this.n; i++) this.foam[i] *= e;
  }

  /** The column at x. */
  column(x: number) {
    const { half } = this.tank;
    return ((x + half) / (2 * half)) * this.n;
  }
  /** How high the drawn line stands at x. */
  at(x: number) {
    const q = clamp(this.column(x) - 0.5, 0, this.n - 1.001);
    const i = Math.floor(q);
    return this.line[i] + (this.line[i + 1] - this.line[i]) * (q - i);
  }
  /** It is pushed along at x. */
  push(x: number, by: number) {
    const i = clamp(Math.round(this.column(x)), 2, this.n - 3);
    for (let k = Math.max(1, i - 5); k <= Math.min(this.n - 1, i + 5); k++) this.v[k] += by;
  }

  /** Goes on by dt from the moment T of its clock. */
  fill(dt: number, T: number) {
    const { n, h, v, foam, into, tank } = this;
    const dx = (2 * tank.half) / n;
    // How much ought to be in it by now.
    const x = clamp((T - IN) / (OVER - IN), 0, 1.4);
    const want = tank.full * Math.min(1.12, 0.05 * ss(0, 0.2, x) * (1 - x) + Math.pow(x, 1.4));
    let sum = 0;
    for (let i = 0; i < n; i++) sum += h[i];
    const owe = Math.max(0, want * n - sum);
    // It comes in on the right, hard, along the floor; later from under everywhere.
    const wide = lerp(0.13, 0.7, ss(0.2, 0.7, x));
    const even = ss(0.62, 0.95, x);
    let w = 0;
    for (let i = 0; i < n; i++) {
      const r = (1 - (i + 0.5) / n) / wide;
      w += into[i] = (1 - even) * Math.exp(-r * r) + even;
    }
    const jet = 15 * (1 - ss(0.1, 0.4, x)) * ss(IN, IN + 0.05, T);
    const steps = Math.max(1, Math.ceil(dt / ((0.45 * dx) / 21)));
    const s = dt / steps;
    const slow = 0.18 + 0.5 * even + 0.35 * ss(0.25, 0.6, x);
    for (let i = 0; i < n; i++) into[i] *= owe / w / steps;
    for (let k = 0; k < steps; k++) this.run(s, dx, slow, jet);
    this.climb(dt, T);
    this.pass(dt);
    this.froth(dt, dx, even);
    this.lean(dt, dx);
    const last = this.rows - 1;
    if ((last < 0 || T - this.when[last] > 1 / KEEPS) && this.rows < this.when.length) {
      this.when[this.rows] = T;
      this.leant[this.rows] = this.tilt;
      this.kept.set(h, this.rows * n * 3);
      this.kept.set(foam, (this.rows * 3 + 1) * n);
      this.kept.set(this.seen, (this.rows++ * 3 + 2) * n);
    }
  }

  /** What is seen goes up with the sums, but near a wall no faster than water climbs. (It comes in at the right one: that
   *  is a wall only once the wave is back.) It goes down with them at once. */
  private climb(dt: number, T = OVER) {
    const { n, h, seen } = this;
    for (let i = 0; i < n; i++) {
      const wall = (T > 1.7 ? Math.min(i, n - 1 - i) : i) / n;
      const fast = wall > 0.45 ? Infinity : 9 + 160 * Math.pow(wall / 0.45, 3);
      seen[i] = Math.min(h[i], seen[i] + fast * dt);
    }
  }

  /** One small step of shallow water. */
  private run(s: number, dx: number, slow: number, jet: number) {
    const { n, h, v, flux, into } = this;
    const k = s / dx;
    // (Broad columns even out sooner by themselves.)
    const soft = this.lite ? 0.065 : 0.11;
    const keep = 1 - s * slow;
    const drag = s * 0.05;
    const near = jet > 0 ? Math.ceil(n * 0.88) : n;
    for (let i = 0; i < n; i++) h[i] += into[i];
    for (let i = 1; i < n; i++) {
      const a = h[i - 1];
      const b = h[i];
      if (a < 1e-3 && b < 1e-3) {
        v[i] = 0;
        continue;
      }
      let u = v[i];
      u -= k * (G * (b - a) + u * (u > 0 ? u - v[i - 1] : v[i + 1] - u));
      if (i > near) u += (-jet * ss(0, 0.11, 1 - i / n) - u) * Math.min(1, s * 16);
      u *= keep - drag / (0.08 + a + b);
      v[i] = u > FASTEST ? FASTEST : u < -FASTEST ? -FASTEST : u;
    }
    v[0] = v[n] = 0;
    for (let i = 1; i < n; i++) flux[i] = v[i] * (v[i] > 0 ? h[i - 1] : h[i]);
    for (let i = 0; i < n; i++) {
      const y = h[i] - k * (flux[i + 1] - flux[i]);
      h[i] = y > 0 ? y : 0;
    }
    let p = h[0];
    for (let i = 1; i < n - 1; i++) {
      const c = h[i];
      h[i] = c + soft * (p + h[i + 1] - 2 * c);
      p = c;
    }
  }

  /** The letters stand in its way: what comes up under one goes out at its sides, and shoots up in the gaps. */
  private pass(dt: number) {
    const { n, h, v, posts, tank, hit } = this;
    for (let p = 0; p < posts.length; p++) {
      const l = posts[p];
      const foot = l.y - l.h / 2;
      const a = clamp(Math.round(this.column(l.x - l.w / 2)), 1, n - 1);
      const b = clamp(Math.round(this.column(l.x + l.w / 2)), 1, n - 1);
      for (let i = a; i < b; i++) {
        const y = tank.floor + h[i];
        if (y > foot - 0.1 && y < foot + 0.7) v[i] += ((i - (a + b) / 2) / (b - a)) * 26 * dt;
      }
      if (hit.has(p)) continue;
      const mid = this.at(l.x);
      if (mid <= foot) continue;
      hit.add(p);
      this.told.strike(p, clamp((mid - this.was[Math.min(n - 1, Math.round((a + b) / 2))]) / Math.max(dt, 1e-3), 1, 7));
    }
  }

  /** Foam where it stands up or runs fast, drops where it is torn; and the stream takes the foam along. */
  private froth(dt: number, dx: number, even: number) {
    const { n, h, v, foam, was, spare: f, tank, told, lite, chance } = this;
    const rnd = between(chance);
    const per = 1 / Math.max(dt, 1e-3);
    for (let i = 0; i < n; i++) {
      const y = tank.floor + h[i];
      const up = (y - was[i]) * per;
      was[i] = y;
      if (h[i] < 0.02) {
        foam[i] = 0;
        continue;
      }
      const lean = Math.abs(h[Math.min(n - 1, i + 2)] - h[Math.max(0, i - 2)]) / (4 * dx);
      const speed = Math.abs(v[i]);
      foam[i] = clamp(foam[i] + dt * (Math.max(0, lean - 0.4) * 2.4 + Math.max(0, speed - 5) * 0.42 + Math.max(0, up - 5) * 0.16) - dt * (0.95 + even) * foam[i], 0, 1);
      // Where it stands up or slams, it is torn into drops.
      const wild = Math.max(0, up - 5.5) * 0.1 + Math.max(0, lean - 0.7) * speed * 0.055;
      if (wild <= 0 || chance() > wild * dt * 60 * (lite ? 0.14 : 0.3)) continue;
      const px = -tank.half + (i + 0.5) * dx;
      const top = tank.floor + this.seen[i];
      if (chance() < 0.22) told.throw(px, top - 0.05, rnd(GLASS - 0.4, -1.6), v[i] * rnd(0.6, 0.3), clamp(up, 0, 7) * rnd(0.55, 0.2) + rnd(2.6, 0.6), 0, rnd(0.42, 0.14));
      // A string of drops goes one way, some faster, some slower: so water tears.
      const [z, tx, ty, tz] = [rnd(GLASS - 0.2, -1.8), v[i] * rnd(0.75, 0.25) + rnd(1.2, -1.2), clamp(up, 0, 9) * rnd(0.9, 0.35) + rnd(4.6, 0.8), rnd(1.4, -1.4)];
      for (let k = 0; k < (lite ? 4 : 7); k++) {
        const q = rnd(1.12, 0.72);
        told.throw(px + rnd(0.05, -0.05), top + 0.02, z, tx * q + rnd(0.25, -0.25), ty * q + rnd(0.25, -0.25), tz * q, drop(chance));
      }
    }
    for (let i = 0; i < n; i++) {
      const q = clamp(i - (v[i] * dt) / dx, 0, n - 1.001);
      const a = Math.floor(q);
      f[i] = foam[a] + (foam[a + 1] - foam[a]) * (q - a);
    }
    for (let i = 0; i < n; i++) foam[i] = f[i] * 0.86 + 0.07 * (f[i ? i - 1 : 0] + f[i < n - 1 ? i + 1 : i]);
  }

  /** A front leans the way it goes, its crest ahead of its foot. */
  private lean(dt: number, dx: number) {
    const { n, h, v } = this;
    let go = 0;
    let all = 0.02;
    for (let i = 2; i < n - 2; i++) {
      const up = Math.abs(h[i + 2] - h[i - 2]) / (4 * dx);
      if (up < 0.35) continue;
      const w = (up - 0.35) * Math.min(1, h[i]);
      go += w * clamp(v[i] * 0.22, -1, 1);
      all += w;
    }
    this.tilt += (clamp(-go / all, -1, 1) * 0.62 - this.tilt) * (1 - Math.exp(-dt * 6));
  }

  /** The water as it was at a moment of the clock. */
  recall(T: number) {
    const { rows, when, leant, kept, n, h, foam, seen } = this;
    if (!rows) return;
    let i = rows - 1;
    while (i > 0 && when[i] > T) i--;
    const j = Math.min(rows - 1, i + 1);
    const k = j > i ? clamp((T - when[i]) / (when[j] - when[i]), 0, 1) : 0;
    this.tilt = lerp(leant[i], leant[j], k);
    const out = T < when[0] ? Math.max(0, T / Math.max(1e-3, when[0])) : 1;
    const [a, b] = [i * n * 3, j * n * 3];
    for (let c = 0; c < n; c++) {
      h[c] = lerp(kept[a + c], kept[b + c], k) * out;
      foam[c] = lerp(kept[a + n + c], kept[b + n + c], k) * out;
      seen[c] = lerp(kept[a + 2 * n + c], kept[b + 2 * n + c], k) * out;
    }
  }

  /** It was running back, and comes again from the moment T: what is kept of later is forgotten, and it begins to run anew. */
  resume(T: number) {
    while (this.rows && this.when[this.rows - 1] > T) this.rows--;
    this.v.fill(0);
    const { n, h, was, tank, posts, hit } = this;
    for (let i = 0; i < n; i++) was[i] = tank.floor + h[i];
    this.draw(0);
    posts.forEach((l, p) => {
      if (this.at(l.x) <= l.y - l.h / 2) hit.delete(p);
    });
  }

  /** The line to be drawn, `over` higher. (Its face is a hollow curve: steep at the crest, running out flat at the foot.) */
  draw(over: number) {
    const { n, seen, line, tank, lite } = this;
    const most = (2 * tank.half) / n;
    const { floor } = tank;
    for (let i = 0; i < n; i++) line[i] = floor + (seen[i] < 0.012 ? -1 : seen[i]) + over;
    for (let i = 1; i < n; i++) line[i] = Math.max(line[i], line[i - 1] - drops(line[i - 1] - floor, most));
    for (let i = n - 2; i >= 0; i--) line[i] = Math.max(line[i], line[i + 1] - drops(line[i + 1] - floor, most));
    for (let k = lite ? 1 : 20; k > 0; k--) {
      let p = line[0];
      for (let i = 1; i < n - 1; i++) {
        const c = line[i];
        line[i] = 0.25 * (p + line[i + 1]) + 0.5 * c;
        p = c;
      }
    }
  }
}

/** So much the line may fall to the next column, `k` over the floor. */
const drops = (k: number, most: number) => (k > 0 ? most * (0.14 + Math.min(4.6, 0.42 * k + 0.42 * k * k)) : most * 0.14);
/** How large a drop is: nearly all of them are fine. */
export const drop = (c: Chance) => 0.0035 + 0.017 * Math.pow(c(), 7);
