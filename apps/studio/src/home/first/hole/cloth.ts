// @ts-nocheck From our website's first screen (lib/film/hole/cloth.ts, checked and tested there with three's types, which OVS does not carry).
// The green wall as what it is, a cloth: held by its edges until something behind it pulls, then torn off its edges and
// drawn, in folds, through one small place. Worked out once and kept, so that Undo runs exactly it back. Pure sums, no
// three.js: wall.ts draws it.

/** One step of it, in seconds; every second one is kept. */
const H = 1 / 120;

/** The words nearest to where it is to give first: their middle, and how far round them. */
export interface First {
  x: number;
  y: number;
  w: number;
  h: number;
}
export interface Hung {
  /** Its size, its middle's height, how far back it hangs. */
  w: number;
  h: number;
  y0: number;
  z: number;
  /** Where it is drawn to, and how wide that is. */
  x: number;
  y: number;
  reach: number;
  /** What is to be seen through it: each as some points. */
  parts: [number, number][][];
  first: First | null;
}

export class Cloth {
  readonly nx: number;
  readonly ny: number;
  readonly count: number;
  /** As it is shown. */
  readonly pos: Float32Array;
  readonly nor: Float32Array;
  /** When it has gone from behind each part; null: not yet. */
  clear: (number | null)[] = [];
  /** When all of it had gone; 0: not yet. */
  over = 0;
  private hung!: Hung;
  private t = 0;
  private gone = 0;
  private haul = 1;
  private lx = 1;
  private ly = 1;
  private X: Float32Array;
  private readonly V: Float32Array;
  private readonly O: Float32Array;
  private readonly free: Float32Array;
  private readonly dead: Uint8Array;
  private readonly eager: Float32Array;
  private tape: Float32Array[] = [];

  constructor(private readonly lite: boolean) {
    [this.nx, this.ny] = lite ? [26, 50] : [74, 46];
    const count = (this.count = this.nx * this.ny);
    const arr = () => new Float32Array(count * 3);
    [this.pos, this.nor, this.X, this.V, this.O] = [arr(), arr(), arr(), arr(), arr()];
    [this.free, this.eager, this.dead] = [new Float32Array(count), new Float32Array(count), new Uint8Array(count)];
  }

  /** Its triangles: every second square the other way round, or its folds would all lean one way. */
  faces() {
    const { nx, ny } = this;
    const idx: number[] = [];
    for (let j = 0; j < ny - 1; j++)
      for (let i = 0; i < nx - 1; i++) {
        const a = j * nx + i;
        if ((i + j) & 1) idx.push(a, a + 1, a + nx, a + 1, a + nx + 1, a + nx);
        else idx.push(a, a + 1, a + nx + 1, a, a + nx + 1, a + nx);
      }
    return idx;
  }

  /** Flat again. */
  hang(hung: Hung) {
    this.hung = hung;
    const { w, h, y0, z, x, y, first, parts } = hung;
    const { nx, ny, X, free, dead, eager, V } = this;
    this.clear = parts.map(() => null);
    [this.t, this.over, this.gone] = [0, 0, 0];
    dead.fill(0);
    V.fill(0);
    const rnd = (k: number) => {
      const s = Math.sin(k * 127.1) * 43758.5453;
      return s - Math.floor(s);
    };
    const soft = (k: number) => {
      const i = Math.floor(k);
      const f = k - i;
      return rnd(i) + (rnd(i + 1) - rnd(i)) * f * f * (3 - 2 * f);
    };
    for (let j = 0; j < ny; j++)
      for (let i = 0; i < nx; i++) {
        const a = j * nx + i;
        const o = a * 3;
        X[o] = (i / (nx - 1) - 0.5) * w;
        X[o + 1] = y0 + (j / (ny - 1) - 0.5) * h;
        X[o + 2] = z;
        const edge = i === 0 || j === 0 || i === nx - 1 || j === ny - 1;
        // Its pins give one after another, the foot first (the page's words stand there).
        const along = i === 0 || i === nx - 1 ? (j / ny) * 9 + (i ? 40 : 0) : (i / nx) * 13 + (j ? 80 : 20);
        // (Those far off go first, or the last of it would hang in strips.)
        const off = Math.hypot(X[o] - x, X[o + 1] - y) / (w * 0.8);
        // (Behind the page's words, and from there out to its corner, it gives first of all and is drawn the hardest.)
        const near = first ? Math.exp(-(Math.max(0, (X[o] - first.x) / first.w) ** 2) - Math.max(0, (X[o + 1] - first.y) / first.h) ** 2) : 0;
        eager[a] = near;
        free[a] = edge ? (0.4 - 0.1 * Math.min(1, off)) * (1 - 0.72 * near) + 0.05 * soft(along) : 0;
      }
    // (A wide wall has more of it to drag along.)
    this.haul = 620 * Math.max(1, (w / 9) ** 2);
    [this.lx, this.ly] = [w / (nx - 1), h / (ny - 1)];
    this.tape = [X.slice()];
    this.show(0);
  }

  /** Works out a little more of it, ahead of time. */
  one() {
    if (this.over) return;
    this.step();
    this.t += H;
    if (Math.round(this.t / H) % 2) return;
    this.tape.push(this.X.slice());
    // When it has gone from behind each part of the page's words: when enough of that part's points stand over nothing.
    this.hung.parts.forEach((points, i) => {
      if (this.clear[i] !== null) return;
      if (points.filter(([x, y]) => this.covers(x, y)).length < points.length * 0.85) this.clear[i] = this.t;
    });
    if (this.gone > 0.995 || this.t > 2.4) this.over = this.t;
  }

  /** Whether it stands behind a point: whether that is inside its rim. */
  covers(x: number, y: number) {
    const { X, nx, ny } = this;
    let odd = false;
    const edge = (a: number, b: number) => {
      const [ax, ay, bx, by] = [X[a * 3], X[a * 3 + 1], X[b * 3], X[b * 3 + 1]];
      if (ay > y !== by > y && x < ax + ((y - ay) / (by - ay)) * (bx - ax)) odd = !odd;
    };
    for (let i = 0; i < nx - 1; i++) {
      edge(i, i + 1);
      edge((ny - 1) * nx + i, (ny - 1) * nx + i + 1);
    }
    for (let j = 0; j < ny - 1; j++) {
      edge(j * nx, (j + 1) * nx);
      edge(j * nx + nx - 1, (j + 1) * nx + nx - 1);
    }
    return odd;
  }

  /** How far it is worked out, in seconds. */
  get made() {
    return this.t;
  }

  /** To the moment t (seconds from the first pull): worked out, or read back. Answers whether any of it is there. */
  show(t: number): boolean {
    t = Math.max(0, t);
    while (this.t < t && !this.over) this.one();
    const { tape, pos, nor } = this;
    const last = tape.length - 1;
    const f = Math.min(last, t / (2 * H));
    const i = Math.min(last, Math.floor(f));
    const [a, b, k] = [tape[i], tape[Math.min(last, i + 1)], f - i];
    for (let c = 0; c < pos.length; c++) pos[c] = a[c] + (b[c] - a[c]) * k;
    if (t === 0) for (let c = 0; c < nor.length; c++) nor[c] = c % 3 === 2 ? 1 : 0;
    else this.normals();
    return !(this.over && t > this.over);
  }

  private step() {
    const { X, V, O, free, dead, eager, nx, ny, count, t, hung } = this;
    const [hx, hy, hz] = [hung.x, hung.y, hung.z - 1.6];
    const pull = 24 * Math.min(1, t / 0.5) ** 2 + 95 * Math.max(0, Math.min(1, (t - 0.5) / 0.9)) ** 1.4;
    O.set(X);
    let gone = 0;
    // (Toward the end it takes what is left from further off.)
    const cap = Math.max(hung.reach * 0.42, this.lx * 1.1) * (1 + 3.2 * Math.max(0, t - 0.7));
    for (let a = 0; a < count; a++) {
      if (dead[a]) {
        gone++;
        continue;
      }
      if (t < free[a]) continue;
      const o = a * 3;
      const [dx, dy, dz] = [hx - X[o], hy - X[o + 1], hz - X[o + 2]];
      const d = Math.sqrt(dx * dx + dy * dy) + 0.3;
      const g = (pull * (1 + 3.4 * eager[a]) + this.haul * eager[a] * Math.min(1, t / 0.25)) / (d + 1.2);
      // Drawn in, and round; and a breath of its own, or it would fold like paper.
      const w = 1.7 * Math.sin(X[o] * 1.3 + t * 5 + X[o + 1] * 0.7) * Math.min(1, t * 2);
      V[o] += ((dx / d) * g + (dy / d) * g * 0.62) * H;
      V[o + 1] += ((dy / d) * g - (dx / d) * g * 0.62) * H;
      V[o + 2] += (dz * g * 0.35 * Math.exp(-d * 0.35) + w * 5) * H;
      const k = 1 - 1.3 * H;
      for (let c = 0; c < 3; c++) {
        V[o + c] *= k;
        X[o + c] += V[o + c] * H;
      }
    }
    this.gone = gone / count;
    const tie = (a: number, b: number, rest: number, stiff: number) => {
      const wa = dead[a] || t < free[a] ? 0 : 1;
      const wb = dead[b] || t < free[b] ? 0 : 1;
      if (wa + wb === 0) return;
      const [p, q] = [a * 3, b * 3];
      const dx = X[q] - X[p];
      const dy = X[q + 1] - X[p + 1];
      const dz = X[q + 2] - X[p + 2];
      const l = Math.sqrt(dx * dx + dy * dy + dz * dz) || 1e-6;
      // Pulled it holds, pushed it folds (and the part that goes first, without a struggle).
      const f = (((l - rest) / l) * (l > rest ? stiff : 0.12 * stiff * (1 - 0.95 * Math.max(eager[a], eager[b])))) / (wa + wb);
      X[p] += dx * f * wa;
      X[p + 1] += dy * f * wa;
      X[p + 2] += dz * f * wa;
      X[q] -= dx * f * wb;
      X[q + 1] -= dy * f * wb;
      X[q + 2] -= dz * f * wb;
    };
    const diag = Math.hypot(this.lx, this.ly);
    for (let it = 0; it < (this.lite ? 3 : 4); it++) {
      const back = it & 1;
      for (let q = 0; q < count; q++) {
        const a = back ? count - 1 - q : q;
        const i = a % nx;
        if (i < nx - 1) tie(a, a + 1, this.lx, 0.9);
        if (a < count - nx) tie(a, a + nx, this.ly, 0.9);
        if (i < nx - 1 && a < count - nx) tie(a, a + nx + 1, diag, 0.35);
        if (i > 0 && a < count - nx) tie(a, a + nx - 1, diag, 0.35);
        if (it) continue;
        if (i < nx - 3) tie(a, a + 3, this.lx * 3, 0.35);
        if (a < count - 3 * nx) tie(a, a + 3 * nx, this.ly * 3, 0.35);
      }
    }
    for (let a = 0; a < count; a++) {
      if (dead[a]) continue;
      const o = a * 3;
      for (let c = 0; c < 3; c++) V[o + c] = Math.max(-22, Math.min(22, (X[o + c] - O[o + c]) / H));
      if (Math.hypot(hx - X[o], hy - X[o + 1]) >= cap || t <= 0.3) continue;
      dead[a] = 1;
      X[o] = hx;
      X[o + 1] = hy;
      X[o + 2] = hz;
    }
  }

  private normals() {
    const { pos: X, nor, nx, ny } = this;
    for (let j = 0; j < ny; j++)
      for (let i = 0; i < nx; i++) {
        const a = (j * nx + Math.max(0, i - 1)) * 3;
        const b = (j * nx + Math.min(nx - 1, i + 1)) * 3;
        const c = (Math.max(0, j - 1) * nx + i) * 3;
        const d = (Math.min(ny - 1, j + 1) * nx + i) * 3;
        const [ux, uy, uz] = [X[b] - X[a], X[b + 1] - X[a + 1], X[b + 2] - X[a + 2]];
        const [vx, vy, vz] = [X[d] - X[c], X[d + 1] - X[c + 1], X[d + 2] - X[c + 2]];
        const [x, y, z] = [uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx];
        const l = Math.sqrt(x * x + y * y + z * z);
        const o = (j * nx + i) * 3;
        const flat = l < 1e-9;
        nor[o] = flat ? 0 : x / l;
        nor[o + 1] = flat ? 0 : y / l;
        nor[o + 2] = flat ? 1 : z / l;
      }
  }
}
