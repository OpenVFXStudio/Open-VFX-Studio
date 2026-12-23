// @ts-nocheck From our website's first screen (lib/film/flood/pass.ts, checked and tested there with three's types, which OVS does not carry).
// The whale's ways past us, each a shot: where its snout is at which moment, how it rolls, and what goes with it (the dark
// before it, its shadow, the push of its flukes). Its body follows where its head has been. Pure sums. Lengths are the scene's;
// z goes towards us and the name stands at 0; L is the whale's length.
import { between, clamp, keyed, ss, type Chance, type Vec } from './sums';

export type Kind = 'gaze' | 'whole' | 'over' | 'rise';
type Key = [when: number, x: number, y: number, z: number];

export interface Shot {
  /** Where the snout is, by the second. At 0 its eye is at the gap in the name, or it is in the middle of the picture. */
  way: Key[];
  roll: [number, number][];
  /** All goes quiet and darker before it. */
  dark: boolean;
  /** How far the murk takes it (1: as all else; less: it is seen clearer from afar). How much light it has on its near side. */
  clear: number;
  fill: number;
  /** Here from when to when. */
  from: number;
  to: number;
  /** When its flukes sweep the picture. */
  wipe: [number, number] | null;
  /** Its eye goes by the gap. */
  look: boolean;
  /** So much sooner the dark comes. */
  lead: number;
}
export interface Stage {
  /** The gap in the name that the eye goes by. */
  gap: [number, number];
  /** How long the whale is; the side it comes from (1 right, -1 left); a number of chance, -1 to 1. */
  L: number;
  m: number;
  n: number;
  /** How far off we are; how wide and high the picture is at the name. */
  eye: number;
  W: number;
  H: number;
}

/** From the snout's line at the eye's place, how far its eye is: `d` the way it goes, `roll` how it lies. */
export function eyeOf(d: Readonly<Vec>, roll: number, L: number): Vec {
  const l = Math.hypot(d[0], d[1], d[2]);
  const [x, y, z] = [d[0] / l, d[1] / l, d[2] / l];
  // Its up, squared to its way; and its side that is turned to us.
  const [uy, uz] = [Math.cos(roll), -Math.sin(roll)];
  const p = uy * y + uz * z;
  let u: Vec = [-p * x, uy - p * y, uz - p * z];
  const q = Math.hypot(...u);
  u = [u[0] / q, u[1] / q, u[2] / q];
  let s: Vec = [u[1] * z - u[2] * y, u[2] * x - u[0] * z, u[0] * y - u[1] * x];
  if (s[2] < 0) s = [-s[0], -s[1], -s[2]];
  return [L * (-0.205 * x - 0.036 * u[0] + 0.08 * s[0]), L * (-0.205 * y - 0.036 * u[1] + 0.08 * s[1]), L * (-0.205 * z - 0.036 * u[2] + 0.08 * s[2])];
}

const SHOTS: Record<Kind, (s: Stage) => Shot> = {
  /** Out of the dark beside the name, close by behind it; its eye goes by the gap; the flukes wipe the picture. */
  gaze: ({ gap, L, m, n, eye }) => {
    const roll = 0.32;
    const z = -7.4;
    const k = (eye - z - 0.088 * L) / eye;
    const x = gap[0] * k - m * 0.205 * L;
    const y = gap[1] * k - L * (-0.036 * Math.cos(roll) + 0.08 * Math.sin(roll));
    return {
      way: [[-5, x + m * 30, y - 2.4 + n, -31], [-3.55, x + m * 21, y - 2.4, -19.5], [-2.15, x + m * 10.6, y - 1.7, -8.6], [0, x, y, z], [2.4, x - m * 11, y + 0.3, z], [4.8, x - m * 23.5, y - 0.5, z - 0.4], [7, x - m * 36, y - 2.4, -12], [10, x - m * 52, y - 6, -28]],
      roll: [[-4, 1.0], [-2.1, 0.8], [0, roll], [1.8, 0.45], [4.4, 1.2], [7, 0.7]],
      dark: true, clear: 1, fill: 0.22, from: -5, to: 9, wipe: [3.9, 6.4], look: true, lead: 0,
    };
  },
  /** Farther off, seen whole, banked, its flippers out; low, in the open water under the name. */
  whole: ({ L, m, n, W, H, eye }) => {
    // (On a tall screen small words stand there: higher, behind the last word of the name.)
    const up = H > W ? 0.17 * H * (1 + 24 / eye) : 0;
    return {
      way: [[-9, m * (W * 1.35 + L * 0.2), -H * (0.3 + 0.05 * n) + up, -46], [-4.5, m * W * 0.75, -H * 0.4 + up, -31], [0, -m * W * 0.62, -H * (0.42 - 0.05 * n) + up, -24], [4.5, -m * W * 1.75, -H * 0.1 + up * 0.5, -25], [9.5, -m * (W * 2.7 + L * 0.3), H * 0.5, -40]],
      roll: [[-6, 0.4], [-1, 0.75 + 0.2 * n], [3, 0.9], [7, 0.4]],
      dark: false, clear: 0.42, fill: 0.42, from: -8, to: 9, wipe: null, look: false, lead: 0,
    };
  },
  /** Up from the deep, towards us, and away over our heads: throat, belly, then the flukes against the light. */
  over: ({ m, n, H }) => ({
    way: [[-7.5, m * 9, -H * 1.55, -48], [-4, m * (5.6 + n), -H * 0.72, -31], [0, m * (1.5 + n), H * 0.18, -16], [2.6, -m * 2, H * 0.8, -10.5], [6, -m * 6, H * 2.0, -8], [9.5, -m * 11, H * 3.6, -8]],
    roll: [[-7, 0.1], [0, 0.25 * m], [6, 0.5 * m]],
    dark: true, clear: 0.42, fill: 0.42, from: -6.5, to: 9.5, wipe: null, look: false, lead: 0,
  }),
  /** On a tall screen: whole, rising slantwise through the open water beside the headline; then close by behind the name. */
  rise: ({ gap, L, m, n, eye, W, H }) => {
    const roll = 0.34;
    const at = (sx: number, sy: number, z: number): Vec => [(m * sx * W * (eye - z)) / eye / 2, (sy * H * (eye - z)) / eye / 2, z];
    // Which way it goes as its eye is at the gap, and so where its snout is then.
    const k = eyeOf([-0.8 * m, 0.52, 0.3], roll, L);
    const z = -5.4;
    const f = (eye - z - k[2]) / eye;
    const e: Vec = [gap[0] * f - k[0], gap[1] * f - k[1], z];
    const a = at(0.12, -0.15 + 0.05 * n, -32);
    const b = at(0.7, -0.6, -46);
    return {
      way: [[-9.6, b[0] + m * 14, b[1] - 13, -64], [-7, ...b], [-4.6, ...a], [-2.2, (a[0] + e[0]) / 2 + m * 0.4, (a[1] + e[1]) / 2 - 1.2, -17], [0, ...e], [2.4, e[0] - m * 11.5, e[1] + 4.6, z - 0.4], [5.4, e[0] - m * 26, e[1] + 9.5, -12]],
      roll: [[-8, 0.5], [-4.6, 0.75], [-2, 0.6], [0, roll], [2, 1.0], [5, 0.5]],
      dark: true, clear: 0.2, fill: 0.55, from: -8.2, to: 5.4, wipe: [1.6, 3.6], look: true, lead: 2.6,
    };
  },
};
/** The way is kept as so many short pieces. */
const PIECES = 360;

export class Pass {
  readonly shot: Shot;
  /** The side it comes from. */
  readonly m: number;
  private readonly L: number;
  /** x, y, z and how far along, piece by piece. */
  private readonly P = new Float32Array((PIECES + 1) * 4);

  /** `t0`: the moment, on the sea's own clock, that is the shot's 0. */
  constructor(
    readonly kind: Kind,
    readonly t0: number,
    s: Stage,
  ) {
    this.shot = SHOTS[kind](s);
    [this.m, this.L] = [s.m, s.L];
    this.lay();
    if (!this.shot.look) return;
    // (It is laid again until the eye does go by the gap.)
    const { way } = this.shot;
    const mid = way.findIndex((q) => q[0] === 0);
    for (let i = 0; i < 4; i++) {
      const e = this.eyeOn(0);
      const f = (s.eye - e[2]) / s.eye;
      const [x, y] = [s.gap[0] * f - e[0], s.gap[1] * f - e[1]];
      way.forEach((q, k) => {
        const w = k >= mid ? 1 : k === mid - 1 ? 0.6 : 0;
        q[1] += x * w;
        q[2] += y * w;
      });
      this.lay();
    }
  }

  /** Where its eye is at t. */
  eyeOn(t: number): Vec {
    const s = this.along(t) - 0.205 * this.L;
    const [p, q]: Vec[] = [[0, 0, 0], [0, 0, 0]];
    this.point(s, p);
    this.point(s + 0.2, q);
    const d: Vec = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
    const k = eyeOf(d, this.rolled(t), this.L);
    const l = (0.205 * this.L) / Math.hypot(...d);
    return [p[0] + k[0] + l * d[0], p[1] + k[1] + l * d[1], p[2] + k[2] + l * d[2]];
  }

  /** The way, by its length: the body lies along it. */
  private lay() {
    const { P } = this;
    const { way } = this.shot;
    const [a, b] = [way[0][0], way[way.length - 1][0]];
    let s = 0;
    for (let i = 0; i <= PIECES; i++) {
      const t = a + ((b - a) * i) / PIECES;
      let j = 1;
      while (j < way.length - 1 && way[j][0] < t) j++;
      const [p, q] = [way[j - 1], way[j]];
      const [o0, o1] = [way[j - 2] ?? p, way[j + 1] ?? q];
      const w = q[0] - p[0];
      const x = (t - p[0]) / w;
      const [x2, x3] = [x * x, x * x * x];
      for (let k = 1; k < 4; k++) {
        const ma = ((q[k] - o0[k]) / (q[0] - o0[0])) * w;
        const mb = ((o1[k] - p[k]) / (o1[0] - p[0])) * w;
        P[i * 4 + k - 1] = p[k] * (2 * x3 - 3 * x2 + 1) + ma * (x3 - 2 * x2 + x) + q[k] * (3 * x2 - 2 * x3) + mb * (x3 - x2);
      }
      if (i) s += Math.hypot(P[i * 4] - P[i * 4 - 4], P[i * 4 + 1] - P[i * 4 - 3], P[i * 4 + 2] - P[i * 4 - 2]);
      P[i * 4 + 3] = s;
    }
  }

  /** How far along the snout is at t. */
  along(t: number) {
    const { way } = this.shot;
    const [a, b] = [way[0][0], way[way.length - 1][0]];
    const q = clamp(((t - a) / (b - a)) * PIECES, 0, PIECES - 1e-3);
    const i = Math.floor(q);
    return this.P[i * 4 + 3] + (this.P[i * 4 + 7] - this.P[i * 4 + 3]) * (q - i);
  }
  /** The point so far along; before its beginning the way is straight. Looks from piece `i` back, and answers which it was. */
  point(s: number, out: Vec, i = PIECES - 1) {
    const { P } = this;
    while (i > 0 && P[i * 4 + 3] > s) i--;
    const o = i * 4;
    const f = (s - P[o + 3]) / (P[o + 7] - P[o + 3] || 1);
    out[0] = P[o] + (P[o + 4] - P[o]) * f;
    out[1] = P[o + 1] + (P[o + 5] - P[o + 1]) * f;
    out[2] = P[o + 2] + (P[o + 6] - P[o + 2]) * f;
    return i;
  }
  rolled(t: number) {
    return keyed(this.shot.roll, t);
  }
  /** 0 not here, 1 here: it comes out of the murk and goes into it. */
  here(t: number) {
    const { from, to } = this.shot;
    return ss(from, from + 1.5, t) * (1 - ss(to - 2, to, t));
  }
  /** How dark and quiet it is about it. */
  mood(t: number) {
    const { dark, lead, to } = this.shot;
    if (!dark) return 0.25 * this.here(t);
    return ss(-4.4 - lead, -3.3 - lead, t) * (1 - 0.72 * ss(-2.9 - lead, -1.7 - lead, t)) * (1 - ss(to - 4.5, to - 1.5, t));
  }
  /** Out of sight, for good. */
  over(life: number) {
    return life >= this.t0 + this.shot.to;
  }
}

/** The shots there are, by the screen; the first is the one it begins with, and is seen the most often. */
export const kinds = (tall: boolean): Kind[] => (tall ? ['rise', 'whole', 'over', 'rise'] : ['gaze', 'whole', 'gaze', 'over']);
/** When the first is at its best: as soon as it is deep. */
export const first = (tall: boolean) => (tall ? 10.8 : 8.1);

/** Says which pass comes, and when: the first at once, as soon as it is deep; then one every 25 to 30 seconds, another each time. */
export class Cast {
  private next: number;
  private now: Pass | null = null;

  /** `from`: the moment of the sea's life it begins at (a phone was turned: another picture, and another first one). */
  constructor(
    private readonly tall: boolean,
    private readonly chance: Chance = Math.random,
    from = 0,
  ) {
    this.next = Math.max(first(tall), from + (tall ? 8.4 : 5.6));
  }

  /** The pass that is on at a moment of the sea's life; a new one when the last is out of sight and the next is near. */
  at(life: number, stage: Omit<Stage, 'm' | 'n'>): Pass {
    const { now, chance } = this;
    if (now && (!now.over(life) || life < this.next - 10)) return now;
    const rnd = between(chance);
    const list = kinds(this.tall);
    let kind = list[0];
    if (now) {
      const others = list.filter((k) => k !== now.kind);
      kind = others[Math.min(others.length - 1, Math.floor(chance() * others.length))];
    }
    this.now = new Pass(kind, this.next, { ...stage, m: now && chance() < 0.5 ? -1 : 1, n: now ? rnd(1, -1) : 0 });
    this.next += rnd(30, 25);
    return this.now;
  }
}
