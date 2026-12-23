// @ts-nocheck From our website's first screen (lib/film/flood/air.ts, checked and tested there with three's types, which OVS does not carry).
// Air in the water: bubbles that rise, wobble, are taken along by whatever goes by, and are gone at the surface. Pure sums;
// bubbles.ts draws them. Dead ones cost nothing, and on a phone each asks the water every third frame only.
import { between, type Chance, type Vec } from './sums';

export type Flow = (x: number, y: number, z: number, t: number, out: Vec) => unknown;
/** A point where air is caught: under an edge of a letter. */
export type Point = readonly [x: number, y: number, z: number];

interface Leak {
  at: Point;
  /** Since when, for how long, and when the next bubble comes. */
  since: number;
  lasts: number;
  next: number;
}

export class Air {
  /** For the drawing: x, y, z and size of each. A dead one lies far away. */
  readonly seen: Float32Array;
  /** So many of them (from the first on) may be alive. */
  count = 0;
  /** Points along the letters' edges, for air to come off as the water takes them; and those under an edge, where it leaks. */
  private edges: { at: Point; gone: boolean }[] = [];
  private caps: Point[] = [];
  private leaks: Leak[] = [];

  private readonly V: Float32Array;
  private readonly F: Float32Array;
  private readonly turn: Float32Array;
  private n = 0;
  private tick = 0;
  private readonly f: Vec = [0, 0, 0];
  private readonly rnd: (a?: number, b?: number) => number;

  constructor(
    readonly most: number,
    private readonly lite: boolean,
    private readonly chance: Chance = Math.random,
  ) {
    this.seen = new Float32Array(most * 4);
    [this.V, this.F, this.turn] = [new Float32Array(most * 3), new Float32Array(most * 3), new Float32Array(most)];
    this.rnd = between(chance);
    this.reset();
  }

  /** Where the letters stand: `points` along their edges, which of them face down. */
  stand(points: Point[], down: (i: number) => boolean) {
    const { chance } = this;
    const all = points.map((at, i) => ({ at, down: down(i) }));
    this.caps = all.filter((p) => p.down).map((p) => p.at);
    for (let i = all.length - 1; i > 0; i--) {
      const j = Math.floor(chance() * (i + 1));
      [all[i], all[j]] = [all[j], all[i]];
    }
    this.edges = all.slice(0, this.lite ? 200 : 900).map(({ at }) => ({ at, gone: false }));
  }
  /** One of the places where air (or later a drop) hangs. */
  cap(): Point | undefined {
    return this.caps[Math.floor(this.chance() * this.caps.length)];
  }

  reset() {
    this.seen.fill(0);
    for (let i = 0; i < this.most; i++) this.seen[i * 4 + 1] = -999;
    this.count = this.n = 0;
    for (const e of this.edges) e.gone = false;
    const { rnd } = this;
    this.leaks = [];
    for (let i = this.lite ? 7 : 26; i > 0; i--) this.leaks.push({ at: this.cap() ?? [0, 99, 0], since: -1, next: rnd(0.4), lasts: rnd(3.2, 0.7) });
  }

  puff(x: number, y: number, z: number, r: number, vx = 0, vy = 0) {
    const i = this.n;
    this.n = (i + 1) % this.most;
    this.count = Math.max(this.count, i + 1);
    const { seen, V, F } = this;
    seen[i * 4] = x;
    seen[i * 4 + 1] = y;
    seen[i * 4 + 2] = z;
    seen[i * 4 + 3] = r;
    V[i * 3] = vx;
    V[i * 3 + 1] = vy;
    V[i * 3 + 2] = F[i * 3] = F[i * 3 + 1] = F[i * 3 + 2] = 0;
    this.turn[i] = this.chance() * 6.28;
  }

  /** `line`: how high the water stands at x; `top`: over the picture. Answers whether there is anything to be drawn. */
  step(dt: number, life: number, flow: Flow, line: (x: number) => number, top: number) {
    const { seen, V, F, f, lite, count } = this;
    if (!count) return false;
    this.tick = (this.tick + 1) % 3;
    const e = 1 - Math.exp(-dt * 5.5);
    let last = 0;
    for (let i = 0; i < count; i++) {
      const o = i * 4;
      const r = seen[o + 3];
      if (r <= 0) continue;
      last = i + 1;
      const a = i * 3;
      if (!lite || (i + this.tick) % 3 === 0) {
        flow(seen[o], seen[o + 1], seen[o + 2], life, f);
        F[a] = f[0];
        F[a + 1] = f[1];
        F[a + 2] = f[2];
      }
      const w = life * (5 + 0.4 / (r + 0.03)) + this.turn[i];
      V[a] += (F[a] + Math.sin(w) * 0.42 - V[a]) * e;
      V[a + 1] += (F[a + 1] + 0.55 + 5.4 * Math.sqrt(r) - V[a + 1]) * e;
      V[a + 2] += (F[a + 2] + Math.cos(w * 0.9) * 0.3 - V[a + 2]) * e;
      seen[o] += V[a] * dt;
      const y = (seen[o + 1] += V[a + 1] * dt);
      seen[o + 2] += V[a + 2] * dt;
      // (Less weight of water over it: it grows.)
      seen[o + 3] = r * (1 + dt * 0.05);
      if (y > top + 1.2 || y > line(seen[o]) - 0.03) {
        seen[o + 3] = 0;
        seen[o + 1] = -999;
      }
    }
    this.count = last;
    if (!last) this.n = 0;
    return true;
  }

  /** The water has gone back: what stands over it can be taken again. */
  again(line: (x: number) => number) {
    for (const e of this.edges) if (line(e.at[0]) < e.at[1]) e.gone = false;
    for (const l of this.leaks) if (line(l.at[0]) < l.at[1]) l.since = -1;
  }
  /** Off the letters' edges as the water takes them. */
  cling(line: (x: number) => number, splash: (x: number, y: number, z: number) => void) {
    const { rnd, chance } = this;
    for (const e of this.edges) {
      if (e.gone || line(e.at[0]) <= e.at[1]) continue;
      e.gone = true;
      this.puff(e.at[0], e.at[1] - rnd(0.3), e.at[2] + rnd(0.25, -0.1), 0.012 + 0.052 * Math.pow(chance(), 2.4), rnd(1, -1), rnd(-0.4, -2.4));
      if (chance() < 0.1) splash(e.at[0], e.at[1], e.at[2] + 0.1);
    }
  }
  /** From under them for a while, in strings; then now and then one more, from somewhere else. */
  leak(dt: number, life: number, line: (x: number) => number) {
    const { rnd } = this;
    for (const l of this.leaks) {
      if (line(l.at[0]) < l.at[1] + 0.1) continue;
      if (l.since < 0) l.since = life;
      const age = life - l.since;
      l.next -= dt;
      if (l.next > 0) continue;
      if (age > l.lasts) {
        l.next = rnd(9, 2.5);
        l.at = this.cap() ?? l.at;
        l.since = life + l.next;
        l.lasts = rnd(1.1, 0.25);
        continue;
      }
      l.next = rnd(0.1, 0.03) * (1 + age * 0.6);
      this.puff(l.at[0] + rnd(0.04, -0.04), l.at[1] - 0.03, l.at[2] + 0.12, 0.012 + 0.045 * this.chance() * this.chance(), 0, 0.4);
    }
  }
}
