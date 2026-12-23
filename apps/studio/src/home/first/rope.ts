// @ts-nocheck From our website's first screen (lib/film/rope.ts, checked and tested there with three's types, which OVS does not carry).
// The first scene's film as a thing that can be held: a closed chain of joints that keep their distance and rather curl
// than fold. It falls over the name and is caught by it; it can be pulled, taut, torn, thrown about and let fall. Pure
// sums, no three.js and no DOM: lib/film/act.ts lays the strip on it. Lengths are the scene's, its middle is the name's.

export interface Shape {
  /** Where each joint lies at rest: x, y, z, one after another. */
  rest: Float32Array;
  /** How far back the film leans at each, in radians. */
  lean: Float32Array;
  /** How fast the name holds it at each, 0..1. */
  hold: Float32Array;
  /** The loop stands: a phone. There is less room to pull in, so it bears less. */
  tall: boolean;
}
/** Words on the page, as seen: from the left edge to the right one, and where they begin. */
export interface Words {
  left: number;
  right: number;
  top: number;
}
/** A letter: its middle and its size. */
export interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}
/** A hand: where it is on the screen (scene units at depth 0, from the screen's middle), and how fast it goes. */
export interface Touch {
  x: number;
  y: number;
  vx: number;
  vy: number;
}
/** Where it is looked at from: how far off, and how high the name stands over the screen's middle. */
export interface Eye {
  far: number;
  up: number;
}

/** What it falls on once it is torn (the end of the page): a floor, a wall at each side, and how high it lies over itself at each joint. */
export interface Ground {
  floor: number;
  wall: number;
  /** The film's width. */
  wide: number;
  pile: Float32Array;
}

/** What it hangs in, if not air (water): it weighs next to nothing there, is held looser, cannot flutter, and goes along. */
export interface Medium {
  /** Looks at the joints (P, x y z each) and says of each how much of it is in it, 0..1, and which way it is taken, x y z. */
  fill(P: Float32Array, much: Float32Array, goes: Float32Array): void;
  /** How far the name lets go of it, 0..1; how far it has come off its place altogether, 0..1. */
  loose: number;
  adrift: number;
  /** Where it would lie then; null: where it always does. */
  rest: Float32Array | null;
}

const FALL = 0.12; // when it is let fall, in seconds
const CATCH = 0.47; // how long until the name catches it
/** How long the arrival takes, from the first frame to the film at rest in the name's hold. */
export const ARRIVED = FALL + CATCH + 0.4;
/** The pull it bears. */
export const FULL = 1;

const clamp = (x: number, a: number, b: number) => Math.max(a, Math.min(b, x));
const lerp = (a: number, b: number, t: number) => a + (b - a) * t;
const smooth = (x: number) => {
  const t = clamp(x, 0, 1);
  return t * t * (3 - 2 * t);
};

export class Rope {
  /** The joints, how fast they go, their rest, and the way across the film at each. */
  readonly P: Float32Array;
  readonly V: Float32Array;
  readonly R: Float32Array;
  readonly W: Float32Array;
  /** The joint in the hand; the joint after which it is torn. -1: none. */
  grab = -1;
  gap = -1;
  /** How hard it is pulled: at FULL it tears. */
  pull = 0;
  /** Nothing moves: it lies as it should, and costs nothing. */
  asleep = true;
  /** The name has it: from now on it may be taken. */
  caught = true;
  /** What must stay clear of it while no hand holds it. */
  words: Words[] = [];
  /** The letters it lies on once it is torn. */
  letters: Box[] = [];
  /** The floor it lies on once it is torn; without one it falls out of the picture. */
  ground: Ground | null = null;
  /** What it hangs in; null: air. */
  medium: Medium | null = null;
  /** It has come down on it: how hard, once. */
  onFloor: () => void = () => {};
  /** It has just been caught: how hard, once. It has just torn: where. */
  onLand: () => void = () => {};
  onTear: (x: number, y: number) => void = () => {};

  private readonly much: Float32Array;
  private readonly goes: Float32Array;
  private calm = false;
  private down = false;
  private quiet = 0;
  private readonly O: Float32Array;
  private readonly G: Float32Array;
  private readonly T: Float32Array;
  private readonly len: Float32Array;
  private readonly lam: Float32Array;
  /** How near two joints come that are three apart, and seven. */
  private readonly bend: Float32Array;
  private tall = false;
  private lean: Float32Array;
  private hold: Float32Array;
  private readonly h: number;
  private left = 0;
  private hx = 0;
  private hy = 0;
  private hz = 0;
  /** The arrival: how long it has been going, from how high, how it is held meanwhile. */
  private since = 99;
  private high = 0;
  private landed = true;
  private off = 0;
  private voff = 0;
  private ends = 1;
  private mid = 1;
  private g = 0;
  /** A moment in which everything stands: the tear. */
  private stop = 0;
  private tug: { x: number; y: number; z: number; at: number; t: number } | null = null;

  constructor(
    readonly n: number,
    /** Steps a second. */
    rate: number,
  ) {
    const arr = (k: number) => new Float32Array(n * k);
    [this.P, this.V, this.R, this.W, this.O, this.G] = [arr(3), arr(3), arr(3), arr(3), arr(3), arr(3)];
    [this.T, this.len, this.lam, this.lean, this.hold, this.bend, this.much, this.goes] = [arr(1), arr(1), arr(1), arr(1), arr(1), arr(2), arr(1), arr(3)];
    this.h = 1 / rate;
  }

  get torn() {
    return this.gap >= 0;
  }

  shape({ rest, lean, hold, tall }: Shape) {
    this.tall = tall;
    this.R.set(rest);
    this.lean = lean;
    this.hold = hold;
    for (let i = 0; i < this.n; i++) this.len[i] = apart(this.R, i, (i + 1) % this.n) * 1.004;
    // (Never more than it bends at rest: on a phone the loop is tight, and would push itself out of its place for ever.)
    for (let i = 0; i < this.n; i++) {
      this.bend[i * 2] = Math.min(this.len[i] * 2.8, apart(this.R, i, (i + 3) % this.n) * 0.99);
      this.bend[i * 2 + 1] = Math.min(this.len[i] * 5.9, apart(this.R, i, (i + 7) % this.n) * 0.99);
    }
    this.reset();
  }

  /** At rest, whole, at once. */
  reset() {
    this.P.set(this.R);
    this.V.fill(0);
    Object.assign(this, { grab: -1, gap: -1, pull: 0, caught: true, since: 99, landed: true, off: 0, voff: 0, ends: 1, mid: 1, g: 0, stop: 0, tug: null, left: 0 });
    this.across(1);
    this.asleep = true;
  }

  /** Up there, over the edge of the screen, about to fall. */
  begin(high: number) {
    this.reset();
    const [ca, sa] = this.tall ? [1, 0] : [Math.cos(0.1), -Math.sin(0.1)];
    const { P, R } = this;
    for (let a = 0; a < P.length; a += 3) {
      // (Turned a little, not bent: it keeps its length.)
      P[a] = R[a] * ca - R[a + 1] * sa;
      P[a + 1] = R[a] * sa + R[a + 1] * ca + high;
    }
    Object.assign(this, { high, off: high, ends: 0, mid: 0, caught: false, landed: false, since: 0 });
    this.wake();
  }

  /** Still over the edge of the screen: not to be drawn yet. */
  get waits() {
    return this.since < FALL;
  }

  /** The lowest point of it stands above this. */
  above(y: number) {
    for (let a = 1; a < this.P.length; a += 3) if (this.P[a] < y) return false;
    return true;
  }
  below(y: number) {
    for (let a = 1; a < this.P.length; a += 3) if (this.P[a] > y) return false;
    return true;
  }

  /** Takes it at a joint, where it is. */
  take(i: number) {
    this.grab = i;
    [this.hx, this.hy, this.hz] = [this.P[i * 3], this.P[i * 3 + 1], this.P[i * 3 + 2]];
    this.pull = 0;
    this.wake();
  }
  drop() {
    this.grab = -1;
    this.pull = 0;
  }

  private wake() {
    this.asleep = this.calm = false;
  }

  /** Comes apart after a joint, by nobody's hand, and falls. */
  fall(gap: number, power: number) {
    this.gap = gap;
    this.down = false;
    this.burst(power);
    this.wake();
  }
  /** Lies there until it is taken. */
  lie() {
    this.V.fill(0);
    this.asleep = this.down = true;
  }

  shake(k: number) {
    for (let i = 0; i < this.n; i++) {
      this.V[i * 3 + 1] += k * Math.sin(i * 0.27);
      this.V[i * 3 + 2] += k * 1.2 * Math.cos(i * 0.21);
    }
    this.wake();
  }

  /** Struck round one joint. */
  knock(at: number, x: number, y: number, z: number) {
    const { n, V } = this;
    for (let d = -9; d <= 9; d++) {
      const [o, w] = [((at + d + n) % n) * 3, Math.exp((-d * d) / 14)];
      V[o] += x * w;
      V[o + 1] += y * w;
      V[o + 2] += z * w;
    }
    this.wake();
  }

  /** What stands behind or before it is struck: it is thrown off that, this hard. */
  lift(l: Box, k: number) {
    const { P, V } = this;
    let any = false;
    for (let a = 0; a < P.length; a += 3) {
      const [dx, dy] = [(P[a] - l.x) / (l.w * 0.62), (P[a + 1] - l.y) / (l.h * 0.62)];
      const w = Math.exp(-(dx * dx + dy * dy) * 1.4);
      if (w < 0.05) continue;
      any = true;
      V[a + 1] += k * 0.4 * w;
      V[a + 2] += Math.sign(P[a + 2]) * k * w;
    }
    if (any) this.wake();
  }

  /** A short pull at one joint, by nobody: this way it can be taken. */
  nudge(at: number, x: number, y: number, z: number) {
    if (this.torn || this.grab >= 0 || !this.caught) return;
    this.tug = { at, x, y, z, t: 0 };
    this.wake();
  }

  step(dt: number, hand: Touch | null, eye: Eye) {
    if ((!hand || (this.torn && this.asleep)) && !this.medium && this.dozes(dt)) return;
    this.wake();
    if (this.since < ARRIVED && !this.caught) {
      this.since += dt;
      this.arrive();
    } else if (!this.torn) {
      this.ends = 1;
      this.mid = Math.min(1, this.mid + dt * 2.2);
      this.g = Math.max(0, this.g - dt * 130);
    }
    if (this.stop > 0) this.stop -= dt;
    else {
      this.left += dt;
      const steps = Math.floor(this.left / this.h + 1e-6);
      this.left -= steps * this.h;
      if (steps > 0) this.sim(steps, hand, eye);
    }
    this.across(this.torn ? 1 - Math.exp(-dt * 16) : 1 - Math.exp(-dt * 24));
    if (this.torn && this.ground && this.grab < 0) {
      this.quiet = this.V.some((v) => Math.abs(v) > 0.7) ? 0 : this.quiet + dt;
      if (this.quiet > 0.4) this.lie();
    } else this.quiet = 0;
    if (!hand && !this.medium && !this.torn && this.caught && this.grab < 0 && !this.tug && this.mid >= 1 && this.g <= 0) this.calm = this.still();
  }

  /** It hardly moves any more, and nearly where it should. */
  private still() {
    const { P, V, R } = this;
    for (let a = 0; a < P.length; a++) if (Math.abs(V[a]) > 0.05 || Math.abs(P[a] - R[a]) > 0.05) return false;
    return true;
  }
  /** Then it is only laid the rest of the way, and after that nothing at all is worked out. */
  private dozes(dt: number) {
    if (this.asleep) return true;
    if (!this.calm) return false;
    const { P, R } = this;
    const e = 1 - Math.exp(-dt * 5);
    let most = 0;
    for (let a = 0; a < P.length; a++) {
      P[a] += (R[a] - P[a]) * e;
      most = Math.max(most, Math.abs(R[a] - P[a]));
    }
    this.V.fill(0);
    if (most < 0.001) {
      P.set(R);
      this.asleep = true;
    }
    this.across(1);
    return true;
  }

  /** It falls; the name catches its ends; its middle falls on, is held, and comes up into its shape. */
  private arrive() {
    const t = this.since - FALL;
    // (So that it is there at the catch, from whatever height. In the air it keeps its shape loosely; its place falls with it.)
    const g = (2 * this.high) / (CATCH * CATCH);
    this.off = t < 0 ? this.high : Math.max(0, this.high - 0.5 * g * t * t);
    this.voff = t < 0 || t >= CATCH ? 0 : -g * t;
    this.g = t < 0 ? 0 : t < CATCH ? g : this.tall ? 24 : 28;
    this.ends = 0.1;
    this.mid = 0.5;
    if (t < CATCH) return;
    this.off = 0;
    if (!this.landed) {
      this.landed = true;
      // What it brought with it goes into the name.
      for (let a = 0; a < this.V.length; a++) this.V[a] *= this.tall ? 0.09 : 0.11;
      this.onLand();
    }
    this.ends = lerp(0.1, 1, smooth((t - CATCH) / 0.05));
    this.mid = lerp(this.tall ? 0.7 : 0.45, 0.9, smooth((t - CATCH - 0.1) / 0.4));
    if (t > CATCH + 0.4) this.caught = true;
  }

  private sim(steps: number, hand: Touch | null, eye: Eye) {
    const { n, P, O, V, hold, len, lam, bend, h, tug, medium, much, goes } = this;
    const R = medium?.rest ?? this.R;
    medium?.fill(P, much, goes);
    const loosened = medium ? 1 - 0.93 * medium.loose : 1;
    const calms = 1 - Math.pow(0.7, h * 600);
    const torn = this.torn;
    const span = steps * h;
    const held = this.grab;
    if (held >= 0 && hand) {
      const e = 1 - Math.exp(-span * 45);
      // (Seen by the eye: what is nearer is not where the screen says.)
      const k = (eye.far - this.hz) / eye.far;
      this.hx += (hand.x * k - this.hx) * e;
      this.hy += (hand.y * k - eye.up - this.hy) * e;
      const z = R[held * 3 + 2];
      this.hz += ((torn || z > -0.3 ? 1.9 : z) - this.hz) * (1 - Math.exp(-span * 8));
    }
    const from = held >= 0 ? [P[held * 3], P[held * 3 + 1], P[held * 3 + 2]] : null;
    const to = [this.hx, this.hy, this.hz];
    const g = torn ? 34 : this.g;
    const drag = torn ? 0.55 : 2.4 + 2 * this.mid;
    const keep = 1200 * h; // (the share of a step in the film's stiffness)
    const { ground } = this;
    // (Lying loose it curls wider, as film does that has long been on a reel.)
    const loose = torn && ground !== null;
    const curls = [
      { reach: 3, want: 2.8, k: 0.07 * keep },
      { reach: 7, want: 5.9, k: (loose ? 0.11 : 0.035) * keep },
      ...(loose ? [{ reach: 15, want: 10.4, k: 0.08 * keep }] : []),
    ];
    if (tug) {
      tug.t += span;
      if (tug.t > 0.42) this.tug = null;
    }
    const lean = hand && held < 0 && !torn && this.caught ? hand : null;
    let most = 0;
    for (let s = 0; s < steps; s++) {
      lam.fill(0);
      for (let i = 0; i < n; i++) {
        const o = i * 3;
        let kk = torn ? 0 : lerp(34 * this.mid, 1100 * this.ends * loosened, hold[i]);
        let dd = drag + (torn ? 0 : hold[i] * 14 * this.ends);
        let [fx, fy, fz] = [0, -g, 0];
        const q = medium ? much[i] : 0;
        if (q > 0) {
          kk = lerp(kk, lerp(lerp(3.6, 20, hold[i]), 9, medium!.adrift), q);
          dd *= 1 - 0.75 * q;
          fx = (goes[o] - V[o]) * 3.4 * q;
          fy = -g * (1 - 0.97 * q) + (goes[o + 1] - V[o + 1]) * 3.4 * q;
          fz = (goes[o + 2] - V[o + 2]) * 3.4 * q;
        }
        if (loose) fz -= 3 * P[o + 2];
        if (lean) {
          // It leans to a hand that comes near, and goes along with one that goes by.
          const k = eye.far / (eye.far - P[o + 2]);
          const [dx, dy] = [lean.x - P[o] * k, lean.y - (P[o + 1] + eye.up) * k];
          const w = Math.exp(-(dx * dx + dy * dy) / 1.5);
          if (w > 0.01) {
            fx += w * (dx * 26 + lean.vx * 3.4);
            fy += w * (dy * 26 + lean.vy * 3.4);
            fz += w * 17;
          }
        }
        if (tug) {
          const d = Math.min(Math.abs(i - tug.at), n - Math.abs(i - tug.at));
          const w = Math.exp(-(d * d) / 14) * Math.sin(clamp(tug.t / 0.42, 0, 1) * Math.PI);
          fx += tug.x * w;
          fy += tug.y * w;
          fz += tug.z * w;
        }
        V[o] += (fx - kk * (P[o] - R[o]) - dd * V[o]) * h;
        V[o + 1] += (fy - kk * (P[o + 1] - R[o + 1] - this.off) - dd * (V[o + 1] - this.voff)) * h;
        V[o + 2] += (fz - kk * (P[o + 2] - R[o + 2]) - dd * V[o + 2]) * h;
        for (let k = 0; k < 3; k++) {
          O[o + k] = P[o + k];
          P[o + k] += V[o + k] * h;
        }
      }
      if (from) for (let k = 0; k < 3; k++) P[held * 3 + k] = lerp(from[k], to[k], (s + 1) / steps);
      for (let pass = 0; pass < 2; pass++)
        for (let q = 0; q < n; q++) {
          // Its length: film does not stretch, or only just.
          const i = pass ? n - 1 - q : q;
          if (i === this.gap) continue;
          const j = (i + 1) % n;
          const [a, b] = [i * 3, j * 3];
          const [dx, dy, dz] = [P[b] - P[a], P[b + 1] - P[a + 1], P[b + 2] - P[a + 2]];
          const l = Math.sqrt(dx * dx + dy * dy + dz * dz) || 1e-6;
          const [wa, wb] = [i === held ? 0 : 1, j === held ? 0 : 1];
          const soft = 1.2e-6 / (h * h);
          const c = (l - len[i] - soft * lam[i]) / (wa + wb + soft);
          lam[i] += c;
          const f = c / l;
          P[a] += dx * f * wa;
          P[a + 1] += dy * f * wa;
          P[a + 2] += dz * f * wa;
          P[b] -= dx * f * wb;
          P[b + 1] -= dy * f * wb;
          P[b + 2] -= dz * f * wb;
        }
      // Its stiffness: it curls, it does not fold.
      for (let q = 0; q < n * curls.length; q++) {
        const i = q % n;
        const { reach, want: wants, k } = curls[Math.floor(q / n)];
        if (torn && (this.gap - i + n) % n < reach) continue;
        const j = (i + reach) % n;
        const [a, b] = [i * 3, j * 3];
        const [dx, dy, dz] = [P[b] - P[a], P[b + 1] - P[a + 1], P[b + 2] - P[a + 2]];
        const l2 = dx * dx + dy * dy + dz * dz;
        const want = reach === 3 ? bend[i * 2] : reach === 7 ? bend[i * 2 + 1] : len[i] * wants;
        if (l2 >= want * want) continue;
        const l = Math.sqrt(l2) || 1e-6;
        const f = ((l - want) / l) * k * (medium ? 1 + 2.2 * much[i] : 1);
        const [wa, wb] = [i === held ? 0 : 1, j === held ? 0 : 1];
        P[a] += dx * f * wa;
        P[a + 1] += dy * f * wa;
        P[a + 2] += dz * f * wa;
        P[b] -= dx * f * wb;
        P[b + 1] -= dy * f * wb;
        P[b + 2] -= dz * f * wb;
      }
      if (medium) this.smoothed(R, medium.loose, calms);
      if (loose) this.lieOnGround(ground);
      if (torn) this.lieOnLetters();
      else if (held < 0) this.keepOffWords(eye);
      for (let a = 0; a < P.length; a++) V[a] = clamp((P[a] - O[a]) / h, -120, 120);
      if (held >= 0) most = Math.max(most, Math.abs(lam[(held - 1 + n) % n]), Math.abs(lam[held]));
    }
    if (held < 0) return;
    this.pull += (most / (h * h) / (this.tall ? 4800 : 20000) - this.pull) * (1 - Math.exp(-span * 18));
    if (!torn && this.pull > FULL) this.tear();
  }

  /** In water it cannot flutter: small folds are smoothed out of it. (Out of the way it lies off its path, not of the path.) */
  private smoothed(R: Float32Array, loose: number, by: number) {
    const { n, P, V, much, gap, grab } = this;
    for (let i = 0; i < n; i++) {
      const before = (i + n - 1) % n;
      if (i === gap || before === gap || i === grab) continue;
      const calm = Math.max(much[i], loose) * by;
      const [a, b, c] = [before * 3, i * 3, ((i + 1) % n) * 3];
      for (let k = 0; k < 3; k++) {
        V[b + k] += (0.5 * (V[a + k] + V[c + k]) - V[b + k]) * calm;
        P[b + k] += (0.5 * (P[a + k] - R[a + k] + P[c + k] - R[c + k]) - (P[b + k] - R[b + k])) * calm;
      }
    }
  }

  /** The words under it are being read: it comes down to them and no farther, however far it sags. */
  private keepOffWords(eye: Eye) {
    if (!this.words.length) return;
    const { P, O, R, n } = this;
    for (let a = 0; a < n * 3; a += 3) {
      const k = eye.far / (eye.far - P[a + 2]);
      const [x, y] = [P[a] * k, (P[a + 1] + eye.up) * k];
      for (const w of this.words) {
        if (x < w.left || x > w.right || y > w.top || y < w.top - 4) continue;
        // (Never higher than where it belongs.)
        const top = Math.min(w.top / k - eye.up, R[a + 1]);
        if (P[a + 1] >= top) continue;
        P[a + 1] += (top - P[a + 1]) * 0.3;
        O[a + 1] += (P[a + 1] - O[a + 1]) * 0.5;
      }
    }
  }

  /** Torn film does not go through the letters: it lies on them, in front or behind. */
  private lieOnLetters() {
    const { P, O, n, letters } = this;
    for (let a = 0; a < n * 3; a += 3) {
      if (Math.abs(P[a + 2]) > 0.42) continue;
      for (const l of letters) {
        if (Math.abs(P[a] - l.x) > l.w / 2 || Math.abs(P[a + 1] - l.y) > l.h / 2) continue;
        P[a + 2] = O[a + 2] >= 0 ? 0.42 : -0.42;
        O[a] += (P[a] - O[a]) * 0.06;
        O[a + 1] += (P[a + 1] - O[a + 1]) * 0.06;
        break;
      }
    }
  }

  /**
   * It lies on its edge or on its face, does not slide much, and lies over itself here and there (`pile`: reckoned once, not
   * found out by every piece asking every other).
   */
  private lieOnGround({ floor, wall, wide, pile }: Ground) {
    const { P, O, V, W, n } = this;
    for (let i = 0; i < n; i++) {
      const a = i * 3;
      const low = floor + 0.04 + wide * 0.5 * Math.abs(W[a + 1]) + pile[i];
      if (P[a + 1] < low) {
        if (!this.down && V[a + 1] < -6) {
          this.down = true;
          this.onFloor();
        }
        P[a + 1] = low;
        O[a + 1] = low - (low - O[a + 1]) * 0.12;
        O[a] += (P[a] - O[a]) * 0.3;
        O[a + 2] += (P[a + 2] - O[a + 2]) * 0.3;
      }
      if (Math.abs(P[a]) > wall) O[a] = P[a] = Math.sign(P[a]) * wall;
    }
  }

  private tear() {
    const { n, P, lam } = this;
    const g = this.grab;
    // On the side that pulls the harder.
    const before = (g - 1 + n) % n;
    this.gap = lam[g] > lam[before] ? g : before;
    this.pull = 0;
    this.stop = 0.05;
    this.tug = null;
    this.down = false;
    this.burst(34);
    this.onTear(P[g * 3], P[g * 3 + 1]);
  }

  /** The two ends fly apart, back along the way they were pulled. */
  private burst(power: number) {
    const { n, P, V } = this;
    for (let d = 0; d < 26 && d < n / 2; d++) {
      const k = power * Math.exp((-d * d) / 160);
      for (const side of [1, -1]) {
        const i = side > 0 ? (this.gap + 1 + d) % n : (this.gap - d + n) % n;
        const j = (i + side * 4 + n) % n;
        const l = apart(P, i, j) || 1;
        for (let c = 0; c < 3; c++) V[i * 3 + c] += ((P[j * 3 + c] - P[i * 3 + c]) / l) * k;
        V[i * 3 + 2] += k * 0.35;
      }
    }
  }

  /** The way across the film. Whole, it lies as our sign does. Torn, it is carried along: a twist spreads and runs out. */
  across(e0: number) {
    const { n, P, W, T, G, lean, gap } = this;
    const torn = gap >= 0;
    const prev = (i: number) => (torn && gap === (i - 1 + n) % n ? -1 : (i - 1 + n) % n);
    const next = (i: number) => (gap === i ? -1 : (i + 1) % n);
    for (let i = 0; i < n; i++) {
      const [p, q] = [prev(i), next(i)];
      const [a, b] = [(p < 0 ? i : p) * 3, (q < 0 ? i : q) * 3];
      let [x, y, z] = [P[b] - P[a], P[b + 1] - P[a + 1], P[b + 2] - P[a + 2]];
      const l = Math.sqrt(x * x + y * y + z * z) || 1;
      x /= l;
      y /= l;
      z /= l;
      G[i * 3] = x;
      G[i * 3 + 1] = y;
      G[i * 3 + 2] = z;
      const f = Math.sqrt(x * x + y * y) || 1e-3;
      let [wx, wy, wz] = [(-y / f) * Math.cos(lean[i]), (x / f) * Math.cos(lean[i]), Math.sin(lean[i])];
      let e = e0;
      if (torn) {
        // (Only a hint: it would rather show its face than its edge.)
        if (wx * W[i * 3] + wy * W[i * 3 + 1] + wz * W[i * 3 + 2] < 0) [wx, wy, wz] = [-wx, -wy, -wz];
        e = 0.035 * smooth(f * 1.4 - 0.2);
      }
      square(W, i, G, lerp(W[i * 3], wx, e), lerp(W[i * 3 + 1], wy, e), lerp(W[i * 3 + 2], wz, e));
    }
    if (!torn) return;
    for (let pass = 0; pass < 10; pass++) {
      // How much it turns from each joint to the next, about its own line.
      for (let i = 0; i < n; i++) {
        const j = next(i);
        if (j < 0) {
          T[i] = 0;
          continue;
        }
        const [a, b] = [i * 3, j * 3];
        const [x, y, z] = [W[a + 1] * W[b + 2] - W[a + 2] * W[b + 1], W[a + 2] * W[b] - W[a] * W[b + 2], W[a] * W[b + 1] - W[a + 1] * W[b]];
        T[i] = Math.atan2(x * G[a] + y * G[a + 1] + z * G[a + 2], W[a] * W[b] + W[a + 1] * W[b + 1] + W[a + 2] * W[b + 2]);
      }
      for (let i = 0; i < n; i++) {
        const a = prev(i);
        const by = 0.24 * (T[i] - (a < 0 ? 0 : T[a]));
        const o = i * 3;
        const [x, y, z] = [G[o + 1] * W[o + 2] - G[o + 2] * W[o + 1], G[o + 2] * W[o] - G[o] * W[o + 2], G[o] * W[o + 1] - G[o + 1] * W[o]];
        const [c, s] = [Math.cos(by), Math.sin(by)];
        square(W, i, G, W[o] * c + x * s, W[o + 1] * c + y * s, W[o + 2] * c + z * s);
      }
    }
  }
}

const apart = (P: Float32Array, i: number, j: number) => Math.hypot(P[i * 3] - P[j * 3], P[i * 3 + 1] - P[j * 3 + 1], P[i * 3 + 2] - P[j * 3 + 2]);

/** Puts x, y, z in slot i, squared to the film's line there and one long. */
function square(W: Float32Array, i: number, G: Float32Array, x: number, y: number, z: number) {
  const o = i * 3;
  const d = x * G[o] + y * G[o + 1] + z * G[o + 2];
  x -= d * G[o];
  y -= d * G[o + 1];
  z -= d * G[o + 2];
  const l = Math.sqrt(x * x + y * y + z * z);
  if (l < 0.02) return;
  W[o] = x / l;
  W[o + 1] = y / l;
  W[o + 2] = z / l;
}

/** The loop at rest as joints: `up` a loop that stands. Our sign: across once while up and down twice. */
export function loopOf(rest: { x: Float32Array; y: Float32Array; z: Float32Array; t: Float32Array }, deep: number, n: number, tall = false): Shape {
  const step = (rest.x.length - 1) / n;
  const out: Shape = { rest: new Float32Array(n * 3), lean: new Float32Array(n), hold: new Float32Array(n), tall };
  for (let i = 0; i < n; i++) {
    const s = i * step;
    out.rest.set([rest.x[s], rest.y[s], rest.z[s] * deep], i * 3);
    out.lean[i] = 0.62 + 0.3 * Math.sin(rest.t[s] * 2 + 0.5);
    // The film's two far ends lie round the name: there it holds.
    out.hold[i] = smooth(1.1 - Math.abs(Math.cos(rest.t[s])) * 1.5);
  }
  return out;
}
