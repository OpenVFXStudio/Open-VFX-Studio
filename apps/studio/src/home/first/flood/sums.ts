// @ts-nocheck From our website's first screen (lib/film/flood/sums.ts, checked and tested there with three's types, which OVS does not carry).
// The few sums that all parts of the flood share.

export type Vec = [number, number, number];

export const clamp = (x: number, a: number, b: number) => (x < a ? a : x > b ? b : x);
export const lerp = (a: number, b: number, t: number) => a + (b - a) * t;
/** 0 until a, 1 from b on, and soft between them (b may be the smaller). */
export const ss = (a: number, b: number, x: number) => {
  const t = clamp((x - a) / (b - a), 0, 1);
  return t * t * (3 - 2 * t);
};
/** Where chance is asked: 0 to 1. A test brings its own, so that it can be told what comes. */
export type Chance = () => number;
/** Of a chance, a number between `b` and `a`. */
export const between = (c: Chance) => (a = 1, b = 0) => b + c() * (a - b);
/** Soft from key to key: [when, what]. */
export function keyed(list: readonly (readonly [number, number])[], t: number) {
  if (t <= list[0][0]) return list[0][1];
  for (let i = 1; i < list.length; i++) if (t < list[i][0]) return list[i - 1][1] + (list[i][1] - list[i - 1][1]) * ss(list[i - 1][0], list[i][0], t);
  return list[list.length - 1][1];
}
