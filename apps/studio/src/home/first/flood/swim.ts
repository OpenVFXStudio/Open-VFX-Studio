// @ts-nocheck From our website's first screen (lib/film/flood/swim.ts, checked and tested there with three's types, which OVS does not carry).
// How the whale swims along its pass: its spine, joint by joint, as the shader wants it; its flukes, its flippers, its eye.
// Pure sums, no new arrays by the frame.
import type { Hand } from '../swing';
import type { Wake } from './current';
import { clamp, lerp, ss, type Vec } from './sums';
import type { Pass } from './pass';

export const BONES = 64;

export class Swim implements Wake {
  /** Three rows of BONES times four: where each joint is, the way it goes, its up. */
  readonly bones = new Float32Array(BONES * 3 * 4);
  readonly spine = new Float32Array(BONES * 3);
  tail: Vec = [0, 0, 0];
  go = 0;
  beat = 0;
  near = 0;
  sweep = 0;
  /** The flippers (how far each hangs, how each is bent), the flukes, and where the eye looks and how far it is open. */
  readonly fins: [number, number, number, number] = [0, 0, 0, 0];
  readonly flukes: [number, number] = [0, 0];
  readonly gaze: Vec = [0, 0, 1];
  private stroke = Number.NaN;
  private pass: Pass | null = null;
  private readonly p: Vec = [0, 0, 0];

  constructor(
    readonly length: number,
    /** It never comes nearer than this: there the name stands. */
    private readonly nearest: number,
  ) {}

  /** Nobody sees it. */
  away() {
    this.near = this.sweep = 0;
  }

  /** `t`: on the pass's clock. `still`: one picture stands for all. */
  step(dt: number, t: number, pass: Pass, life: number, eye: number, hand: Hand | null, still = false) {
    const { bones: D, spine, p, length: L, nearest } = this;
    const { shot } = pass;
    // It beats slowly while it looks, and hard when it goes.
    if (this.pass !== pass || still || Number.isNaN(this.stroke)) this.stroke = t * 1.25;
    else this.stroke += dt * (1 + 0.55 * ss(1.4, 3.4, t));
    const fresh = this.pass !== pass;
    this.pass = pass;
    const w = this.stroke + 1.1;
    const head = pass.along(t);
    const roll = pass.rolled(t) + 0.05 * Math.sin(life * 0.6);
    const lies = 0.34 * Math.sign(roll || 1);
    const swing = shot.wipe ? 2.4 * ss(shot.wipe[0] - 1.6, shot.wipe[0] + 0.4, t) : 0;
    let from: number | undefined;
    for (let i = 0; i < BONES; i++) {
      const x = i / (BONES - 1);
      from = pass.point(head - x * L, p, from);
      // Up and down (its own up), hardly at the head, more and more to the flukes, each part a little after the one before.
      const amp = L * (0.004 + 0.003 * (1 - x) + 0.074 * Math.pow(x, 2.6));
      // (It lies over on its side: throat and eye are turned to us; the tail more than the rest, so one sees the flukes for what they are.)
      const b = roll + lies * ss(0.55, 0.97, x);
      const y = amp * Math.sin(w - x * 3.7);
      const c = Math.cos(b);
      const q = Math.sin(b);
      const o = i * 3;
      spine[o] = p[0];
      spine[o + 1] = p[1] + y * c;
      // (Going, its tail swings out towards us.)
      spine[o + 2] = Math.min(p[2] - y * q + swing * x * x, nearest);
      D[i * 4] = spine[o];
      D[i * 4 + 1] = spine[o + 1];
      D[i * 4 + 2] = spine[o + 2];
      const u = (BONES * 2 + i) * 4;
      D[u + 1] = c;
      D[u + 2] = -q;
    }
    for (let i = 0; i < BONES; i++) {
      const b = Math.max(0, i - 1) * 3;
      const c = Math.min(BONES - 1, i + 1) * 3;
      const x = spine[b] - spine[c];
      const y = spine[b + 1] - spine[c + 1];
      const z = spine[b + 2] - spine[c + 2];
      const l = Math.sqrt(x * x + y * y + z * z) || 1;
      const o = (BONES + i) * 4;
      D[o] = x / l;
      D[o + 1] = y / l;
      D[o + 2] = z / l;
    }
    const o = (BONES - 1) * 3;
    if (dt > 0 && !fresh) {
      this.beat = clamp(lerp(this.beat, (spine[o + 1] - this.tail[1]) / dt, 0.2), -4, 4);
      this.go = clamp((spine[o] - this.tail[0]) / dt, -6, 6);
    }
    [this.tail[0], this.tail[1], this.tail[2]] = [spine[o], spine[o + 1], spine[o + 2]];
    this.flukes[0] = 0.26 * Math.sin(w - 0.95 * 3.7 - 1.15);
    this.flukes[1] = -1.6 * Math.cos(w - 3.7);
    const f = life * 0.36;
    const hang = shot.look ? 0.62 : 0.3;
    this.fins[0] = hang + 0.2 * Math.sin(f);
    this.fins[1] = hang + 0.2 * Math.sin(f + 0.4);
    this.fins[2] = -0.55 - 0.65 * Math.cos(f - 0.7);
    this.fins[3] = -0.55 - 0.65 * Math.cos(f - 0.3);
    this.look(dt, t, pass, life, eye, hand);
  }

  /** Its eye: on the hand, if there is one; else on us. It shuts now and then. */
  private look(dt: number, t: number, pass: Pass, life: number, eye: number, hand: Hand | null) {
    const { gaze } = this;
    let [x, y] = [0.15 * Math.sin(life * 0.4), 0.05];
    if (hand) {
      const at = pass.eyeOn(t);
      const k = eye / (eye - at[2]);
      [x, y] = [clamp((hand.x - at[0] * k) / 5, -1, 1), clamp((hand.y - at[1] * k) / 4, -1, 1)];
    }
    const e = 1 - Math.exp(-dt * 3.2);
    gaze[0] += (x - gaze[0]) * e;
    gaze[1] += (y - gaze[1]) * e;
    const b = pass.shot.look ? t - 0.95 : (life + 1.5) % 6.7;
    gaze[2] = 1 - 0.95 * ss(0, 0.16, b) * ss(0.52, 0.24, b);
  }
}
