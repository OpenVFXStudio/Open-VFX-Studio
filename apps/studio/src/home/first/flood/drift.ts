// @ts-nocheck From our website's first screen (lib/film/flood/drift.ts, checked and tested there with three's types, which OVS does not carry).
// The film in the water: it weighs next to nothing, is held looser, and goes where the water goes. In the deep it has come off
// its place, and hangs there as an open, wandering loop of the same length, that keeps to the side the whale does not come
// from. Undone, it is held by the name again. What the rope (rope.ts) needs to know of all that; pure sums.
import type { Medium } from '../rope';
import type { Pass } from './pass';
import { lerp, ss, type Vec } from './sums';
import type { Flow } from './air';

/** The film's loop as it is: at each joint where it lies, relative to the name's middle, and which part of the figure it is. */
export interface Loop {
  R: Float32Array;
  t: Float32Array;
  A: number;
  B: number;
  Z: number;
  up: boolean;
  length: number;
}
type Eight = [number, number, number, number, number, number, number, number];

export class Drift implements Medium {
  loose = 0;
  adrift = 0;
  rest: Float32Array | null = null;
  /** The sea's life; how high the name stands; how high the water at x. */
  life = 0;
  up = 0;

  private readonly Q: Float32Array;
  /** Its middle (x, y), half its length and height, how far it wanders from an eight and at which moment, how it is turned, how far back. */
  private v: Eight | null = null;
  private fit = 1;
  private readonly f: Vec = [0, 0, 0];

  constructor(
    readonly n: number,
    private readonly lite: boolean,
    private readonly flow: Flow,
    private readonly line: (x: number) => number,
  ) {
    this.Q = new Float32Array(n * 3);
  }

  /** How the water goes changes little along it: it is asked at every few joints, and between them by halves. */
  fill(P: Float32Array, much: Float32Array, goes: Float32Array) {
    const { n, f, up, life } = this;
    const by = this.lite ? 5 : 2;
    for (let i = 0; i < n; i++) {
      const o = i * 3;
      const deep = (this.line(P[o]) - P[o + 1] - up) * 1.4;
      much[i] = ss(0, 1, deep);
      if (i % by) continue;
      this.flow(P[o], P[o + 1] + up, P[o + 2], life, f);
      goes[o] = f[0] * 2.1;
      goes[o + 1] = f[1] * 2.1 + 0.3;
      goes[o + 2] = f[2] * 1.7;
    }
    for (let i = 0; i < n; i++) {
      const r = i % by;
      if (!r) continue;
      const a = (i - r) * 3;
      const b = ((i - r + by) % n) * 3;
      for (let k = 0; k < 3; k++) goes[i * 3 + k] = lerp(goes[a + k], goes[b + k], r / by);
    }
  }

  /** Where it would lie now. */
  wander(dt: number, l: Loop, pass: Pass | null) {
    const { life: t, adrift: k, n, Q } = this;
    if (!k) {
      this.v = null;
      this.rest = null;
      return;
    }
    const { R, A, B, Z, up } = l;
    // (Held aside from before the whale is seen until its flukes have gone by.)
    const at = pass ? t - pass.t0 : -99;
    const aside = pass && (pass.shot.dark || up) ? ss(-6.5 - pass.shot.lead, -4.9 - pass.shot.lead, at) * (1 - ss(4.6, 6.2, at)) : 0;
    const s = pass ? -pass.m : -1;
    const to: Eight = up
      ? [lerp(0.4 * Math.sin(t * 0.13), s * 4, aside), 0.3 * aside, lerp(A * 0.95, A * 0.78, aside), lerp(B * 1.05, B * 0.8, aside), 0.35, t * 0.17, lerp(0.1 * Math.sin(t * 0.21), s * 0.12, aside), 0]
      : [lerp(1.1 * Math.sin(t * 0.13), s * 8, aside), lerp(0.35 * Math.sin(t * 0.17), 1, aside), lerp(A * 0.96, 3, aside), lerp(B * 1.5, 2.1, aside), lerp(0.7, 0.9, aside), t * 0.17, lerp(0.12 * Math.sin(t * 0.11 + 1), s * 0.35, aside), aside * -0.4];
    if (!this.v) [this.v, this.fit] = [[0, 0, A, B, 0, 0, 0, 0], 1];
    const e = 1 - Math.exp(-dt * 1.5);
    for (let i = 0; i < 8; i++) this.v[i] = i === 5 ? to[5] : lerp(this.v[i], to[i], e);
    const [cx, cy, a, b, w3, ph, rot, z] = this.v;
    const c = Math.cos(rot);
    const q = Math.sin(rot);
    let long = 0;
    let px = 0;
    let py = 0;
    for (let i = 0; i <= n; i++) {
      const u = l.t[i % n];
      const w = w3 * Math.sin(3 * u + ph) * k;
      const x = ((up ? b * Math.sin(2 * u) : a * Math.sin(u)) + w * (up ? 0.6 : 1)) * this.fit;
      const y = ((up ? a * Math.sin(u) : b * Math.sin(2 * u)) + 0.7 * w3 * Math.cos(3 * u - ph * 1.3) * k) * this.fit;
      if (i) long += Math.sqrt((x - px) ** 2 + (y - py) ** 2);
      px = x;
      py = y;
      if (i === n) break;
      const o = i * 3;
      Q[o] = lerp(R[o], cx + x * c - y * q, k);
      Q[o + 1] = lerp(R[o + 1], cy + x * q + y * c, k);
      Q[o + 2] = lerp(R[o + 2], z + Z * 0.9 * Math.cos(u + 0.3 * Math.sin(t * 0.2)), k);
    }
    // (It stays as long as it is.)
    this.fit *= Math.pow(l.length / Math.max(1, long), 0.1);
    this.rest = Q;
  }
}
