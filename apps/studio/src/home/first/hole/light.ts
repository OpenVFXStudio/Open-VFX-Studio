// @ts-nocheck From our website's first screen (lib/film/hole/light.ts, checked and tested there with three's types, which OVS does not carry).
// How light goes round a mass that does not turn: Schwarzschild's, in units of its horizon. Binet's equation,
// u'' + u = 3/2 u^2 (u = 1 / distance), is solved once for every way past it and kept as a picture: across it, how wide of
// the mark a ray was aimed; up it, how far round it has gone. A pixel then needs one look to know where its ray crosses the
// disc, and one to know how far it was bent. (The idea of tables: E. Bruneton, arXiv 2010.08735.) Pure sums, no three.js.

/** Aimed closer than this, light does not come back: the shadow's edge. */
export const CRIT = (3 * Math.sqrt(3)) / 2;
/** The widest way that is in the table; how far round a ray is followed; the table's height. */
export const FAR = 18;
export const TURN = 3 * Math.PI;
export const ROWS = 192;

/** The way past it that a column stands for: the closer to the critical one, the closer together. */
export function aimed(i: number, cols: number) {
  const x = ((i + 0.5) / cols) * 2;
  return Math.max(1e-3, x < 1 ? CRIT * (1 - (1 - x) ** 2) : CRIT + (FAR - CRIT) * (x - 1) ** 2);
}

/** One ray: 1 / its distance at each of `rows` steps round, and how far it is bent in all (9: it never comes back). */
export function ray(b: number, rows = ROWS): { u: number[]; bent: number } {
  const sub = 3;
  const h = TURN / (rows - 1) / sub;
  const f = (q: number) => 1.5 * q * q - q;
  let [u, v, phi, bent] = [0, 1 / b, 0, 0];
  const col: number[] = [];
  for (let j = 0; j < rows; j++) {
    col.push(u);
    for (let s = 0; s < sub; s++) {
      if (bent || u > 1.4) break;
      const k1 = f(u);
      const k2 = f(u + (h / 2) * v);
      const k3 = f(u + (h / 2) * v + ((h * h) / 4) * k1);
      const k4 = f(u + h * v + ((h * h) / 2) * k2);
      const un = u + h * v + ((h * h) / 6) * (k1 + k2 + k3);
      v += (h / 6) * (k1 + 2 * k2 + 2 * k3 + k4);
      phi += h;
      if (un <= 0) bent = phi - (h * -un) / (u - un || 1) - Math.PI;
      u = un;
    }
    if (bent) u = Math.max(-1, u - 0.05);
  }
  return { u: col, bent: bent || 9 };
}

/** The table: two numbers to each point, 1 / distance and the bend. A generator: some columns to each turn. */
export function* table(cols: number, rows = ROWS): Generator<void, Float32Array> {
  const data = new Float32Array(cols * rows * 2);
  for (let i = 0; i < cols; i++) {
    const { u, bent } = ray(aimed(i, cols), rows);
    for (let j = 0; j < rows; j++) data.set([Math.min(1.5, u[j]), bent], (j * cols + i) * 2);
    if (i % 64 === 63) yield;
  }
  return data;
}
