/**
 * Our own block capitals: heavy, condensed, straight-sided. Drawn here, as numbers; no font file.
 *
 * Cap height is 1, the baseline is y = 0, y goes up. A glyph is a list of parts, each one closed outline with its
 * holes, curves already flattened: ready for an SVG path (`wordPath`, home/Still.tsx) or for solid letters (home/stage).
 * Outlines run anticlockwise, holes clockwise. Parts of a glyph may lie over each other.
 */

export type Pt = [x: number, y: number];
export type Part = { outer: Pt[]; holes: Pt[][] };
export type Glyph = { width: number; parts: Part[] };
export type Placed = { char: string; x: number; glyph: Glyph };

/** After every letter, and for a space on top of that. */
export const GAP = 0.052;
export const SPACE = 0.2;

// ---------------------------------------------------------------- the family's measures
const S = 0.185; // an upright
const T = 0.158; // a bar with a square end
const F = S * 0.86; // a round letter's top and bottom
const R = 0.2; // a round letter's corner, outside
const Q = 0.075; // and inside

// ---------------------------------------------------------------- the tools
const TAU = Math.PI * 2;

/** Points along a circle, both ends included. Even steps: `outline` finds the circle again from them. */
function arc(cx: number, cy: number, r: number, from: number, to: number): Pt[] {
  const n = Math.max(4, Math.ceil((Math.abs(to - from) / (Math.PI / 2)) * (r < 0.12 ? 12 : 20)));
  return Array.from({ length: n + 1 }, (_, i) => {
    const a = from + ((to - from) * i) / n;
    return [cx + r * Math.cos(a), cy + r * Math.sin(a)];
  });
}

/** A polygon whose corners can be round: [x, y] is sharp, [x, y, r] is turned with radius r. */
type Corner = readonly [x: number, y: number, r?: number];
function shape(...corners: Corner[]): Pt[] {
  return corners.flatMap(([x, y, r = 0], i): Pt[] => {
    if (!r) return [[x, y]];
    const [ax, ay] = corners[(i + corners.length - 1) % corners.length]!;
    const [bx, by] = corners[(i + 1) % corners.length]!;
    const la = Math.hypot(x - ax, y - ay);
    const lb = Math.hypot(bx - x, by - y);
    const [ux, uy, vx, vy] = [(x - ax) / la, (y - ay) / la, (bx - x) / lb, (by - y) / lb];
    const turn = Math.atan2(ux * vy - uy * vx, ux * vx + uy * vy);
    const side = Math.sign(turn);
    const back = r * Math.tan(Math.abs(turn) / 2);
    const [cx, cy] = [x - ux * back - uy * r * side, y - uy * back + ux * r * side];
    const from = Math.atan2(-ux * side, uy * side);
    return arc(cx, cy, r, from, from + turn);
  });
}

const box = (x: number, y: number, w: number, h: number, r = 0): Pt[] =>
  shape([x, y, r], [x + w, y, r], [x + w, y + h, r], [x, y + h, r]);

/** The right side of a waist, going up: a bowl that ends at `top` (right edge x1), then one that starts at `foot`. */
function waist(x1: number, top: number, x2: number, foot: number, r: number): Pt[] {
  const [ax, ay, bx, by] = [x1 - r, top - r, x2 - r, foot + r];
  const half = Math.hypot(bx - ax, by - ay) / 2;
  const out = Math.sqrt(r * r - half * half) / (half * 2);
  const [px, py] = [(ax + bx) / 2 + (by - ay) * out, (ay + by) / 2 - (bx - ax) * out];
  return [
    ...arc(ax, ay, r, 0, Math.atan2(py - ay, px - ax)),
    ...arc(bx, by, r, Math.atan2(py - by, px - bx), 0).slice(1),
  ];
}

/** A pen's way: each point with the direction the pen moves in. */
type Step = [x: number, y: number, dx: number, dy: number];
const go = (...pts: Pt[]): Step[] => {
  const [a, b] = [pts[0]!, pts[pts.length - 1]!];
  const l = Math.hypot(b[0]! - a[0]!, b[1]! - a[1]!);
  return pts.map(([x, y]) => [x, y, (b[0]! - a[0]!) / l, (b[1]! - a[1]!) / l]);
};
const turn = (cx: number, cy: number, r: number, from: number, to: number): Step[] => {
  const k = Math.sign(to - from) / r;
  return arc(cx, cy, r, from, to).map(([x, y]) => [x, y, -(y - cy) * k, (x - cx) * k]);
};
const sweep = (a: Pt, b: Pt, c: Pt, d: Pt, n = 28): Step[] =>
  Array.from({ length: n + 1 }, (_, i) => {
    const t = i / n;
    const u = 1 - t;
    const at = (k: 0 | 1) => u * u * u * a[k] + 3 * u * u * t * b[k] + 3 * u * t * t * c[k] + t * t * t * d[k];
    const to = (k: 0 | 1) => u * u * (b[k] - a[k]) + 2 * u * t * (c[k] - b[k]) + t * t * (d[k] - c[k]);
    const l = Math.hypot(to(0), to(1));
    return [at(0), at(1), to(0) / l, to(1) / l];
  });
/** A line of even weight drawn along the pen's way. */
function stroke(way: Step[], w: number): Pt[] {
  const steps = way.filter(([x, y], i) => !i || Math.hypot(x - way[i - 1]![0], y - way[i - 1]![1]) > 1e-6);
  const side = (k: number) => steps.map(([x, y, dx, dy]): Pt => [x + dy * k, y - dx * k]);
  return [...side(w / 2), ...side(-w / 2).reverse()];
}

const area = (p: Pt[]) => p.reduce((s, [x, y], i) => s + x * p[(i + 1) % p.length]![1] - p[(i + 1) % p.length]![0] * y, 0) / 2;
const wound = (p: Pt[], way: 1 | -1): Pt[] => {
  const clean = p.filter(([x, y], i) => {
    const [a, b] = p[(i + p.length - 1) % p.length]!;
    return Math.hypot(x - a, y - b) > 1e-6;
  });
  return Math.sign(area(clean)) === way ? clean : clean.reverse();
};
const part = (outer: Pt[], ...holes: Pt[][]): Part => ({ outer: wound(outer, 1), holes: holes.map((h) => wound(h, -1)) });
const flip = (p: Pt[], w: number): Pt[] => p.map(([x, y]) => [w - x, 1 - y]);

// ---------------------------------------------------------------- the letters
const g: Record<string, Glyph> = {};
const draw = (char: string, width: number, ...parts: Part[]) => {
  g[char] = { width, parts };
};
const line = (...pts: Pt[]) => part(pts);

{
  const w = 0.6;
  draw('A', w, part(
    [[0, 0], [0.187, 0], [0.213, 0.17], [w - 0.213, 0.17], [w - 0.187, 0], [w, 0], [w / 2 + 0.115, 1], [w / 2 - 0.115, 1]],
    [[0.236, 0.315], [w - 0.236, 0.315], [w / 2, 0.76]],
  ));
}
{
  const w = 0.55;
  draw('B', w, part(
    shape([0, 0], [w, 0, 0.19], ...waist(w, 0.545, w - 0.014, 0.475, 0.17), [w - 0.014, 1, 0.19], [0, 1]),
    box(S, F, w - 2 * S, 0.445 - F, 0.06),
    box(S, 0.575, w - 2 * S - 0.014, 1 - F - 0.575, 0.06),
  ));
}
{
  const w = 0.54;
  draw('C', w, part(shape(
    [0, 0, R], [w, 0, R], [w, 0.365], [w - S, 0.365], [w - S, F, Q], [S, F, Q],
    [S, 1 - F, Q], [w - S, 1 - F, Q], [w - S, 0.635], [w, 0.635], [w, 1, R], [0, 1, R],
  )));
}
{
  const w = 0.55;
  draw('D', w, part(shape([0, 0], [w, 0, R], [w, 1, R], [0, 1]), shape([S, F], [w - S, F, Q], [w - S, 1 - F, Q], [S, 1 - F])));
}
{
  const w = 0.43;
  draw('E', w, line([0, 0], [w, 0], [w, T], [S, T], [S, 0.425], [w - 0.03, 0.425], [w - 0.03, 0.575], [S, 0.575], [S, 1 - T], [w, 1 - T], [w, 1], [0, 1]));
}
{
  const w = 0.42;
  draw('F', w, line([0, 0], [S, 0], [S, 0.405], [w - 0.03, 0.405], [w - 0.03, 0.56], [S, 0.56], [S, 1 - T], [w, 1 - T], [w, 1], [0, 1]));
}
{
  const w = 0.55;
  draw('G', w, part(shape(
    [0, 0, R], [w, 0, R], [w, 0.545], [0.285, 0.545], [0.285, 0.4], [w - S, 0.4], [w - S, F, Q], [S, F, Q],
    [S, 1 - F, Q], [w - S, 1 - F, Q], [w - S, 0.675], [w, 0.675], [w, 1, R], [0, 1, R],
  )));
}
{
  const w = 0.56;
  draw('H', w, line([0, 0], [S, 0], [S, 0.42], [w - S, 0.42], [w - S, 0], [w, 0], [w, 1], [w - S, 1], [w - S, 0.578], [S, 0.578], [S, 1], [0, 1]));
}
draw('I', S, line([0, 0], [S, 0], [S, 1], [0, 1]));
{
  const w = 0.475;
  draw('J', w, part(shape(
    [0, 0, 0.19], [w, 0, R], [w, 1], [w - S, 1], [w - S, F, 0.055], [0.18, F, 0.055], [0.18, 0.315], [0, 0.315],
  )));
}
{
  const w = 0.59;
  draw('K', w, line(
    [0, 0], [S, 0], [S, 0.173], [0.256, 0.32], [0.392, 0], [w, 0], [0.365, 0.535], [w - 0.01, 1], [0.378, 1], [S, 0.575], [S, 1], [0, 1],
  ));
}
draw('L', 0.41, line([0, 0], [0.41, 0], [0.41, T], [S, T], [S, 1], [0, 1]));
{
  const w = 0.74;
  const m = w / 2;
  draw('M', w, line(
    [0, 0], [0.163, 0], [0.163, 0.6], [m - 0.07, 0], [m + 0.07, 0], [w - 0.163, 0.6], [w - 0.163, 0], [w, 0],
    [w, 1], [w - 0.19, 1], [m, 0.4], [0.19, 1], [0, 1],
  ));
}
{
  const w = 0.57;
  draw('N', w, line([0, 0], [0.165, 0], [0.165, 0.56], [w - 0.18, 0], [w, 0], [w, 1], [w - 0.165, 1], [w - 0.165, 0.44], [0.18, 1], [0, 1]));
}
const O = part(box(0, 0, 0.55, 1, R), box(S, F, 0.55 - 2 * S, 1 - 2 * F, Q));
draw('O', 0.55, O);
{
  const w = 0.53;
  draw('P', w, part(
    shape([0, 0], [S, 0], [S, 0.38], [w, 0.38, 0.19], [w, 1, 0.19], [0, 1]),
    box(S, 0.535, w - 2 * S, 1 - 0.535 - S * 0.84, 0.06),
  ));
}
draw('Q', 0.55, O, line([0.275, 0.275], [0.44, 0.275], [0.562, -0.08], [0.397, -0.08]));
{
  const w = 0.55;
  const k = w - 0.012;
  draw('R', w, part(
    shape(
      [0, 0], [S, 0], [S, 0.385], [w - S, 0.385, 0.06], [w - S, 0], [w, 0],
      ...waist(w, 0.53, k, 0.455, 0.17), [k, 1, 0.19], [0, 1],
    ),
    box(S, 0.535, k - 2 * S, 1 - 0.535 - S * 0.84, 0.06),
  ));
}
{
  const [w, t, r] = [0.54, 0.176, 0.125];
  const [l, e, b, u] = [t / 2, w - t / 2, t / 2, 1 - t / 2];
  const body = stroke([
    ...go([e, 0.685], [e, u - r]),
    ...turn(e - r, u - r, r, 0, TAU / 4),
    ...turn(l + r, u - r, r, TAU / 4, TAU / 2),
    ...go([l, u - r], [l, 0.72]),
    ...sweep([l, 0.72], [l, 0.52], [e, 0.5], [e, 0.29]),
    ...go([e, 0.29], [e, b + r]),
    ...turn(e - r, b + r, r, 0, -TAU / 4),
    ...turn(l + r, b + r, r, -TAU / 4, -TAU / 2),
    ...go([l, b + r], [l, 0.315]),
  ], t);
  draw('S', w, part(body));

  // The dollar: the same S, with the bar showing above and below it; still one outline.
  const [half, out, round] = [0.076, 0.1, r + t / 2];
  const foot = 1 - round + Math.sqrt(round ** 2 - (half - (w / 2 - round)) ** 2); // where the bar meets the S's back
  const bar: Pt[] = [[w / 2 + half, foot], [w / 2 + half, 1 + out], [w / 2 - half, 1 + out], [w / 2 - half, foot]];
  const outer = wound(body, 1);
  const under = (p: Pt) => Math.abs(p[0] - w / 2) < half && Math.abs(p[1] - 0.5) > 0.45;
  const withBar = outer.flatMap((p, i): Pt[] => {
    if (!under(p)) return [p];
    if (under(outer[(i + outer.length - 1) % outer.length]!)) return [];
    return p[1] > 0.5 ? bar : flip(bar, w);
  });
  draw('$', w, part(withBar));
}
{
  const w = 0.48;
  const [a, b] = [w / 2 - S / 2, w / 2 + S / 2];
  draw('T', w, line([a, 0], [b, 0], [b, 1 - T], [w, 1 - T], [w, 1], [0, 1], [0, 1 - T], [a, 1 - T]));
}
{
  const w = 0.55;
  draw('U', w, part(shape([0, 0, R], [w, 0, R], [w, 1], [w - S, 1], [w - S, F, Q], [S, F, Q], [S, 1], [0, 1])));
}
{
  const w = 0.6;
  draw('V', w, line([w / 2 - 0.11, 0], [w / 2 + 0.11, 0], [w, 1], [w - 0.19, 1], [w / 2, 0.27], [0.19, 1], [0, 1]));
}
{
  const w = 0.88;
  const m = w / 2;
  draw('W', w, line(
    [0.135, 0], [0.335, 0], [m, 0.62], [w - 0.335, 0], [w - 0.135, 0], [w, 1], [w - 0.183, 1], [w - 0.248, 0.34],
    [m + 0.085, 1], [m - 0.085, 1], [0.248, 0.34], [0.183, 1], [0, 1],
  ));
}
{
  const w = 0.6;
  draw('X', w, line(
    [0, 0], [0.195, 0], [w / 2, 0.33], [w - 0.195, 0], [w, 0], [w / 2 + 0.105, 0.51], [w - 0.01, 1], [w - 0.2, 1],
    [w / 2, 0.69], [0.2, 1], [0.01, 1], [w / 2 - 0.105, 0.51],
  ));
}
{
  const w = 0.6;
  const [a, b] = [w / 2 - S / 2, w / 2 + S / 2];
  draw('Y', w, line([a, 0], [b, 0], [b, 0.37], [w, 1], [w - 0.197, 1], [w / 2, 0.635], [0.197, 1], [0, 1], [a, 0.37]));
}
{
  const w = 0.47;
  draw('Z', w, line([0, 0], [w, 0], [w, T], [0.208, T], [w, 0.855], [w, 1], [0.012, 1], [0.012, 1 - T], [0.262, 1 - T], [0, 0.145]));
}

// ---------------------------------------------------------------- the figures
{
  const w = 0.54;
  draw('0', w, part(box(0, 0, w, 1, R), box(S, F, w - 2 * S, 1 - 2 * F, Q)));
}
{
  const w = 0.335;
  draw('1', w, line([w - S, 0], [w, 0], [w, 1], [w - 0.155, 1], [0, 0.845], [0, 0.685], [w - S, 0.77]));
}
{
  const [w, t, r] = [0.53, 0.178, 0.125];
  const [l, e, u] = [t / 2, w - t / 2, 1 - t / 2];
  draw('2', w,
    part(stroke([
      ...go([l, 0.675], [l, u - r]),
      ...turn(l + r, u - r, r, TAU / 2, TAU / 4),
      ...turn(e - r, u - r, r, TAU / 4, 0),
      ...go([e, u - r], [e, 0.7]),
      ...sweep([e, 0.7], [e, 0.46], [l, 0.42], [l, 0.15]),
      ...go([l, 0.15], [l, 0]),
    ], t)),
    line([0, 0], [w, 0], [w, T], [0, T]),
  );
}
{
  const w = 0.54;
  const k = w - 0.012;
  draw('3', w, part(shape(
    [0, 0, R], [w, 0, R], ...waist(w, 0.55, k, 0.47, 0.17), [k, 1, R], [0.012, 1, R], [0.012, 0.69], [S, 0.69],
    [S, 1 - F, Q], [k - S, 1 - F, Q], [k - S, 0.58, 0.06], [0.215, 0.58], [0.215, 0.435], [w - S, 0.435, 0.06], [w - S, F, Q],
    [S, F, Q], [S, 0.315], [0, 0.315],
  )));
}
{
  const [w, a, b] = [0.565, 0.29, 0.475];
  draw('4', w, part(
    [[a, 0], [b, 0], [b, 0.185], [w, 0.185], [w, 0.335], [b, 0.335], [b, 1], [0.245, 1], [0, 0.355], [0, 0.185], [a, 0.185]],
    [[0.17, 0.335], [a, 0.335], [a, 0.68]],
  ));
}
{
  const w = 0.54;
  draw('5', w, part(shape(
    [0, 0, R], [w, 0, R], [w, 0.655, 0.18], [0.193, 0.655], [0.193, 1 - T], [w - 0.03, 1 - T], [w - 0.03, 1], [0.012, 1],
    [0.012, 0.425], [S, 0.425], [S, 0.5, 0.05], [w - S, 0.5, 0.06], [w - S, F, Q], [S, F, Q], [S, 0.315], [0, 0.315],
  )));
}
{
  const w = 0.54;
  const outer = shape(
    [0, 0, R], [w, 0, R], [w, 0.595, 0.18], [S, 0.595], [S, 1 - F, Q], [w - S, 1 - F, Q], [w - S, 0.71], [w, 0.71], [w, 1, R], [0, 1, R],
  );
  const hole = box(S, F, w - 2 * S, 0.44 - F, 0.07);
  draw('6', w, part(outer, hole));
  draw('9', w, part(flip(outer, w), flip(hole, w)));
}
draw('7', 0.47, line([0.075, 0], [0.272, 0], [0.47, 0.84], [0.47, 1], [0, 1], [0, 1 - T], [0.272, 1 - T]));
{
  const [w, d] = [0.55, 0.014];
  const right = waist(w, 0.55, w - d, 0.475, 0.17);
  const left = right.map(([x, y]): Pt => [w - x, y]).reverse();
  draw('8', w, part(
    shape([0, 0, R], [w, 0, R], ...right, [w - d, 1, R], [d, 1, R], ...left),
    box(S, F, w - 2 * S, 0.445 - F, 0.07),
    box(S, 0.58, w - 2 * S, 1 - F - 0.58, 0.07),
  ));
}

// ---------------------------------------------------------------- the signs
draw('-', 0.27, line([0, 0.422], [0.27, 0.422], [0.27, 0.578], [0, 0.578]));
draw('.', S, line([0, 0], [S, 0], [S, S], [0, S]));
draw(',', S, line([0, 0], [0.075, 0], [0.03, -0.145], [0.125, -0.145], [S, 0.02], [S, S], [0, S]));
draw("'", 0.17, line([0.035, 0.67], [0.135, 0.67], [0.17, 1], [0, 1]));
draw(':', S, line([0, 0.1], [S, 0.1], [S, 0.1 + S], [0, 0.1 + S]), line([0, 0.62], [S, 0.62], [S, 0.62 + S], [0, 0.62 + S]));
draw('!', 0.2, line([0.03, 0.285], [0.17, 0.285], [0.2, 1], [0, 1]), line([0.0075, 0], [0.1925, 0], [0.1925, S], [0.0075, S]));
{
  const [w, t, r] = [0.52, 0.178, 0.125];
  const [l, e, u, m] = [t / 2, w - t / 2, 1 - t / 2, 0.255];
  draw('?', w,
    part(stroke([
      ...go([l, 0.675], [l, u - r]),
      ...turn(l + r, u - r, r, TAU / 2, TAU / 4),
      ...turn(e - r, u - r, r, TAU / 4, 0),
      ...go([e, u - r], [e, 0.705]),
      ...sweep([e, 0.705], [e, 0.51], [m, 0.54], [m, 0.345]),
      ...go([m, 0.345], [m, 0.285]),
    ], t)),
    line([m - t / 2, 0], [m + t / 2, 0], [m + t / 2, S], [m - t / 2, S]),
  );
}
{
  const w = 0.7;
  draw('&', w,
    part(box(0.07, 0.5, 0.42, 0.5, 0.18), box(0.232, 0.64, 0.096, 0.222, 0.045)),
    line([0.085, 0.64], [0.29, 0.64], [w, 0], [0.475, 0]),
    part(shape(
      [0, 0, 0.19], [0.5, 0], [0.655, 0.22, 0.1], [0.655, 0.45], [0.49, 0.45], [0.49, 0.29, 0.06], [0.4, 0.15],
      [0.175, 0.15, 0.06], [0.175, 0.5], [0.3, 0.56], [0.12, 0.6], [0, 0.47, 0.12],
    )),
  );
}
{
  const [w, a] = [0.46, 0.077];
  const [c, y] = [w / 2, 0.5];
  draw('+', w, line(
    [c - a, y - c], [c + a, y - c], [c + a, y - a], [w, y - a], [w, y + a], [c + a, y + a],
    [c + a, y + c], [c - a, y + c], [c - a, y + a], [0, y + a], [0, y - a], [c - a, y - a],
  ));
}
draw('/', 0.46, line([0, 0], [0.18, 0], [0.46, 1], [0.28, 1]));
{
  const [w, a, h, t] = [0.93, 0.37, 0.49, 0.13];
  const ring = (x: number, y: number) => part(box(x, y, a, h, 0.14), box(x + t, y + t * 0.94, a - 2 * t, h - 1.88 * t, 0.05));
  draw('%', w, ring(0, 1 - h), ring(w - a, 0), line([0.225, 0], [0.365, 0], [w - 0.225, 1], [w - 0.365, 1]));
}
draw(' ', SPACE);
for (const [open, close] of ['¿?', '¡!'] as const) {
  const { width, parts } = g[close]!;
  draw(open, width, ...parts.map((p) => part(flip(p.outer, width), ...p.holes.map((h) => flip(h, width)))));
}

// ---------------------------------------------------------------- letters with marks
// The letter is drawn lower and its mark stands in the room above, so no line is higher than its capitals.
const LOW = 0.79;
const MARK = 0.835; // where a mark begins
/** What keeps its height when a letter is drawn lower (its bars and corners); one with slants is only pressed. */
const KEEPS: Record<string, [from: number, to: number][]> = {
  E: [[0, T], [0.425, 0.575], [1 - T, 1]],
  O: [[0, R], [1 - R, 1]],
  U: [[0, R]],
};
function lower(char: string): Part[] {
  const keeps = KEEPS[char] ?? [];
  const kept = keeps.reduce((n, [a, b]) => n + b - a, 0);
  const pressed = (LOW - kept) / (1 - kept);
  const y = (at: number) => at * pressed + keeps.reduce((n, [a, b]) => n + Math.max(0, Math.min(at, b) - a) * (1 - pressed), 0);
  const all = (o: Pt[]) => o.map(([px, py]): Pt => [px, y(py)]);
  return g[char]!.parts.map((p) => part(all(p.outer), ...p.holes.map(all)));
}
const across = (pts: Pt[], c: number): Pt[] => pts.map(([x, y]) => [x + c, y]);
const acute: Pt[] = [[-0.11, MARK], [0.025, MARK], [0.135, 1], [-0.04, 1]];
const dot = (x: number) => box(x - 0.075, MARK, 0.15, 1 - MARK);
/** Each mark round x = 0, and how wide a letter has to be to bear it. */
const MARKS: Record<string, { wide: number; parts: Pt[][]; hole?: Pt[] }> = {
  '\u0301': { wide: 0.29, parts: [acute] },
  '\u0300': { wide: 0.29, parts: [acute.map(([x, y]): Pt => [-x, y])] },
  '\u0302': { wide: 0.4, parts: [[[-0.2, MARK], [-0.062, MARK], [0, 0.9], [0.062, MARK], [0.2, MARK], [0.088, 1], [-0.088, 1]]] },
  '\u0308': { wide: 0.4, parts: [dot(-0.122), dot(0.122)] },
  '\u0303': { wide: 0.42, parts: [stroke(sweep([-0.19, 0.872], [-0.09, 1.04], [0.09, 0.795], [0.19, 0.963]), 0.086)] },
  '\u030a': { wide: 0.24, parts: [box(-0.112, 0.815, 0.224, 0.185, 0.09)], hole: box(-0.044, 0.874, 0.088, 0.067, 0.033) },
};
for (const char of 'ÁÀÂÄÃÅÉÈÊËÍÌÎÏÓÒÔÖÕÚÙÛÜÑÝŸ') {
  const [plain, sign] = [...char.normalize('NFD')] as [string, string];
  const { wide, parts, hole } = MARKS[sign]!;
  const own = g[plain]!.width;
  const width = Math.max(own, wide);
  const aside = (p: Part): Part => part(across(p.outer, (width - own) / 2), ...p.holes.map((h) => across(h, (width - own) / 2)));
  draw(char, width, ...lower(plain).map(aside), ...parts.map((m) => part(across(m, width / 2), ...(hole ? [across(hole, width / 2)] : []))));
}
draw('Ç', g.C!.width, ...g.C!.parts, line([0.195, 0.02], [0.36, 0.02], [0.36, -0.05], [0.29, -0.165], [0.165, -0.165], [0.21, -0.05]));
{
  const over = g.O!.width - S; // the O's right side is the E's upright
  draw('Œ', over + g.E!.width, ...g.O!.parts, ...g.E!.parts.map((p) => part(across(p.outer, over))));
}

export const GLYPHS: Readonly<Record<string, Glyph>> = g;

const pairs = (firsts: string, seconds: Record<string, number>): Record<string, number> =>
  Object.fromEntries([...firsts].flatMap((a) => Object.entries(seconds).map(([b, k]) => [a + b, k])));

/** Pairs that stand too far apart (or too close) with the even gap. The name's own pairs are left as they were drawn. */
export const KERN: Readonly<Record<string, number>> = {
  ...pairs('A', { V: -0.14, W: -0.11, Y: -0.14, T: -0.11, "'": -0.12, O: -0.04, C: -0.04, G: -0.04, Q: -0.04, U: -0.02, '-': -0.04 }),
  ...pairs('VY', { A: -0.14, '.': -0.13, ',': -0.13, J: -0.07 }),
  ...pairs('W', { A: -0.11, '.': -0.09, ',': -0.09, J: -0.05, O: -0.02, C: -0.02, G: -0.02, Q: -0.02, '-': -0.03 }),
  ...pairs('V', { O: -0.035, C: -0.035, G: -0.035, Q: -0.035, S: -0.02, '-': -0.05 }),
  ...pairs('Y', { O: -0.06, C: -0.06, G: -0.06, Q: -0.06, S: -0.045, '-': -0.09 }),
  ...pairs('T', { A: -0.11, O: -0.035, C: -0.035, G: -0.035, Q: -0.035, J: -0.1, '.': -0.12, ',': -0.12, '-': -0.09 }),
  ...pairs('L', { T: -0.1, V: -0.12, W: -0.09, Y: -0.14, "'": -0.14, '-': -0.1 }),
  ...pairs('P', { A: -0.1, J: -0.09, '.': -0.14, ',': -0.14 }),
  ...pairs('F', { A: -0.09, J: -0.07, '.': -0.12, ',': -0.12 }),
  ...pairs('KX', { O: -0.035, C: -0.035, G: -0.035, Q: -0.035, '-': -0.06 }),
  ...pairs('OD', { A: -0.04, V: -0.035, W: -0.02, Y: -0.055, T: -0.03, X: -0.03 }),
  ...pairs('CGS', { A: -0.02, V: -0.02, Y: -0.04 }),
  ...pairs('U', { A: -0.02 }),
  ...pairs('-', { A: -0.04, T: -0.09, V: -0.05, W: -0.03, Y: -0.09, X: -0.06, Z: -0.02 }),
  ...pairs('Z', { '-': -0.03 }),
  ...pairs('0123456789$', { 1: -0.012 }),
  ...pairs('7', { 1: 0, 4: -0.07, '.': -0.12, ',': -0.12 }),
};

// ---------------------------------------------------------------- setting words
/** A pair with a mark in it stands as its plain letters do, but never closer than a mark leaves room for. */
function kern(a: string, b: string): number {
  const [x, y] = [a.normalize('NFD')[0]!, b.normalize('NFD')[0]!];
  const k = KERN[x + y] ?? 0;
  const marked = (c: string, plain: string) => c !== plain && c !== 'Ç';
  return marked(a, x) || marked(b, y) ? Math.max(k, -0.03) : k;
}
const capitals = (text: string) => text.normalize('NFC').toUpperCase().replace(/[‘’]/g, "'");
/** Every letter of a word with its place. Small letters are set as capitals; what we have no drawing for is left out. */
export function layout(text: string): { letters: Placed[]; width: number } {
  const letters: Placed[] = [];
  let x = 0;
  let before = '';
  for (const char of capitals(text)) {
    const glyph = GLYPHS[char];
    if (!glyph) continue;
    if (before && before !== ' ') x += GAP + kern(before, char);
    if (char !== ' ') letters.push({ char, x, glyph });
    x += glyph.width;
    before = char;
  }
  return { letters, width: x };
}

/** A word's width, in cap heights. */
export const measure = (text: string): number => layout(text).width;
/** Whether all of a text can be set in them. */
export const inBlocks = (text: string): boolean => /^[\p{Script=Latin}\p{M}0-9 .,'‘’!?¡¿&-]+$/u.test(text) && [...capitals(text)].every((c) => c in GLYPHS);

const num = (n: number) => {
  const s = String(Math.round(n * 1e4) / 1e4);
  return s === '-0' ? '0' : s.replace(/^(-?)0\./, '$1.');
};

/** One closed outline as SVG, y down. Runs of points that lie on a circle go out as true arcs: small, and round at any size. */
function outline(points: Pt[], dx: number): string {
  const n = points.length;
  const chord = (i: number) => {
    const [a, b] = [points[i % n]!, points[(i + 1) % n]!];
    return Math.hypot(b[0]! - a[0]!, b[1]! - a[1]!);
  };
  const bend = (i: number) => {
    const [a, b, c] = [points[(i + n - 1) % n]!, points[i % n]!, points[(i + 1) % n]!];
    const [ux, uy, vx, vy] = [b[0]! - a[0]!, b[1]! - a[1]!, c[0]! - b[0]!, c[1]! - b[1]!];
    return Math.atan2(ux * vy - uy * vx, ux * vx + uy * vy);
  };
  const at = (p: Pt) => `${num(p[0] + dx)} ${num(1 - p[1])}`;
  let d = `M${at(points[0]!)}`;
  let i = 0;
  while (i < n) {
    const c = chord(i);
    const b = bend(i + 1);
    let j = i + 1;
    if (Math.abs(b) > 1e-4) {
      while (j < n && Math.abs(chord(j) - c) < 1e-7 && Math.abs(bend(j) - b) < 1e-6 && Math.abs(b) * (j + 1 - i) < 3) j++;
    }
    if (j - i >= 4) {
      const r = num(c / 2 / Math.sin(Math.abs(b) / 2));
      d += `A${r} ${r} 0 0 ${b > 0 ? 0 : 1} ${at(points[j % n]!)}`;
      i = j;
    } else {
      i++;
      if (i < n) d += `L${at(points[i]!)}`;
    }
  }
  return `${d}Z`;
}

/** One letter as an SVG path, `x` cap heights to the right. */
export const glyphPath = (glyph: Glyph, x = 0): string =>
  glyph.parts.map((p) => [p.outer, ...p.holes].map((o) => outline(o, x)).join('')).join('');

/**
 * A word as one SVG path, for `viewBox="0 0 {width} 1"`. Fill it with the default rule (nonzero): outlines and holes run
 * opposite ways, so parts that lie over each other stay solid and holes stay open.
 */
export function wordPath(text: string): { d: string; width: number } {
  const { letters, width } = layout(text);
  return { d: letters.map(({ glyph, x }) => glyphPath(glyph, x)).join(''), width };
}
