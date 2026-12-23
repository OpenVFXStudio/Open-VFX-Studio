// @ts-nocheck From our website's first screen (lib/film/hole/hole.ts, checked and tested there with three's types, which OVS does not carry).
// "Open a black hole." It opens in the last O of STUDIO and takes its place. The wall goes into it as cloth; the film is
// drawn out of its loop and wound round it, frame after frame, heats, and is the disc. All of it is one line of time
// (clock.ts): Undo runs that back. The page itself (letters, film, wall) is drawn into a picture, and that picture is seen
// through bent light (lens.ts): one look into a table for every pixel, no marching.
import * as THREE from 'three';
import { Pace, type Block, type Happening, type Make, type Moment, type Stage } from '../happening';
import { GLYPH } from '../letter-shapes';
import { Clock, END, LEAVE, PULL, SPEED, drawnIn, lerp, lies, silk, ss } from './clock';
import { Cloth } from './cloth';
import { lamp, lampUniforms, swept, wall } from './dress';
import { Lens } from './lens';
import { CRIT } from './light';

const { clamp } = THREE.MathUtils;
const bump = (x: number, at: number, w: number) => Math.exp(-(((x - at) / w) ** 2));
const NAME = 'OPENVFXSTUDIO';
/** Where the wall hangs, behind the letters. */
const WALL = -2.5;
/** The page cuts its letters deep already; in the dark they are cut this much deeper. */
const DEEPER = 0.75;
const COLD = new THREE.Color(0.42, 0.66, 1);
/** The disc's lamps: at which angle round it, how far out, how strong. (It comes: bright; the near side; it goes; the far side; close in.) */
const LAMPS = [[-0.2, 7.5, 0.55], [-1.3, 5, 0.9], [2.9, 6.5, 1.5], [1.6, 7, 0.6], [-0.5, 3.4, 1.3]] as const;

const shadowed = <M extends THREE.Mesh>(m: M) => {
  m.castShadow = m.receiveShadow = true;
  m.frustumCulled = false;
  return m;
};
/** A splinter: the same corner is moved alike in every face it is in. */
function crumb(i: number, material: THREE.Material) {
  const g = new THREE.IcosahedronGeometry(1, 0);
  const p = g.attributes.position;
  for (let k = 0; k < p.count; k++) {
    const [x, y, z] = [p.getX(k), p.getY(k), p.getZ(k)];
    const f = 0.62 + 0.6 * Math.abs(Math.sin(x * 12.9 + y * 78.2 + z * 37.7 + i * 5.1));
    p.setXYZ(k, x * f, y * f * 0.8, z * f * 0.7);
  }
  // (Its vertex colours, which the letters' stone asks for.)
  g.setAttribute('color', new THREE.BufferAttribute(new Float32Array(p.count * 3).fill(1), 3));
  g.computeVertexNormals();
  const mesh = shadowed(new THREE.Mesh(g, material));
  mesh.visible = false;
  return mesh;
}

class Hole implements Happening {
  readonly stays = false;
  private readonly clock = new Clock();
  private readonly cloth: Cloth;
  private readonly wall: ReturnType<typeof wall>;
  private readonly lens: Lens;
  private readonly pace: Pace;
  /** Its own time, which goes faster while it opens. */
  private time = 0;
  /** Where it is, where it is at home, how far it has gone from there after the pointer, and how fast it goes. */
  private readonly at = new THREE.Vector3();
  private readonly home = new THREE.Vector3();
  private readonly off = new THREE.Vector2();
  private readonly vel = new THREE.Vector2();
  private readonly was = { x: 0, y: 0 };
  private nod = 0;
  private idle = 0;
  private ease = 1;
  private near = 0;
  private above = 0;
  private mass = 0;
  /** The horizon's size, the disc's outer edge (in horizons), how far the last row of the name makes room. */
  private rs = 1;
  private rout = 11;
  private slide = 0;
  // The film's way in: the slice it is cut at, over how much of its length it gathers speed, when it has begun and all come.
  private cut = 0;
  private start0 = 5;
  private t1 = 0;
  private t2 = 0;
  private pitch = 1;
  private readonly Q: Float32Array;
  private readonly QA: Float32Array;
  // What the page's things wear.
  private readonly lamp = lampUniforms();
  private readonly hot = { value: 0 };
  private readonly blur = { value: 0 };
  private readonly stone: THREE.Material;
  private readonly last: THREE.Material;
  private readonly film: ReturnType<typeof swept>;
  private readonly bits: THREE.Mesh[];
  private readonly ray = new THREE.Vector3(1, 0, 0);
  /** The middle of the name, in its own group. */
  private nameAt = 0;
  /** The sun's shadows as the page has them; `low`: they serve the disc now; `anew`: they are to be drawn in this frame. */
  private readonly sun: { box: number[]; bias: number };
  private low = false;
  private anew = false;
  private nth = 0;
  /** For which screen the wall was hung; whether it is being worked out ahead. */
  private as = '';
  private busy = false;
  private parts: Block[] = [];
  private gone = false;
  private done: (() => void) | null = null;

  constructor(private readonly s: Stage) {
    const { lite, letters, strip, suns } = s;
    this.pace = new Pace(lite ? 0.6 : 0.5);
    this.lens = new Lens(s.renderer, lite);
    this.cloth = new Cloth(lite);
    this.wall = wall(this.cloth);
    this.stone = lamp(letters.material, this.lamp, lite, { value: 0 });
    this.last = lamp(letters.material, this.lamp, lite, this.hot);
    this.film = swept(strip, this.blur, lite);
    this.Q = new Float32Array(strip.C.length);
    this.QA = new Float32Array(strip.A.length);
    this.bits = Array.from({ length: 5 }, (_, i) => crumb(i, this.stone));
    s.scene.add(this.wall.mesh, ...this.bits);
    const { shadow } = suns[0].l;
    const c = shadow.camera;
    this.sun = { box: [c.left, c.right, c.top, c.bottom, c.near, c.far], bias: shadow.bias };
  }

  // ---------------------------------------------------------------- made ready
  *prepare() {
    const { lens, s: { scene, camera, letters, strip, suns } } = this;
    // The page's things in what they will wear, on the page's own picture.
    const dress = new THREE.Group();
    for (const k of [this.stone, this.last]) dress.add(shadowed(new THREE.Mesh(letters.all[0].mesh.geometry, k)));
    dress.add(shadowed(new THREE.Mesh(strip.mesh.geometry, this.film.film)));
    const cloth = new THREE.Mesh(this.wall.mesh.geometry, this.wall.mesh.material);
    cloth.receiveShadow = true;
    dress.add(cloth);
    yield lens.compile(lens.page, dress, camera, scene);
    yield lens.compile(suns[0].l.shadow.map as THREE.WebGLRenderTarget | null, new THREE.Mesh(strip.mesh.geometry, this.film.depth), camera, scene);
    yield* lens.prepare();
    // (What is as large as the screen comes back when it opens.)
    if (!this.on) lens.rest();
    this.picture();
    yield;
    this.hang();
    void this.ahead();
  }

  /** The wall's fall is always the same on one screen: it is worked out beforehand, a little at a time, in idle moments. */
  private async ahead() {
    if (this.busy || this.s.still) return;
    this.busy = true;
    const rest = () => new Promise<unknown>((r) => (typeof requestIdleCallback === 'function' ? requestIdleCallback(r, { timeout: 300 }) : setTimeout(r, 24)));
    while (!this.gone && (!this.cloth.over || this.as !== this.key())) {
      await rest();
      if (this.on || document.hidden || this.gone) continue;
      if (this.as !== this.key()) this.hang();
      for (const t = performance.now(); !this.cloth.over && performance.now() - t < 4; ) this.cloth.one();
    }
    this.busy = false;
  }
  private key() {
    const { view, letters } = this.s;
    return [view.w, view.h, view.cy, view.u, letters.width].join();
  }

  /** Where it opens, and the wall over all of the first screen. */
  private hang() {
    const { view, letters } = this.s;
    const { tall, u, w, h } = view;
    const o = letters.all[letters.all.length - 1];
    this.home.set(o.x + (tall ? 0.12 : 0.1) * o.w, o.y + view.cy, 0);
    this.rs = (tall ? 0.32 : 0.285) * o.w;
    // (On a narrow screen the last row makes room for it.)
    this.slide = tall ? 0.62 : 0;
    const deep = this.deep();
    // (Parts of the first screen's box, up from its foot, on the wall. The box may be longer than the window.)
    const long = Math.max(1, this.s.hero().height);
    const on = (x: number, y: number): [number, number] => [(x - 0.5) * w * u * deep, (h / 2 - (1 - y) * long) * u * deep];
    this.parts = this.s.blocks().filter((b) => b.w > 0);
    const points = (b: Block) => [-0.4, 0, 0.4].flatMap((x) => [0.35, 0, -0.35].map((y) => on(b.x + x * b.w, b.y + y * b.h)));
    const say = this.parts.filter((b) => b.y < 0.5 && (tall || b.x < 0.5));
    const [l, r] = [Math.min(...say.map((b) => b.x - b.w / 2)), Math.max(...say.map((b) => b.x + b.w / 2))];
    const [f, t] = [Math.min(...say.map((b) => b.y - b.h / 2)), Math.max(...say.map((b) => b.y + b.h / 2))];
    const [x, y] = on(l + (r - l) * 0.4, t - (t - f) * 0.6);
    const high = Math.max(long, h) * u * deep * 1.05;
    this.cloth.hang({
      w: w * u * deep * 1.05,
      h: high,
      y0: (h / 2) * u * deep * 1.05 - high / 2,
      z: WALL,
      x: this.home.x * deep,
      y: this.home.y * deep,
      reach: this.rs * CRIT * 1.15,
      parts: this.parts.map(points),
      first: say.length ? { x, y, w: (r - l) * 0.62 * w * u * deep, h: (t - f) * 0.75 * long * u * deep } : null,
    });
    this.as = this.key();
  }
  /** How much farther off the wall is than the letters, seen from the eye. */
  private deep() {
    const { z } = this.s.camera.position;
    return (z - WALL) / z;
  }

  /** The name from the front, as a small picture: who stands in whose light. */
  private picture() {
    const { all } = this.s.letters;
    const [x0, x1] = [Math.min(...all.map((l) => l.x - l.w / 2)) - 0.2, Math.max(...all.map((l) => l.x + l.w / 2)) + 0.2];
    const [y0, y1] = [Math.min(...all.map((l) => l.y - l.h / 2)) - 0.2, Math.max(...all.map((l) => l.y + l.h / 2)) + 0.2];
    const k = 512 / Math.max(x1 - x0, y1 - y0);
    const c = Object.assign(document.createElement('canvas'), { width: Math.ceil((x1 - x0) * k), height: Math.ceil((y1 - y0) * k) });
    const g = c.getContext('2d')!;
    g.fillRect(0, 0, c.width, c.height);
    g.fillStyle = '#fff';
    for (const l of all.slice(0, -1)) {
      const { shape, holes } = GLYPH[NAME[l.order]][1]().extractPoints(8);
      g.beginPath();
      for (const p of [shape, ...holes]) {
        p.forEach((q, i) => g[i ? 'lineTo' : 'moveTo']((l.x + (q.x - l.w / l.scale / 2) * l.scale - x0) * k, (y1 - l.y - (q.y - 0.5) * l.scale) * k));
        g.closePath();
      }
      g.fill('evenodd');
    }
    this.lamp.uName.value?.dispose();
    const map = (this.lamp.uName.value = new THREE.CanvasTexture(c));
    map.generateMipmaps = false;
    map.minFilter = THREE.LinearFilter;
    this.nameAt = (y0 + y1) / 2;
    this.lamp.uBox.value.set(x1 - x0, y1 - y0, (x0 + x1) / 2, this.nameAt);
  }

  // ---------------------------------------------------------------- opened, closed
  get on() {
    return this.clock.T > 0;
  }
  start() {
    this.done?.();
    const { letters, act, strip } = this.s;
    if (!this.on) {
      this.lay();
      this.off.set(0, 0);
      this.vel.set(0, 0);
      [this.time, this.near, this.ease] = [0, 0, 1];
    }
    this.clock.go();
    act.lend('swings');
    const o = letters.all.length - 1;
    letters.wear((l) => (l.order === o ? this.last : this.stone));
    // (While it is there its pull is the stronger of the two; a hand is felt all the same.)
    letters.touch = 0.5;
    strip.mesh.material = this.film.film;
    strip.mesh.customDepthMaterial = this.film.depth;
    return new Promise<void>((done) => (this.done = done));
  }
  undo(quick: number) {
    this.clock.recall(quick);
    if (!this.on) return Promise.resolve();
    const before = this.done;
    return new Promise<void>((done) => {
      this.done = () => {
        before?.();
        done();
      };
    });
  }

  /** Where everything is, on this screen. */
  private lay() {
    const { strip, view: { tall, w, u } } = this.s;
    if (this.as !== this.key()) this.hang();
    // (As wide as there is room for beside it.)
    this.rout = tall ? 9.8 : clamp((0.97 * ((w * u) / 2 - this.home.x)) / this.rs, 8.4, 11);
    this.at.copy(this.home);
    // ---- the film's way in
    const from = tall ? -1.0 : 3.02;
    this.cut = strip.rest.t.findIndex((t) => t >= from);
    this.start0 = tall ? 2.6 : 5;
    this.t1 = LEAVE + (2 * this.start0) / SPEED;
    this.t2 = this.t1 + strip.length / SPEED;
    // (Every turn a film's width; the first goes as fast as the film comes.)
    this.pitch = 0.86 * strip.loop.W;
  }
  layout() {
    // (The same page on the same screen, drawn with fewer pixels: only its pictures are others.)
    if (this.as === this.key()) return;
    this.picture();
    if (this.on) this.lay();
    void this.ahead();
  }

  // ---------------------------------------------------------------- every frame
  step(m: Moment) {
    const { s, clock, cloth } = this;
    if (clock.step(m.dt, s.still)) return this.end();
    if (clock.full) this.settled();
    const { T } = clock;
    if (!s.still) this.pace.frame(m.raw);
    this.follow(m);
    this.mass = (0.16 * ss(0, 0.35, T) + 0.84 * ss(0.4, 2.3, T)) * (1 + 0.1 * bump(T, 2.35, 0.35));
    this.time = s.still ? 9 : this.time + (clock.full && !m.runs ? 0 : m.dt) * (clock.dir < 0 ? -2.4 : 1) * lerp(2.6, 1, ss(4, 6.4, T));
    this.plane(T);
    if (!s.still) {
      const { mesh } = this.wall;
      const t = silk(T);
      // (Another screen, and another wall: that is caught up with over a few frames.)
      for (const t0 = performance.now(); !cloth.over && cloth.made < t && performance.now() - t0 < 6; ) cloth.one();
      mesh.visible = !clock.full && cloth.show(cloth.over ? t : Math.min(t, cloth.made));
      mesh.position.y = m.up * this.deep();
      if (mesh.visible) mesh.geometry.attributes.position.needsUpdate = mesh.geometry.attributes.normal.needsUpdate = true;
    }
    // (Given back to the page before all this is over: then it is left alone.)
    if (s.act.lent) this.drawIn(T);
    else this.undress();
    this.pull(T);
    this.crumbs(T, m.up);
  }

  /** It follows the pointer as something heavy does; left alone, it goes home into the name. */
  private follow({ dt, time, hand, runs, up }: Moment) {
    const { clock, off, vel, was, s: { view, still } } = this;
    const home = this.home.x - this.slide * ss(1.2, 3.8, clock.T);
    const [x, y] = hand ? [hand.x, hand.y - up] : [was.x, was.y];
    this.idle = x !== was.x || y !== was.y ? 0 : this.idle + dt;
    [was.x, was.y] = [x, y];
    const low = (view.tall ? -0.12 : -0.17) * view.H;
    const goes = clock.full && !!hand && this.idle < 1.1 && y > low && !still && runs;
    const side = view.w * view.u * 0.42;
    const to = goes ? [clamp(x, -side, side) - home, Math.min(y, view.H * 0.4) - this.home.y] : [0, 0];
    // It sets off as softly as it comes to rest, and what it passes still bends round it, only less.
    this.ease = goes ? Math.max(0, this.ease - dt * 3) : Math.min(1, this.ease + dt / 1.1);
    this.near = lerp(this.near, goes ? 1 : 0, 1 - Math.exp(-dt * (goes ? 1.4 : 2.6)));
    const w = lerp(1.15, 2.1, ss(0, 1, this.ease)) * (goes ? 1 : ss(-0.25, 0.8, this.ease));
    if (clock.dir < 0) {
      off.multiplyScalar(Math.exp(-dt * 3.2));
      vel.set(0, 0);
    } else {
      vel.x += (w * w * (to[0] - off.x) - 2 * w * vel.x) * dt;
      vel.y += (w * w * (to[1] - off.y) - 2 * w * vel.y) * dt;
      off.addScaledVector(vel, dt);
    }
    this.at.set(home + off.x, this.home.y + off.y + up, 0);
    const nods = (clock.full && hand ? clamp((y / view.H) * 2, -1, 1) * 0.045 : 0) + (clock.full ? 0.012 * Math.sin(time * 0.23) : 0);
    this.nod += (nods - this.nod) * (still ? 1 : 1 - Math.exp(-dt * 1.2));
  }

  /** The disc's plane: its normal, the way the film comes in along, and the third. */
  private get axes() {
    const { uN, uX, uY } = this.lens.u;
    return { n: uN.value as THREE.Vector3, X: uX.value as THREE.Vector3, Y: uY.value as THREE.Vector3 };
  }
  /** How the disc lies. Drawn away from the name, it is seen along itself again. */
  private plane(T: number) {
    this.above = this.clock.risen * (1 - ss(0.25, 2.2, this.off.length()));
    const { tilt: up, roll } = lies(T, this.above, this.s.view.tall);
    const tilt = up + this.nod;
    const { n, X: x, Y: y } = this.axes;
    n.set(-Math.sin(roll) * Math.cos(tilt), Math.cos(roll) * Math.cos(tilt), Math.sin(tilt));
    x.set(-Math.cos(roll), -Math.sin(roll), 0);
    x.addScaledVector(n, -x.dot(n)).normalize();
    y.crossVectors(x, n);
    // The film comes in at the left, going away from us: behind the name, then over the top.
    const [c, s] = [Math.cos(0.35), Math.sin(0.35)];
    const to = x.clone().multiplyScalar(c).addScaledVector(y, s);
    y.multiplyScalar(c).addScaledVector(x, -s);
    x.copy(to);
  }

  /** The film is cut where it leaves its loop, and goes in; what has come to the disc's rim is drawn as part of the disc. */
  private drawIn(T: number) {
    const { s: { strip, act, lite }, Q, QA, start0, at, cut } = this;
    const { C, A, N, wide, length: L } = strip;
    const { X, Y } = this.axes;
    const a = drawnIn(T, start0);
    const there = a < L + start0;
    act.lend(there ? (lite ? 'sparely' : 'swings') : 'rests');
    this.blur.value = Math.min(0.3, (Math.min(SPEED, a / 0.3) / 60 / strip.cell) * 0.7);
    strip.parted = a > 0 ? cut + 1 : -9;
    const rim = this.rout * this.rs - 0.5 * this.pitch;
    const narrow = this.pitch / strip.loop.W;
    if (a <= 0) return void wide.fill(1);
    if (!there) {
      // (All of it is the disc's. If the page takes it back now, it comes from there.)
      strip.mesh.visible = false;
      for (let i = 0; i <= N; i++) {
        const w = (((cut - i + N) % N) / N) * (L / rim);
        for (let c = 0; c < 3; c++) {
          C[i * 3 + c] = at.getComponent(c) + rim * (Math.cos(w) * X.getComponent(c) + Math.sin(w) * Y.getComponent(c));
          A[i * 3 + c] = -(Math.cos(w) * X.getComponent(c) + Math.sin(w) * Y.getComponent(c));
        }
      }
      return void wide.fill(narrow);
    }
    const from = (cut / N) * strip.cells;
    strip.uniforms.uGap.value.set(from - 0.12, (from - Math.min(1 - 2.5 / N, (L + start0 - a) / L) * strip.cells + strip.cells) % strip.cells);
    Q.set(C);
    QA.set(A);
    // Out of the loop and over to the rim, there with the disc's own going round.
    const E = [at.x + X.x * rim, at.y + X.y * rim, X.z * rim];
    const O = cut * 3;
    const t = [Q[O - 3] - Q[O], Q[O - 2] - Q[O + 1], Q[O - 1] - Q[O + 2]];
    const l = Math.hypot(t[0], t[1], t[2]) || 1;
    const d = Math.hypot(E[0] - Q[O], E[1] - Q[O + 1], E[2] - Q[O + 2]) * 1.15;
    const [x3, y3] = [X.toArray(), Y.toArray()];
    for (let i = 0; i <= N; i++) {
      const s = (((cut - i + N) % N) / N) * L + a;
      const o = i * 3;
      if (s < L) {
        const f = (cut - (s / L) * N + N) % N;
        const k = Math.floor(f);
        for (let c = 0; c < 3; c++) {
          C[o + c] = lerp(Q[k * 3 + c], Q[k * 3 + 3 + c], f - k);
          A[o + c] = lerp(QA[k * 3 + c], QA[k * 3 + 3 + c], f - k);
        }
        wide[i] = 1;
        continue;
      }
      const x = Math.min(1.04, (s - L) / start0);
      const w = ss(0.05, 0.95, x);
      const [x2, x4] = [x * x, x * x * x];
      for (let c = 0; c < 3; c++) {
        C[o + c] = Q[O + c] * (2 * x4 - 3 * x2 + 1) + (t[c] / l) * d * (x4 - 2 * x2 + x) + E[c] * (3 * x2 - 2 * x4) + y3[c] * d * (x4 - x2);
        A[o + c] = lerp(QA[O + c], -x3[c], w);
      }
      wide[i] = lerp(1, narrow, x);
    }
  }

  /** Where each letter's springs now rest: it leans to the hole, and is drawn to it. */
  private pull(T: number) {
    const { s: { letters }, rs, at, mass } = this;
    const { all, group } = letters;
    const held = ss(0.5, 1.8, T) * mass;
    const cy = group.position.y;
    const last = all[all.length - 1].row;
    const gone = this.slide * ss(1.2, 3.8, T);
    const shiver = 0.012 * ss(0.6, 1.4, T) * (1 - ss(4.5, 6, T));
    all.forEach((l, i) => {
      const [dx, dy] = [at.x - l.x, at.y - cy - l.y];
      const d = Math.hypot(dx, dy) + 0.4;
      const f = held * Math.min(1.25, (4.2 * rs) / d);
      const [x, y] = [dx / d, dy / d];
      const six = [-y * f * 0.2 + shiver * Math.sin(T * 41 + i * 2), x * f * lerp(0.34, 0.22, ss(3, 5.5, T)), -x * f * 0.05 * (l.row ? 1 : -1.3) + shiver * Math.sin(T * 47 + i), x * f * 0.12, y * f * 0.12, -f * 0.22];
      if (l.row === last) six[3] -= gone;
      letters.force(l, 'hole', six);
    });
    letters.depth = 1 + DEEPER * ss(1.2, 3, T);
  }

  /** The O: it stands where the hole is. It lies down into the disc's plane, turning, and is gone. */
  after() {
    const { s: { letters }, clock: { T }, at } = this;
    if (!T) return;
    const { mesh } = letters.all[letters.all.length - 1];
    const k = ss(1.0, 2.7, T);
    mesh.visible = k < 0.999;
    if (k <= 0) return;
    const lie = new THREE.Quaternion().setFromUnitVectors(new THREE.Vector3(0, 0, 1), this.axes.n);
    const spin = new THREE.Quaternion().setFromAxisAngle(new THREE.Vector3(0, 0, 1), 5.2 * k * k);
    const e = ss(0, 0.75, k);
    mesh.quaternion.slerp(lie.multiply(spin), e);
    mesh.scale.multiplyScalar(1 - ss(0.3, 1, k) * 0.93);
    mesh.position.x = lerp(mesh.position.x, at.x, e);
    mesh.position.y = lerp(mesh.position.y, at.y - letters.group.position.y, e);
  }

  /** What the letters nearest to it lose. */
  private crumbs(T: number, up: number) {
    const { s: { letters: { all, group } }, rs, at, home, bits } = this;
    const cy = group.position.y;
    const near = all.slice(0, -1).filter((l) => Math.hypot(l.x - home.x, l.y + cy - up - home.y) < 11 * rs);
    const { X, Y } = this.axes;
    bits.forEach((b, i) => {
      const l = near[(i * 7) % near.length];
      const t = (T - 1.5 - (i % 6) * 0.3 - i * 0.045) / 2.1;
      b.visible = !!l && t > 0 && t < 1;
      if (!b.visible) return;
      const r = (k: number) => {
        const s = Math.sin(i * 91.7 + k * 47.3) * 9973;
        return s - Math.floor(s);
      };
      const sx = l.x + Math.sign(at.x - l.x || 1) * l.w * 0.46;
      const sy = l.y + cy + (r(1) - 0.5) * l.h * 0.9;
      const u = t * t;
      const d = lerp(Math.hypot(sx - at.x, sy - at.y), 1.6 * rs, u);
      const a = Math.atan2(sy - at.y, sx - at.x) + 7.5 * t * t * t + 0.4 * t;
      const w = ss(0.1, 0.8, t);
      // From where it stood into the disc's plane.
      const [px, py] = [Math.cos(a) * d, Math.sin(a) * d];
      b.position.set(at.x + lerp(px, -X.x * px + Y.x * py, w), at.y + lerp(py, -X.y * px + Y.y * py, w), lerp(0.2, -X.z * px + Y.z * py, w));
      const s = (0.03 + 0.045 * r(2)) * l.scale * 0.62 * (1 - 0.5 * u) * ss(0, 0.04, t);
      b.scale.set(s * (1 + 1.5 * u), s, s);
      b.rotation.set(T * (2 + 3 * r(4)), T * (3 * r(5) - 1), a);
    });
  }

  behind(b: Block) {
    const { clock: { T }, cloth, parts, s } = this;
    if (s.still) return T > 0;
    const t = silk(T);
    if (t > 1) return true;
    // (A button that has come since stands beside one that was there.)
    let [best, far] = [-1, 9];
    parts.forEach((p, i) => {
      const d = Math.hypot(p.x - b.x, p.y - b.y);
      if (d < far) [best, far] = [i, d];
    });
    return t > (cloth.clear[best] ?? 99);
  }

  // ---------------------------------------------------------------- drawn
  /** The light of the scene at this moment, in place of the page's. */
  private lit(T: number) {
    const { s: { suns, rim, scene, letters, view }, rs, at, lamp: u } = this;
    const gone = ss(1.0, 2.6, T);
    const lit = 0.34 * ss(1.7, 2.4, T) + 0.66 * ss(2.8, 5.4, T);
    for (const { l } of suns) l.intensity *= 1 - gone * 0.985;
    rim.intensity = lerp(rim.intensity, 0.05, gone);
    rim.position.set(lerp(rim.position.x, -9, gone), lerp(rim.position.y, 5, gone), lerp(rim.position.z, -2, gone));
    rim.color.lerp(COLD, gone);
    scene.environmentIntensity = lerp(scene.environmentIntensity, 0.034, gone);
    this.thrown(T);
    const { X, Y } = this.axes;
    u.uLamp.value = 1;
    u.uStar.value = gone;
    u.uCast.value.set(this.ray.x, this.ray.y, this.ray.z, ss(2.7, 3.6, T));
    LAMPS.forEach(([a, r, p], i) => {
      const [c, n] = [Math.cos(a) * r * rs, Math.sin(a) * r * rs];
      // (Held a little before the letters' faces: a disc has height, and its light goes everywhere.)
      u.uL.value[i].set(at.x + X.x * c + Y.x * n, at.y + X.y * c + Y.y * n, X.z * c + Y.z * n + (i === 0 || i === 4 ? 0.7 : 0.35));
      u.uLc.value[i].set(1, 0.74, 0.49).multiplyScalar(p * lit * (view.tall ? 18 : 32));
    });
    // (Between which depths a letter is, front and back.)
    const { deep } = letters.all[0];
    u.uZ.value.set((0.077 - 0.224 * letters.depth) * deep, 0.077 * deep);
    u.uBox.value.w = this.nameAt + letters.group.position.y;
    u.uTide.value.set(at.x, at.y, rs * 5.2, rs * lerp(0.75, 0.35, ss(3, 5.5, T)) * ss(0.8, 2.2, T) * (1 + 0.8 * bump(T, 2.2, 0.5)));
    this.hot.value = ss(1.7, 2.6, T);
  }

  /** The sun is out by now: its shadow map serves the disc, and the name's shadows fall away from the hole, long and low. */
  private thrown(T: number) {
    const { s: { suns, letters }, at, ray } = this;
    const { l: sun } = suns[0];
    const on = T > 2.65;
    if (on !== this.low) this.lower(on);
    if (!on) return;
    const { y } = letters.group.position;
    ray.set(at.x + 0.2 * letters.width, at.y - y, 0).normalize().multiplyScalar(0.93);
    ray.z = 0.36;
    sun.position.copy(ray).multiplyScalar(16);
    sun.position.y += y;
    sun.target.position.set(0, y, 0);
    sun.target.updateMatrixWorld();
  }
  private lower(on: boolean) {
    const { s: { suns, letters }, sun } = this;
    this.low = on;
    this.anew = true;
    const [{ l: first }, ...rest] = suns;
    for (const { l } of rest) l.shadow.autoUpdate = !on;
    const half = Math.hypot(letters.width, letters.height) / 2 + 0.6;
    const [left, right, top, bottom, near, far] = on ? [-half, half, half * 0.72, -half * 0.72, 16 - half - 1, 16 + half + 1] : sun.box;
    const { camera } = first.shadow;
    Object.assign(camera, { left, right, top, bottom, near, far });
    camera.updateProjectionMatrix();
    first.shadow.bias = on ? -0.004 : sun.bias;
  }

  draw(m: Moment) {
    const { s, lens, clock: { T }, rs, at } = this;
    const { renderer, scene, camera, view, strip, shade, lite, still, res } = s;
    // (On a phone it opens in a coarser picture: all of it moves then.)
    lens.size(res, (lite && T < 3.1 ? 0.72 : 1) * this.pace.scale);
    const { w, h, u } = lens;
    const foot = 1 - (m.hero.top + m.hero.height) / view.h;
    this.lit(T);
    shade.visible = false;
    // (On a phone the shadows are drawn at every second frame, later at every fourth.)
    renderer.shadowMap.autoUpdate = !lite || still || this.anew || ++this.nth % (T < 2.5 ? 2 : 4) === 0;
    this.anew = false;
    this.wall.u.uFoot.value = foot * h;
    renderer.setRenderTarget(lens.page);
    renderer.clear();
    renderer.render(scene, camera);
    renderer.setRenderTarget(null);
    const p = at.clone().project(camera);
    (u.uC.value as THREE.Vector2).set((p.x * 0.5 + 0.5) * w, (p.y * 0.5 + 0.5) * h);
    (u.uW.value as THREE.Vector2).set(SPEED / (this.rout * rs), 3.4);
    (u.uDrift.value as THREE.Vector2).set(0.13 + m.time * 0.0006 + camera.position.x * 0.01, 0.4 + camera.position.y * 0.01);
    const now: Record<string, unknown> = {
      uU: (view.u * view.w) / w,
      uRs: rs * Math.max(0.02, this.mass),
      // How far behind it the page stands: far, while it is torn at; then close, so that the name can be read.
      uK: lerp(lerp(2.5, 8.5, ss(0.3, 1.5, T)), 0.65, ss(2.3, 5.2, T)) + 1.1 * Math.min(1, this.off.length() / 1.6) * lerp(0.7, 1, this.near),
      uRout: lerp(this.rout, view.tall ? 7 : 7.5, this.above),
      uBeam: lerp(2.2, 1.2, this.above),
      uGain: 1 + 0.25 * ss(4.8, 6.2, T) * (1 - this.above),
      uTime: this.time * 3.1 + 7,
      uPitch: this.pitch / rs,
      uCells: strip.cells,
      uCut: (this.cut / strip.N) * strip.cells,
      uFeed: strip.uniforms.uFeed.value,
      tFilm: strip.uniforms.tA.value,
      uT: T,
      uIn: this.t1,
      uGone: this.t2,
      uV: SPEED / strip.cell,
      uAll: ss(4.1, 5.9, T),
      uHeat: ss(4.0, 5.3, T),
      uCoil: T > this.t1 && T < END ? 1 : 0,
      uShow: T > this.t1 ? 1 : 0,
      uSpace: ss(0.5, 1.3, T),
      uFoot: foot * h,
      uEat: ss(2.3, 4.2, T),
    };
    for (const k in now) u[k].value = now[k];
    // (On a phone nothing glows before there is something that does.)
    lens.show(foot, m.hero.height / view.h, lite ? ss(1.7, 2.3, T) : 1, ss(PULL + 0.4, PULL + 1.6, T));
    return true;
  }

  // ---------------------------------------------------------------- over
  private settled() {
    const { done } = this;
    this.done = null;
    done?.();
  }
  /** The film wears its own again. */
  private undress() {
    const { strip } = this.s;
    if (strip.mesh.material === strip.material) return;
    this.blur.value = 0;
    strip.mesh.material = strip.material;
    strip.mesh.customDepthMaterial = strip.depth;
  }
  end() {
    const { s: { letters, act } } = this;
    this.clock.reset();
    this.wall.mesh.visible = false;
    for (const b of this.bits) b.visible = false;
    letters.wear(null);
    letters.touch = letters.depth = 1;
    for (const l of letters.all) {
      letters.force(l, 'hole', null);
      l.mesh.visible = true;
    }
    if (this.low) this.lower(false);
    this.undress();
    act.takeBack();
    this.lens.rest();
    this.settled();
  }
  free() {
    this.lens.free();
  }
  dispose() {
    this.gone = true;
    this.lens.dispose();
    const { mesh } = this.wall;
    this.s.scene.remove(mesh, ...this.bits);
    mesh.geometry.dispose();
    mesh.material.dispose();
    this.bits.forEach((b) => b.geometry.dispose());
    for (const m of [this.stone, this.last, this.film.film, this.film.depth]) m.dispose();
    this.lamp.uName.value?.dispose();
  }
}

export const make: Make = (stage) => new Hole(stage);
