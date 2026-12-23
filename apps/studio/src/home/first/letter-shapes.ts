// @ts-nocheck From our website's first screen (lib/film/letter-shapes.ts, checked and tested there with three's types, which OVS does not carry).
// The letters of the name, as shapes to be cut deep: cap height 1. (The whole alphabet, flat: glyphs.ts.)
import * as THREE from 'three';

const S = 0.185; // stroke
const poly = (...pts: [number, number][]) => {
  const s = new THREE.Shape();
  pts.forEach(([x, y], i) => (i ? s.lineTo(x, y) : s.moveTo(x, y)));
  return s;
};
const round = <T extends THREE.Path>(o: T, x: number, y: number, w: number, h: number, r: number): T => {
  o.moveTo(x + r, y);
  o.lineTo(x + w - r, y); o.absarc(x + w - r, y + r, r, -Math.PI / 2, 0, false);
  o.lineTo(x + w, y + h - r); o.absarc(x + w - r, y + h - r, r, 0, Math.PI / 2, false);
  o.lineTo(x + r, y + h); o.absarc(x + r, y + h - r, r, Math.PI / 2, Math.PI, false);
  o.lineTo(x, y + r); o.absarc(x + r, y + r, r, Math.PI, Math.PI * 1.5, false);
  return o;
};
export const GLYPH: Record<string, [number, () => THREE.Shape]> = {
  O: [0.55, () => { const s = round(new THREE.Shape(), 0, 0, 0.55, 1, 0.2); s.holes.push(round(new THREE.Path(), S, S * 0.86, 0.55 - 2 * S, 1 - 1.72 * S, 0.075)); return s; }],
  P: [0.53, () => {
    const s = new THREE.Shape(); const [w, b] = [0.53, 0.4];
    s.moveTo(0, 0); s.lineTo(S, 0); s.lineTo(S, b - 0.02); s.lineTo(w - 0.19, b - 0.02); s.absarc(w - 0.19, b + 0.17, 0.19, -Math.PI / 2, 0, false);
    s.lineTo(w, 0.81); s.absarc(w - 0.19, 0.81, 0.19, 0, Math.PI / 2, false); s.lineTo(0, 1); s.lineTo(0, 0);
    s.holes.push(round(new THREE.Path(), S, b + 0.135, w - 2 * S, 1 - b - 0.135 - S * 0.84, 0.06)); return s;
  }],
  E: [0.43, () => { const [w, t] = [0.43, 0.158]; return poly([0, 0], [w, 0], [w, t], [S, t], [S, 0.425], [w - 0.03, 0.425], [w - 0.03, 0.575], [S, 0.575], [S, 1 - t], [w, 1 - t], [w, 1], [0, 1]); }],
  F: [0.42, () => { const [w, t] = [0.42, 0.158]; return poly([0, 0], [S, 0], [S, 0.405], [w - 0.03, 0.405], [w - 0.03, 0.56], [S, 0.56], [S, 1 - t], [w, 1 - t], [w, 1], [0, 1]); }],
  N: [0.57, () => { const w = 0.57; return poly([0, 0], [0.165, 0], [0.165, 0.56], [w - 0.18, 0], [w, 0], [w, 1], [w - 0.165, 1], [w - 0.165, 0.44], [0.18, 1], [0, 1]); }],
  V: [0.6, () => { const w = 0.6; return poly([w / 2 - 0.11, 0], [w / 2 + 0.11, 0], [w, 1], [w - 0.19, 1], [w / 2, 0.27], [0.19, 1], [0, 1]); }],
  X: [0.6, () => { const w = 0.6; return poly([0, 0], [0.195, 0], [w / 2, 0.33], [w - 0.195, 0], [w, 0], [w / 2 + 0.105, 0.51], [w - 0.01, 1], [w - 0.2, 1], [w / 2, 0.69], [0.2, 1], [0.01, 1], [w / 2 - 0.105, 0.51]); }],
};
/** A line of even weight drawn along points, as a shape. */
const stroke = (pts: THREE.Vector2[], w: number) => {
  const side = (k: number) => pts.map((p, i): [number, number] => {
    const a = pts[Math.max(0, i - 1)], b = pts[Math.min(pts.length - 1, i + 1)], l = Math.hypot(b.x - a.x, b.y - a.y);
    return [p.x - ((b.y - a.y) / l) * w * k, p.y + ((b.x - a.x) / l) * w * k];
  });
  return poly(...side(0.5), ...side(-0.5).reverse());
};
Object.assign(GLYPH, {
  S: [0.54, () => {
    const [w, t, r] = [0.54, 0.176, 0.125], [l, e, b, u] = [t / 2, w - t / 2, t / 2, 1 - t / 2];
    const p = new THREE.Path();
    p.moveTo(e, 0.685); p.lineTo(e, u - r); p.absarc(e - r, u - r, r, 0, Math.PI / 2, false); p.lineTo(l + r, u); p.absarc(l + r, u - r, r, Math.PI / 2, Math.PI, false);
    p.lineTo(l, 0.72); p.bezierCurveTo(l, 0.52, e, 0.5, e, 0.29);
    p.lineTo(e, b + r); p.absarc(e - r, b + r, r, 0, -Math.PI / 2, true); p.lineTo(l + r, b); p.absarc(l + r, b + r, r, -Math.PI / 2, -Math.PI, true); p.lineTo(l, 0.315);
    const pts = p.getPoints(24).filter((q, i, a) => !i || q.distanceTo(a[i - 1]) > 1e-4);
    return stroke(pts, t);
  }],
  T: [0.48, () => { const [w, t] = [0.48, 0.158]; return poly([w / 2 - S / 2, 0], [w / 2 + S / 2, 0], [w / 2 + S / 2, 1 - t], [w, 1 - t], [w, 1], [0, 1], [0, 1 - t], [w / 2 - S / 2, 1 - t]); }],
  U: [0.55, () => {
    const s = new THREE.Shape(), w = 0.55, r = 0.2, q = 0.075, f = S * 0.86;
    s.moveTo(0, 1); s.lineTo(0, r); s.absarc(r, r, r, Math.PI, Math.PI * 1.5, false); s.lineTo(w - r, 0); s.absarc(w - r, r, r, -Math.PI / 2, 0, false); s.lineTo(w, 1); s.lineTo(w - S, 1);
    s.lineTo(w - S, f + q); s.absarc(w - S - q, f + q, q, 0, -Math.PI / 2, true); s.lineTo(S + q, f); s.absarc(S + q, f + q, q, -Math.PI / 2, -Math.PI, true); s.lineTo(S, 1); s.lineTo(0, 1);
    return s;
  }],
  D: [0.55, () => {
    const s = new THREE.Shape(), w = 0.55, r = 0.2, f = S * 0.86, q = 0.075;
    s.moveTo(0, 0); s.lineTo(w - r, 0); s.absarc(w - r, r, r, -Math.PI / 2, 0, false); s.lineTo(w, 1 - r); s.absarc(w - r, 1 - r, r, 0, Math.PI / 2, false); s.lineTo(0, 1); s.lineTo(0, 0);
    const h = new THREE.Path(); h.moveTo(S, f); h.lineTo(w - S - q, f); h.absarc(w - S - q, f + q, q, -Math.PI / 2, 0, false); h.lineTo(w - S, 1 - f - q); h.absarc(w - S - q, 1 - f - q, q, 0, Math.PI / 2, false); h.lineTo(S, 1 - f); h.lineTo(S, f);
    s.holes.push(h); return s;
  }],
  I: [S, () => poly([0, 0], [S, 0], [S, 1], [0, 1])],
});

export const GAP = 0.052;
export const SPACE = 0.2;
