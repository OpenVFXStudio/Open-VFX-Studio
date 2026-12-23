// @ts-nocheck From our website's first screen (lib/film/flood/whale-shape.ts, checked and tested there with three's types, which OVS does not carry).
// A humpback, made in code. Its body is cross sections along a spine (lengths as shares of its own length, taken from
// published proportions: flippers near a third, flukes near a third across, the back fin two thirds of the way back, the
// pleats from chin to navel). Pure numbers; whale.ts gives it a skin and swims it.
import { ss, type Vec } from './sums';

export const EYE = [0.212, -0.036] as const;
/** Where the flipper is hung. */
export const FIN = [0.315, -0.052, 0.074] as const;

// x (0 the snout, 1 the notch of the flukes), back, belly, half its width, the height at which it is widest
const BODY: readonly (readonly [number, number, number, number, number])[] = [
  [0, 0.0, -0.016, 0.006, -0.008],
  [0.012, 0.0085, -0.03, 0.022, -0.012],
  [0.045, 0.0155, -0.05, 0.041, -0.02],
  [0.095, 0.0265, -0.071, 0.057, -0.029],
  [0.145, 0.0385, -0.088, 0.0695, -0.034],
  [0.195, 0.054, -0.1005, 0.0795, -0.034],
  [0.25, 0.0655, -0.109, 0.0885, -0.03],
  [0.32, 0.077, -0.1135, 0.0965, -0.024],
  [0.4, 0.085, -0.1115, 0.1, -0.017],
  [0.48, 0.0875, -0.1025, 0.0975, -0.01],
  [0.56, 0.0845, -0.087, 0.0875, -0.003],
  [0.64, 0.0775, -0.067, 0.0705, 0.004],
  [0.72, 0.063, -0.0465, 0.0505, 0.009],
  [0.8, 0.0485, -0.03, 0.0325, 0.011],
  [0.88, 0.0385, -0.0185, 0.0195, 0.011],
  [0.94, 0.031, -0.012, 0.0135, 0.0095],
  [1, 0.0135, -0.001, 0.008, 0.006],
];
const at = (x: number, k: 1 | 2 | 3 | 4) => {
  let i = 1;
  while (i < BODY.length - 1 && BODY[i][0] < x) i++;
  const [a, b] = [BODY[i - 1], BODY[i]];
  const [p, n] = [BODY[Math.max(0, i - 2)], BODY[Math.min(BODY.length - 1, i + 1)]];
  const w = b[0] - a[0];
  const t = Math.max(0, Math.min(1, (x - a[0]) / w));
  const ma = i === 1 ? (b[k] - a[k]) * 1.4 : ((b[k] - p[k]) / (b[0] - p[0])) * w;
  const mb = i === BODY.length - 1 ? b[k] - a[k] : ((n[k] - a[k]) / (n[0] - a[0])) * w;
  const [t2, t3] = [t * t, t * t * t];
  return a[k] * (2 * t3 - 3 * t2 + 1) + ma * (t3 - 2 * t2 + t) + b[k] * (3 * t2 - 2 * t3) + mb * (t3 - t2);
};
/** The line of the mouth: long, nearly straight, and down in a bow before the eye. */
const mouth = (x: number) => -0.0045 - 0.045 * x + 0.1 * x * x - 0.034 * Math.pow(ss(0.135, 0.205, x), 1.5);

/** Knobs on the head: [x, which row, side, size]. */
const KNOBS: [x: number, row: number, side: number, size: number][] = [];
for (let i = 0; i < 6; i++) KNOBS.push([0.024 + i * 0.024 + 0.004 * Math.sin(i * 7), 9, 0, 0.0052 - i * 0.0004]);
for (let i = 0; i < 8; i++) KNOBS.push([0.018 + i * 0.0195 + 0.0045 * Math.sin(i * 11), 1, 1, 0.0043 + 0.001 * Math.sin(i * 5)]);
for (let i = 0; i < 5; i++) KNOBS.push([0.03 + i * 0.025 + 0.006 * Math.sin(i * 4 + 1), 2, 1, 0.0034 + 0.0007 * Math.sin(i * 9)]);
for (let i = 0; i < 6; i++) KNOBS.push([0.014 + i * 0.02 + 0.006 * Math.sin(i * 13), -1, 1, 0.0042 + 0.0011 * Math.sin(i * 3)]);
for (let i = 0; i < 4; i++) KNOBS.push([0.02 + i * 0.022 + 0.005 * Math.sin(i * 6), -2, 1, 0.0032]);

/** The ring that was asked last: many points in a row are on the same. */
const ring = { x: -1, top: 0, bot: 0, wide: 0, mid: 0 };
/** The skin at x, so far round from the back (0) to the belly (PI). */
function skinAt(x: number, a: number, out: Vec) {
  if (x !== ring.x) Object.assign(ring, { x, top: at(x, 1), bot: at(x, 2), wide: at(x, 3), mid: at(x, 4) });
  const { top, bot, wide, mid } = ring;
  const [c, s] = [Math.cos(a), Math.sin(a)];
  const head = ss(0.24, 0.08, x);
  let y = c >= 0 ? mid + (top - mid) * Math.pow(c, 1 - 0.28 * head) : mid + (bot - mid) * Math.pow(-c, 0.94);
  let z = wide * Math.pow(Math.max(0, s), 0.93);
  // The upper jaw is the narrower; the lip of the lower one stands out round it.
  const m = mouth(x);
  const jaw = ss(0.2, 0.15, x);
  z *= 1 - 0.13 * jaw * ss(-0.001, 0.007, y - m) + 0.02 * jaw * ss(0.004, -0.004, y - m) * ss(-0.035, -0.012, y - m);
  // The rise before the blowholes, the back fin, the knuckles behind it.
  const crown = Math.exp(-Math.pow(z / 0.022, 2)) * (c > 0 ? 1 : 0);
  y += crown * 0.0075 * ss(0.165, 0.192, x) * ss(0.235, 0.2, x);
  const f = (x - 0.645) / 0.062;
  if (f > 0 && f < 1.25 && c > 0) {
    const blade = Math.exp(-Math.pow(z / (0.0065 - 0.003 * f), 2));
    y += blade * 0.034 * Math.pow(ss(0, 0.86, f), 1.35) * ss(1.25, 0.93, f);
  }
  y += Math.exp(-Math.pow(z / 0.01, 2)) * (c > 0 ? 1 : 0) * 0.0022 * ss(0.71, 0.74, x) * ss(0.93, 0.88, x) * (0.5 + 0.5 * Math.cos((x - 0.72) * 330));
  out[0] = x;
  out[1] = y;
  out[2] = z;
  return out;
}

/** Where on the skin each knob sits, for the drawing of the skin. */
export function knobs(): [number, number, number, number][] {
  const p: Vec = [0, 0, 0];
  return KNOBS.map(([x, row, , r]) => {
    const m = mouth(x);
    if (row === 9) {
      skinAt(x, 0, p);
      return [...p, r];
    }
    // By angle: the one whose height is the wanted one.
    const want = row === 1 ? m + 0.0085 : row === 2 ? m + 0.0175 : row === -1 ? m - 0.013 : m - 0.03;
    let best = 9;
    let found = 1.5;
    for (let a = 0.05; a < 3.1; a += 0.01) {
      skinAt(x, a, p);
      const d = Math.abs(p[1] - want);
      if (d < best) [best, found] = [d, a];
    }
    skinAt(x, found, p);
    return [...p, r];
  });
}

/** How many knobs there are. */
export const KNOBBED = KNOBS.length;

export interface Shape {
  position: number[];
  normal: number[];
  /** The way along it, for the relief. */
  tang: number[];
  uv: number[];
  /** 0 the body, 1 and 2 the flippers, 3 the flukes. */
  part: number[];
  index: number[];
}
type Sheet = (u: number, v: number, out: Vec) => unknown;

/** All of it as triangles, one long, in steps: `lite`, about a third of them. */
export function* shaping(lite: boolean): Generator<undefined, Shape> {
  const pos: number[] = [];
  const nor: number[] = [];
  const tan: number[] = [];
  const uv: number[] = [];
  const part: number[] = [];
  const idx: number[] = [];
  const grid = function* (nu: number, nv: number, f: Sheet, kind: number, flip: number, box: readonly [number, number, number, number]) {
    const o = pos.length / 3;
    const [p, a, b]: Vec[] = [[0, 0, 0], [0, 0, 0], [0, 0, 0]];
    for (let i = 0; i <= nu; i++) {
      if (i % 40 === 39) yield;
      for (let j = 0; j <= nv; j++) {
        const [u, v] = [i / nu, j / nv];
        f(u, v, p);
        pos.push(p[0], p[1], p[2]);
        uv.push(box[0] + box[2] * u, box[1] + box[3] * v);
        part.push(kind);
        if (i < nu && j < nv) {
          const q = o + i * (nv + 1) + j;
          const r = q + nv + 1;
          if (flip > 0) idx.push(q, r, q + 1, r, r + 1, q + 1);
          else idx.push(q, q + 1, r, r, q + 1, r + 1);
        }
      }
    }
    // Which way it faces: from its neighbours. (Round the edge a half goes on in its mirror; what is closed goes on in itself.)
    const P = (i: number, j: number, out: Vec) => {
      let m = 1;
      if (j < 0) [j, m] = kind ? [nv - 1, 1] : [1, -1];
      if (j > nv) [j, m] = kind ? [1, 1] : [nv - 1, -1];
      const q = (o + Math.max(0, Math.min(nu, i)) * (nv + 1) + j) * 3;
      out[0] = pos[q];
      out[1] = pos[q + 1];
      out[2] = pos[q + 2] * m;
      return out;
    };
    for (let i = 0; i <= nu; i++) {
      if (i % 40 === 0) yield;
      for (let j = 0; j <= nv; j++) {
        P(i + 1, j, a);
        P(i - 1, j, b);
        let [tx, ty, tz] = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        P(i, j + 1, a);
        P(i, j - 1, b);
        const [bx, by, bz] = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        const t = Math.hypot(tx, ty, tz) || 1;
        [tx, ty, tz] = [tx / t, ty / t, tz / t];
        let [x, y, z] = [(ty * bz - tz * by) * -flip, (tz * bx - tx * bz) * -flip, (tx * by - ty * bx) * -flip];
        const l = Math.hypot(x, y, z);
        if (l < 1e-9) [x, y, z] = [-1, 0, 0];
        else [x, y, z] = [x / l, y / l, z / l];
        nor.push(x, y, z);
        tan.push(tx, ty, tz);
      }
    }
  };
  const k = lite ? 0.6 : 1;
  const r = (n: number) => Math.round(n * k);
  // (More rings where the head and the back fin are.)
  const along = (u: number) => {
    const t = u * 2.05;
    return t < 0.8 ? 0.25 * Math.pow(t / 0.8, 1.25) : t < 1.3 ? 0.25 + (t - 0.8) * 0.75 : t < 1.6 ? 0.625 + (t - 1.3) * 0.35 : 0.73 + ((t - 1.6) / 0.45) * 0.27;
  };
  for (const side of [1, -1])
    yield* grid(r(200), r(44), (u, v, o) => {
      skinAt(along(u), v * Math.PI, o);
      o[2] *= side;
    }, 0, side, [0, 0, 1, 0.6667]);
  // (The skin's picture goes by place along the body, not by ring.)
  const n0 = pos.length / 3;
  for (let i = 0; i < n0; i++) uv[i * 2] = pos[i * 3];

  // The flipper, in its own space: x back along its breadth, y its thickness, z out along it. A long wing, knobs before, scallops behind.
  const LEN = 0.305;
  const wing = (t: number) => {
    // t: 0 the shoulder, 1 the tip
    const knob = 0.0042 * Math.pow(Math.abs(Math.cos(t * 9.6 * Math.PI)), 2.4) * ss(0.12, 0.3, t) * ss(1.01, 0.9, t) * (0.7 + 0.5 * Math.sin(t * 17));
    const lead = -0.036 + 0.03 * t * t * t - 0.012 * Math.sin(t * Math.PI) - knob + 0.011 * Math.pow(ss(0.84, 1, t), 2);
    const back = 0.03 + 0.012 * Math.sin(Math.min(1, t * 1.7) * Math.PI) - 0.012 * t + 0.0025 * Math.sin(t * 41) * ss(0.35, 0.6, t) - 0.009 * Math.pow(ss(0.8, 1, t), 2);
    return [lead, back, 0.0125 * (1 - 0.72 * t)];
  };
  const fin = (side: number): Sheet => (u, v, o) => {
    const t = u * 0.999;
    const [lead, back, thick] = wing(t);
    const a = v * Math.PI * 2;
    const c = 0.5 - 0.5 * Math.cos(a);
    const end = Math.sqrt(Math.max(0, 1 - Math.pow(Math.max(0, (t - 0.86) / 0.14), 2.2)));
    const mid = (lead + back) / 2;
    o[0] = mid + (lead + (back - lead) * c - mid) * (0.04 + 0.96 * end);
    o[1] = -Math.sin(a) * thick * end * (1.25 - c) * 1.15;
    // (Its root goes well into the body, so that no end of it shows.)
    o[2] = (t * LEN - 0.055 * Math.pow(1 - t, 8)) * side;
  };
  yield* grid(r(120), r(28), fin(1), 1, 1, [0.002, 0.672, 0.496, 0.326]);
  yield* grid(r(120), r(28), fin(-1), 2, -1, [0.002, 0.672, 0.496, 0.326]);

  // The flukes, level: a swept front edge, a notch, an S behind, teeth on it.
  const fluke: Sheet = (u, v, o) => {
    const s = u * 2 - 1;
    const a = Math.abs(s);
    const lead = 0.928 + 0.128 * Math.pow(a, 1.32) - 0.012 * ss(0.2, 0, a);
    const teeth = 0.0008 * Math.sin(a * 37 + 2 * Math.sin(a * 9)) * ss(0.08, 0.2, a) * ss(0.95, 0.7, a);
    const back = Math.max(lead + 0.0005, 0.985 + 0.034 * ss(0, 0.16, a) + 0.004 * Math.sin(a * 5) + 0.046 * a * a + teeth - 0.002 * ss(0.8, 1, a));
    const q = v * Math.PI * 2;
    const c = 0.5 - 0.5 * Math.cos(q);
    const thick = 0.0125 * Math.pow(1 - a, 0.8) + 0.0012;
    o[0] = lead + (back - lead) * c;
    o[1] = 0.006 + Math.sin(q) * thick * (1.2 - c) * (a > 0.995 ? 0 : 1) + 0.01 * a * a;
    o[2] = 0.158 * s * (1 - 0.06 * a * a * (1 - c));
  };
  yield* grid(r(110), r(28), fluke, 3, 1, [0.502, 0.672, 0.496, 0.326]);

  return { position: pos, normal: nor, tang: tan, uv, part, index: idx };
}
/** At once. */
export function shape(lite: boolean): Shape {
  const steps = shaping(lite);
  for (;;) {
    const s = steps.next();
    if (s.done) return s.value;
  }
}
