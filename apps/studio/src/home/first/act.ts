// @ts-nocheck From our website's first screen (lib/film/act.ts, checked and tested there with three's types, which OVS does not carry).
// The first scene: the film falls over the name and is caught by it. It can be taken, pulled, torn and thrown about; one
// Undo runs all of that backwards. What is typed is printed on it, one letter to a frame. It has the film as long as the
// first screen is the one being looked at; as the page goes on it gives the film back, whole, to poses.ts.
import * as THREE from 'three';
import { Cards } from './cards';
import { WAYS, type Letter, type Letters } from './letters';
import { ARRIVED, Rope, loopOf, type Eye, type Touch, type Words } from './rope';
import type { Strip } from './strip';
import { Tape, backwards, wayBack } from './tape';
import { letters as split, middle, strokes, type Stroke } from './typing';

const { clamp, lerp } = THREE.MathUtils;
const smooth = (x: number) => {
  const t = clamp(x, 0, 1);
  return t * t * (3 - 2 * t);
};
const inOut = (x: number) => (x < 0.5 ? 4 * x * x * x : 1 - Math.pow(-2 * x + 2, 3) / 2);

/** From one frame to the next when a letter is typed, in seconds. */
const KEY = 0.078;
/** Every frame of it is a card or a window. */
const ALL = 40;
/** Nobody undoes it: after so many seconds it undoes itself. */
const ALONE = 6;
/** The page has gone on by this much of a screen: the film is given back, from here to there. */
const LEAVES = [0.22, 0.52] as const;
/** And this much: what was torn is made whole again. */
const HEALS = 0.08;

export interface ActEvents {
  /** Torn, or whole again. */
  onTorn(torn: boolean): void;
  /** All of it has fallen out of the picture. */
  onGone(): void;
}

export class Act {
  readonly rope: Rope;
  private readonly slices: Float32Array;
  private readonly carried: Float32Array;
  private tape: Tape | null = null;
  private back: { t: number; long: number } | null = null;
  private gone = 0;
  private readonly now: Float32Array;
  /** How much of the film is this scene's, 0..1. */
  k = 0;
  private eye: Eye = { far: 20, up: 0 };
  // What is typed.
  private cards: Cards | null = null;
  private words: string[] = [];
  private queue: Stroke[] = [];
  private first = 0;
  private gate = 0;
  private front = 0;
  private from = 0;
  private to = 0;
  private go = 1;
  private pending: Stroke | null = null;
  private printing: { at: number; t: number } | null = null;
  private reach = 0;
  private titled = false;
  private feed = 0;
  private owed = 0;

  constructor(
    private readonly strip: Strip,
    private readonly letters: Letters,
    private readonly renderer: THREE.WebGLRenderer,
    private readonly lite: boolean,
    private readonly still: boolean,
    private readonly on: ActEvents,
  ) {
    const n = strip.N / 3;
    this.rope = new Rope(n, lite ? 300 : 600);
    this.slices = new Float32Array((strip.N + 1) * 3);
    this.carried = new Float32Array((strip.N + 1) * 3);
    this.now = new Float32Array(n * 6);
    this.rope.onLand = () => {
      // The name feels it: the upper line takes the blow.
      for (const l of letters.all) letters.strike(l.x, l.y, 0, l.row === 0 ? -9 : -6, (l.order % 2 ? 1 : -1) * 1.2, 0.5);
    };
    this.rope.onTear = (x, y) => {
      this.tape?.mark();
      for (const l of letters.all) {
        const far = Math.hypot(l.x - x, l.y - y) || 1;
        letters.strike(l.x, l.y, ((l.x - x) / far) * 5, ((l.y - y) / far) * 5, -5 * Math.exp(-far / 4), 0.45);
      }
      navigator.vibrate?.(18);
      on.onTorn(true);
    };
  }

  /** The strip has its loop and the letters stand: `words` are what it keeps clear of. */
  shape(words: Words[]) {
    const { strip, rope, letters } = this;
    const was = rope.torn;
    rope.shape(loopOf(strip.rest, strip.loop.Z, rope.n, strip.loop.up));
    rope.words = words;
    rope.letters = letters.all;
    this.tape = this.back = null;
    this.gone = 0;
    if (was) this.on.onTorn(false);
    // The gate, where letters are printed: on the front stretch, towards its end, so that the words stand before it.
    const { t, z } = strip.rest;
    let [i, f] = [0, 0];
    while (t[i] < (strip.loop.up ? 0.55 : 0.72)) i++;
    for (let k = 0; k <= strip.N; k++) if (z[k] > z[f]) f = k;
    this.gate = Math.floor((i / strip.N) * strip.cells);
    this.front = Math.floor((f / strip.N) * strip.cells);
  }

  /** Lets it fall from over the edge of the screen. */
  begin(high: number) {
    this.rope.begin(high);
  }

  /**
   * Lent to what happens to the page (happening.ts): nobody else may take it, and between Strip.lay and Strip.skin it is led
   * wherever that likes. 'swings': on its own rope it goes on; 'sparely': at every second frame; 'rests': nothing of it is
   * worked out. Null: it is its own again, whole; from where it was led, `C` (as last drawn), it flies home.
   */
  lent: 'swings' | 'sparely' | 'rests' | null = null;
  lend(how: 'swings' | 'sparely' | 'rests') {
    if (!this.lent && this.held) this.drop();
    this.lent = how;
  }
  takeBack(C: Float32Array | null = null) {
    if (!this.lent) return;
    this.lent = null;
    const { strip, carried, rope } = this;
    strip.parted = -9;
    strip.wide.fill(1);
    if (!C) return;
    for (let a = 0; a < C.length; a++) {
      const off = C[a] - strip.C[a];
      carried[a] += off;
      strip.D[a] += off;
      strip.C[a] = C[a];
    }
    // (Gone to where the rope does not hold it: the strip's own springs bring it.)
    if (this.k <= 0) strip.V.fill(0);
    else if (rope.asleep) rope.shake(0.5);
  }

  /** It is there and may be taken. */
  get ready() {
    return !this.still && !this.lent && this.k > 0.98 && this.rope.caught && !this.back && !this.gone;
  }
  get torn() {
    return this.rope.torn;
  }
  get held() {
    return this.rope.grab >= 0;
  }

  // ---------------------------------------------------------------- the hand
  /** The slice under a point of the screen, seen by the eye; -1: none within `reach` film widths. */
  private under(x: number, y: number, reach: number) {
    const { C, N, loop } = this.strip;
    let best = loop.W * reach;
    let g = -1;
    let front = -99;
    // (What is behind a letter is not under the hand: the letter is.)
    const letter = this.letters.at(x, y - this.eye.up);
    for (let i = 0; i <= N; i += 2) {
      if (letter && C[i * 3 + 2] < 0) continue;
      const k = this.eye.far / (this.eye.far - C[i * 3 + 2]);
      const d = Math.hypot(C[i * 3] * k - x, C[i * 3 + 1] * k - y) / k;
      // Of two that lie over each other, the one in front.
      if (d < best || (d < loop.W * 0.5 && C[i * 3 + 2] > front + 0.8)) [best, g, front] = [d, i, C[i * 3 + 2]];
    }
    return g;
  }
  over(x: number, y: number) {
    return this.ready && this.under(x, y, 0.62) >= 0;
  }
  /** Takes hold of it, if it is there. A finger is broader than a pointer. */
  take(x: number, y: number, finger: boolean) {
    if (!this.ready) return false;
    const g = this.under(x, y, finger ? 1 : 0.62);
    if (g < 0) return false;
    this.rope.take(Math.round(g / 3) % this.rope.n);
    if (!this.torn) this.tape = new Tape();
    return true;
  }
  drop() {
    this.rope.drop();
    // Let go before it tore: nothing to undo.
    if (!this.torn) this.tape = null;
  }
  shake(k: number) {
    if (!this.still && !this.torn && !this.back && !this.lent) this.rope.shake(k);
  }
  /** A letter was struck: the film on it is thrown off it a little. */
  jolt(l: Letter, hard: number) {
    if (!this.still && this.k > 0.5 && this.rope.caught && !this.back && !this.gone) this.rope.lift(l, 2 + hard * 4);
  }
  /** Pulls at itself a little, once: this way. */
  invite() {
    const { rope, strip } = this;
    if (!this.ready) return;
    const i = Math.round(((this.gate + 0.5) / strip.cells) * rope.n);
    rope.nudge(i, 60, strip.loop.up ? 40 : 90, 110);
  }

  /** All that happened to it runs backwards. Answers whether there was anything. */
  undo(quick = 1) {
    if (!this.torn || this.back || !this.tape) return this.back !== null;
    this.rope.drop();
    this.back = { t: 0, long: wayBack(this.tape.seconds) * quick };
    this.gone = 0;
    this.on.onTorn(false);
    return true;
  }

  private rewind(dt: number) {
    const { rope, tape, back, letters, now } = this;
    if (!tape || !back) return;
    back.t += dt;
    const x = clamp(back.t / back.long, 0, 1);
    letters.asleep = false;
    const at = backwards(x, tape.last);
    const f = tape.read(at, new Float32Array(now.length + letters.all.length * WAYS));
    rope.P.set(f.subarray(0, rope.n * 3));
    rope.W.set(f.subarray(rope.n * 3, rope.n * 6));
    letters.all.forEach((l, c) => {
      for (let q = 0; q < WAYS; q++) [l.q[q], l.v[q]] = [f[now.length + c * WAYS + q], 0];
    });
    if (rope.gap >= 0 && at <= tape.torn) rope.gap = -1;
    if (x < 1) return;
    rope.gap = -1;
    rope.V.fill(0);
    this.tape = this.back = null;
    rope.shake(2.2);
  }
  private moment = () => {
    const { rope, letters, now } = this;
    const f = new Float32Array(now.length + letters.all.length * WAYS);
    f.set(rope.P);
    f.set(rope.W, rope.n * 3);
    letters.all.forEach((l, i) => f.set(l.q, now.length + i * WAYS));
    return f;
  };

  // ---------------------------------------------------------------- what is typed
  /** What stands in the field stands on the film: only what is new of it is printed. */
  type(text: string) {
    const next = split(text);
    if (next.length) this.undo(0.5);
    if (next.length && !this.words.length) {
      this.cards ??= new Cards(this.renderer, this.lite);
      this.strip.uniforms.tTyped.value = this.cards.sheet.texture;
      this.cards.wipe();
      this.queue = [];
      // The first letter: the film stands still for it, on a whole frame.
      this.first = Math.ceil(this.feed) + this.gate;
      [this.from, this.to, this.go] = [this.feed, this.feed, 1];
    }
    this.titled = false;
    this.queue.push(...strokes(this.words, next));
    this.words = next;
  }
  /** Words that become nothing here stand in the middle of the front, as a title. */
  title() {
    this.titled = true;
  }
  /** What was typed leaves the film: its frames are pictures again, from the far ones to the last that was printed. */
  untype() {
    this.words = [];
    this.queue = [];
    this.pending = this.printing = null;
    this.go = 1;
    this.titled = false;
    this.reach = Math.min(this.reach, 16);
  }

  private typing(dt: number, kept: number) {
    const { cards, strip } = this;
    const u = strip.uniforms.uTyped.value;
    if (!cards) return false;
    if (!this.words.length && !this.queue.length) {
      if (u.y < u.x) return false;
      this.reach -= dt * 30;
      // (Past nothing around them, the letters go too, the outer ones first.)
      if (!this.still && this.reach > -(u.y - u.x) / 2 - 1) u.z = this.reach;
      else {
        u.set(0, -1, 0);
        this.reach = 0;
        cards.rest();
      }
      return false;
    }
    this.feed = kept;
    // The same frames come round every 32: from where the film has run to meanwhile, the nearest are taken.
    const span = 32 * Math.round((kept - (this.to || kept)) / 32);
    if (span) {
      this.first += span;
      this.to += span;
      this.from += span;
      if (this.printing) this.printing.at += span;
    }
    const goes = (by: number) => {
      if (this.go < 1 && (this.go = Math.min(1, this.go + by)) >= 1) this.land();
      if (this.go >= 1 && this.queue.length) this.next();
    };
    if (this.still) while (this.queue.length || this.go < 1) goes(1);
    // (Many at once, words that were pasted, go quicker.)
    else if (!this.back) goes((dt / KEY) * (1 + this.queue.length / 5));
    if (this.printing) {
      const p = this.printing;
      p.t += dt;
      const x = this.still ? 1 : clamp(p.t / 0.13, 0, 1);
      cards.print(p.at, 1 + 0.75 * (1 - x) ** 3 - 0.06 * Math.sin(x * Math.PI));
      if (x >= 1) this.printing = null;
    }
    this.reach = this.still ? ALL : Math.min(ALL, this.reach + dt * ALL * 1.3);
    u.set(this.first, this.first + Math.max(0, this.words.length - 1), this.reach);
    if (this.held || this.torn || this.back) return true;
    // Pulled by its holes: a start, a stop. A title goes to the middle; what the page did to it meanwhile is caught up with.
    const wants = this.titled && !this.queue.length && this.go >= 1 ? middle(this.first, this.words.length) - this.front : lerp(this.from, this.to, inOut(this.go));
    const slow = !this.still && (this.titled || Math.abs(wants - kept) > 1.5);
    this.feed = kept + (wants - kept) * (slow ? 1 - Math.exp(-dt * 5) : 1);
    return true;
  }
  private next() {
    const s = this.queue.shift()!;
    const i = this.first + s.at;
    if (s.do === 'clear') {
      this.cards!.clear(i);
      if (this.printing?.at === i) this.printing = null;
      this.travel(i - 1);
      return;
    }
    this.pending = s;
    if (s.do === 'over') this.land();
    else this.travel(i);
  }
  private travel(frame: number) {
    this.from = this.go >= 1 && Math.abs(this.to - this.feed) < 1.5 ? this.feed : this.to;
    this.to = frame - this.gate;
    this.go = 0;
  }
  /** A frame has come to the gate: the letter is struck into it. */
  private land() {
    const s = this.pending;
    this.pending = null;
    if (!s || s.do === 'clear') return;
    const { cards, rope, letters } = this;
    const i = this.first + s.at;
    // (Room for what is still to come.)
    if (s.do === 'print') cards!.clear(i + 9);
    if (s.char === ' ') return cards!.clear(i);
    if (this.printing && this.printing.at !== i) cards!.print(this.printing.at);
    cards!.ink(s.char, s.at);
    this.printing = { at: i, t: s.do === 'over' ? 0.06 : 0 };
    if (this.still) return;
    // The film gives, and what stands behind it feels it.
    const g = Math.round(((this.gate + 0.5) / this.strip.cells) * rope.n);
    rope.knock(g, 0, 0, -5);
    letters.strike(rope.R[g * 3], rope.R[g * 3 + 1], 0, 0, -3, 0.9);
  }

  // ---------------------------------------------------------------- every frame
  /**
   * Goes on by dt and lays the strip. `away`: how much of a screen the page has gone on; `up`: how high the name stands.
   * `low`: under the picture. `kept`: where the film ran a moment ago; `runs`: where it would run to by itself. Answers where it is.
   */
  step(dt: number, t: { hand: Touch | null; far: number; up: number; low: number; away: number; kept: number; runs: number }): number {
    const { rope, strip, still } = this;
    this.eye = { far: t.far, up: t.up };
    const k = 1 - smooth((t.away - LEAVES[0]) / (LEAVES[1] - LEAVES[0]));
    if (k > 0 && this.k <= 0) {
      this.carried.set(strip.D);
      strip.V.fill(0);
    }
    this.k = k;
    this.feed = this.held || this.torn || this.back ? t.kept : t.runs;
    if (k <= 0) {
      this.leave();
      return t.runs;
    }
    if (t.away > LEAVES[0] && this.held) this.drop();
    if (t.away > HEALS && this.torn) this.undo(0.45);
    if (still) strip.D.fill(0);
    else {
      if (this.back) this.rewind(dt);
      else {
        // (A hand that is far off costs nothing.)
        const near = t.hand && !this.lent && (this.held || (this.ready && this.under(t.hand.x, t.hand.y, 2.6) >= 0)) ? t.hand : null;
        const turn = this.lent === 'rests' || (this.lent === 'sparely' && !this.owed);
        if (!turn) rope.step(Math.min(0.033, dt + this.owed), near, this.eye);
        this.owed = turn && this.lent === 'sparely' ? dt : 0;
        if (this.tape && !this.gone) this.tape.record(dt, this.moment);
        this.brush(dt);
      }
      if (this.torn && !this.gone && !this.held && !this.back && rope.below(t.low - t.up)) {
        this.gone = 1e-3;
        this.on.onGone();
      }
      if (this.gone && (this.gone += dt) > ALONE) this.undo();
      this.lay(dt);
    }
    const u = strip.uniforms;
    const link = strip.cells / rope.n;
    // (The nearer it is to being given back, the narrower the tear.)
    if (rope.gap >= 0) u.uGap.value.set((rope.gap + 0.5) * link - 0.11 * k, (rope.gap + 0.5) * link + 0.11 * k);
    else u.uGap.value.set(-9, -9);
    u.uStress.value.set(Math.max(0, rope.grab) * link, this.torn || this.back ? 0 : smooth((rope.pull - 0.35) / 0.65));
    // As the page goes on, its windows are pictures again.
    if (this.typing(dt, t.kept)) u.uTyped.value.z = lerp(-this.words.length / 2 - 1, Math.min(this.reach, k < 1 ? 16 : ALL), k);
    return this.feed;
  }

  /** Whether the film is to be drawn at all. */
  get shown() {
    return this.k <= 0 || (!this.gone && (this.still || !this.rope.waits));
  }
  /** How long the arrival takes, in seconds. */
  static readonly arrived = ARRIVED;

  /** The page has gone on: whatever was done to it is over. */
  private leave() {
    const { rope, strip } = this;
    if (!rope.asleep || this.torn || this.back) {
      const was = this.torn && !this.back;
      rope.reset();
      this.tape = this.back = null;
      this.gone = 0;
      if (was) this.on.onTorn(false);
    }
    if (strip.held) {
      strip.held = null;
      strip.D.fill(0);
    }
    strip.uniforms.uGap.value.set(-9, -9);
    strip.uniforms.uStress.value.y = 0;
    strip.uniforms.uTyped.value.set(0, -1, 0);
    this.printing = null;
  }

  /** Between its joints the film is a smooth curve; where it is torn, each side ends. */
  private lay(dt: number) {
    const { strip, rope, k, slices, carried } = this;
    const { D, rest, N, loop } = strip;
    const { P, W, n, gap } = rope;
    const fade = Math.exp(-dt * 8);
    if (rope.asleep && !this.back) {
      strip.held = null;
      for (let a = 0; a < D.length; a++) D[a] = carried[a] *= fade;
      return;
    }
    const at = (i: number) => ((i % n) + n) % n;
    for (let i = 0; i < n; i++) {
      const j = at(i + 1);
      const a = (gap === at(i - 1) ? i : at(i - 1)) * 3;
      const b = (gap === j ? j : at(i + 2)) * 3;
      const [p, q] = [i * 3, j * 3];
      const torn = gap === i;
      for (let s = 0; s < 3; s++) {
        const o = i * 3 + s;
        const x = s / 3;
        const [r0, r1, r2] = [rest.x[o], rest.y[o], rest.z[o] * loop.Z];
        for (let c = 0; c < 3; c++) {
          const [p0, p1, p2, p3] = [P[a + c], P[p + c], P[q + c], P[b + c]];
          const v = torn ? (x < 0.5 ? p1 : p2) : 0.5 * (2 * p1 + (p2 - p0) * x + (2 * p0 - 5 * p1 + 4 * p2 - p3) * x * x + (3 * p1 - p0 - 3 * p2 + p3) * x * x * x);
          D[o * 3 + c] = (v - (c === 0 ? r0 : c === 1 ? r1 : r2)) * k + (carried[o * 3 + c] *= fade);
          slices[o * 3 + c] = lerp(W[p + c], W[q + c], x);
        }
      }
    }
    for (let c = 0; c < 3; c++) {
      D[N * 3 + c] = D[c];
      slices[N * 3 + c] = slices[c];
    }
    strip.held = { W: slices, k, gap: gap >= 0 ? gap * 3 + 2 : -9 };
  }

  /** What goes by the letters fast takes them along a little. */
  private brush(dt: number) {
    const { rope, letters } = this;
    if (rope.asleep || !rope.caught) return;
    const { P, V, n } = rope;
    for (let i = 0; i < n; i += 4) {
      const a = i * 3;
      const v = Math.hypot(V[a], V[a + 1], V[a + 2]);
      if (v < 5 || Math.abs(P[a + 2]) > 2.2) continue;
      const k = Math.min(1, dt * 60) * (this.torn ? 0.02 : 0.012);
      letters.strike(P[a], P[a + 1], V[a] * k, V[a + 1] * k, V[a + 2] * k - Math.sign(P[a + 2]) * v * k * 0.35, 0.5);
    }
  }

  dispose() {
    this.cards?.dispose();
    this.strip.held = null;
  }
}
