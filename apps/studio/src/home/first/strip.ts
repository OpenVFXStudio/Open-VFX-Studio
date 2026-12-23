// @ts-nocheck From our website's first screen (lib/film/strip.ts, checked and tested there with three's types, which OVS does not carry).
// The strip of film: one ribbon, simulated on the CPU (it springs back to its rest shape, carries waves, is pushed and
// pulled by the pointer), drawn as glossy film whose cells come from a sheet of 32 frames. Its rest shape is our logo's
// loop; `flat` 0..1 takes the curvature away, which unrolls it into a straight strip of the same length.
import * as THREE from 'three';

/** Where the film is and how it lies, in world units at the depth of the letters. */
export interface Pose {
  /** 0: the loop, 1: straight. */
  flat: number;
  x: number;
  y: number;
  z: number;
  /** Its size: 1 is the hero's. */
  s: number;
  /** Turned by, in radians. */
  a: number;
  /** How far the loop goes in front of and behind the letters, 0..1. */
  deep: number;
  /** 1: there, 0: dissolved. */
  on: number;
}

export interface Loop {
  /** Half the loop's length and height, its reach in depth, the film's width; `up`: the loop stands (a phone). */
  A: number;
  B: number;
  Z: number;
  W: number;
  up: boolean;
}

const M = 6; // slices across
const FRAME = 16 / 9; // a frame's shape
const PIC = 0.67; // a frame's height, in film widths
const GAPU = 0.93; // a frame's part of its cell, along

export const clamp01 = (x: number) => Math.max(0, Math.min(1, x));

export const COLS = 8;
export const ROWS = 4;

const HOLES = /* glsl */ `
  float holeAt(vec2 uv) { // uv: along (cells), across 0..1; above 0 inside a sprocket hole
    float side = min(uv.y, 1.0 - uv.y);
    vec2 p = vec2((fract(uv.x * 6.0) - 0.5) / 6.0 * uAsp, side - 0.088);
    vec2 q = abs(p) - vec2(0.034, 0.023);
    return 0.012 - (length(max(q, 0.0)) + min(max(q.x, q.y), 0.0));
  }`;

export class Strip {
  readonly mesh: THREE.Mesh;
  readonly uniforms = {
    tA: { value: null as THREE.Texture | null },
    tB: { value: null as THREE.Texture | null },
    tLive: { value: null as THREE.Texture | null },
    uPrint: { value: null as THREE.Texture | null },
    uWave: { value: 0 },
    uFeed: { value: 0 },
    uGlow: { value: 0.66 },
    uLive: { value: -1000 },
    uAsp: { value: 1.28 },
    uCells: { value: 20 },
    uCut: { value: 0 },
    uSeen: { value: 0 },
    uOn: { value: 1 },
    /** Shown between these two pixels of the canvas, left to right. */
    uClip: { value: new THREE.Vector2(-1e6, 1e6) },
    uGloss: { value: 1 },
    /** 1: its frames lie edge to edge and are only pictures, as a clip's are on a timeline. */
    uJoin: { value: 0 },
    /** The live frame, graded: warmth and light (0: as it is), contrast and colour (1). */
    uGrade: { value: new THREE.Vector4(0, 0, 1, 1) },
    /** In the hand (act.ts). Where along it (cells) it is about to give, and how nearly; torn from here to there. */
    uStress: { value: new THREE.Vector2(0, 0) },
    uGap: { value: new THREE.Vector2(-9, -9) },
    /** What is typed: from this frame to that one, and so many more on both sides, come from the cards' sheet. */
    uTyped: { value: new THREE.Vector3(0, -1, 0) },
    tTyped: { value: null as THREE.Texture | null },
  };
  readonly material: THREE.MeshPhysicalMaterial;
  /** Every slice's middle, in the world, as last drawn. */
  readonly C: Float32Array;
  /** The way across at every slice, one long, and how wide the film is there (1: as wide as it is). */
  readonly A: Float32Array;
  readonly wide: Float32Array;
  /** What each slice does on top of its place. */
  readonly D: Float32Array;
  readonly V: Float32Array;
  /** Held by the first scene (act.ts): the way across at every slice, `k` of it, and before which slice it is in two. */
  held: { W: Float32Array; k: number; gap: number } | null = null;
  /** Led elsewhere, it may be in two before this slice too. */
  parted = -9;
  cell = 1;
  cells = 20;
  length = 1;
  loop: Loop = { A: 6.75, B: 1.5, Z: 1.7, W: 1.12, up: false };
  private reach = 1;
  /** Its size, how much of the loop is in it, and whether it is cut, as last laid. */
  private readonly as = { s: 1, keep: 1, cut: false };
  readonly N: number;
  readonly rest: Record<'x' | 'y' | 'z' | 'th' | 't' | 'ix' | 'iy', Float32Array>;
  private readonly tx: Float32Array;
  private readonly ty: Float32Array;
  private readonly pos: Float32Array;
  private readonly nor: Float32Array;
  readonly depth: THREE.MeshDepthMaterial;

  constructor(slices: number) {
    this.N = slices;
    const N = slices;
    const arr = () => new Float32Array(N + 1);
    this.rest = { x: arr(), y: arr(), z: arr(), th: arr(), t: arr(), ix: arr(), iy: arr() };
    [this.tx, this.ty] = [arr(), arr()];
    [this.D, this.V, this.C, this.A] = [new Float32Array((N + 1) * 3), new Float32Array((N + 1) * 3), new Float32Array((N + 1) * 3), new Float32Array((N + 1) * 3)];
    this.wide = arr().fill(1);
    const count = (N + 1) * (M + 1);
    this.pos = new Float32Array(count * 3);
    this.nor = new Float32Array(count * 3);
    const strip = new Float32Array(count * 2);
    const idx: number[] = [];
    for (let i = 0; i <= N; i++)
      for (let j = 0; j <= M; j++) {
        strip.set([i / N, j / M], (i * (M + 1) + j) * 2);
        if (i < N && j < M) {
          const a = i * (M + 1) + j;
          const b = a + M + 1;
          idx.push(a, b, a + 1, b, b + 1, a + 1);
        }
      }
    const geo = new THREE.BufferGeometry();
    geo.setAttribute('position', new THREE.BufferAttribute(this.pos, 3).setUsage(THREE.DynamicDrawUsage));
    geo.setAttribute('normal', new THREE.BufferAttribute(this.nor, 3).setUsage(THREE.DynamicDrawUsage));
    geo.setAttribute('strip', new THREE.BufferAttribute(strip, 2));
    geo.setIndex(idx);
    this.uniforms.uPrint.value = printed();

    const u = this.uniforms;
    const attribute = (s: string) => s.replace('#include <common>', '#include <common>\nattribute vec2 strip; varying vec2 vS;').replace('#include <begin_vertex>', '#include <begin_vertex>\nvS = strip;');
    this.material = new THREE.MeshPhysicalMaterial({ color: 0xffffff, roughness: 0.34, clearcoat: 1, clearcoatRoughness: 0.09, side: THREE.DoubleSide, envMapIntensity: 0.9, alphaToCoverage: true,
      // (Where its edge is half there, what is behind stays whole: the page's green does not show through a night.)
      blending: THREE.CustomBlending, blendSrc: THREE.OneFactor, blendDst: THREE.ZeroFactor, blendSrcAlpha: THREE.OneFactor, blendDstAlpha: THREE.OneFactor, blendEquationAlpha: THREE.MaxEquation });
    this.material.onBeforeCompile = (s) => {
      Object.assign(s.uniforms, u);
      s.vertexShader = attribute(s.vertexShader);
      s.fragmentShader = s.fragmentShader
        .replace(
          '#include <common>',
          `#include <common>
          varying vec2 vS; uniform sampler2D tA, tB, tLive, uPrint; uniform float uWave, uFeed, uGlow, uLive, uAsp, uCells, uCut, uSeen, uOn, uGloss, uJoin; uniform vec2 uClip, uStress, uGap; uniform vec3 uTyped; uniform vec4 uGrade; uniform sampler2D tTyped; vec3 gCell; float gIn;
          ${HOLES}
          vec4 frameOf(sampler2D t, float i, vec2 f, vec2 dx, vec2 dy) {
            i = mod(i, 32.0); vec2 o = vec2(mod(i, 8.0), 3.0 - floor(i / 8.0)); vec2 k = vec2(8.0, 4.0);
            return textureGrad(t, (o + clamp(f, 0.004, 0.996)) / k, dx / k, dy / k);
          }
          vec3 cellOf(sampler2D t, float i, vec2 f, vec2 dx, vec2 dy) { return frameOf(t, i, f, dx, dy).rgb; }`,
        )
        .replace(
          '#include <map_fragment>',
          `float along = vS.x * uCells; vec2 fs = vec2(along + uFeed, vS.y);
          float hole = holeAt(fs), hw = fwidth(hole);
          // Shown up to uSeen (it is drawn in at the start), parted at its middle by the cut, gone by uOn.
          float seen = 1.0 - smoothstep(-fwidth(along), 0.0, along - uSeen * uCells);
          float part = uCut > 0.001 ? smoothstep(0.0, fwidth(along), abs(along - 0.5 * uCells) - 0.02) : 1.0;
          float rag = along + 0.05 * sin(fs.y * 19.0) + 0.028 * sin(fs.y * 47.0 + 1.0), whole = step(0.5, step(rag, uGap.x) + step(uGap.y, rag));
          diffuseColor.a = (1.0 - smoothstep(-hw, hw, hole)) * seen * part * whole * uOn;
          if (diffuseColor.a < 0.004 || gl_FragCoord.x < uClip.x || gl_FragCoord.x > uClip.y) discard;
          vec2 pic = mix(vec2(${GAPU.toFixed(3)}, ${PIC.toFixed(3)}), vec2(1.0, ${(PIC / GAPU).toFixed(4)}), uJoin);
          vec2 g = vec2((fract(fs.x) - 0.5) / pic.x + 0.5, (fs.y - 0.5) / pic.y + 0.5);
          vec2 e = vec2(dFdx(along), dFdx(fs.y)) / pic, e2 = vec2(dFdy(along), dFdy(fs.y)) / pic;
          float cr = 0.045 * uGloss * (1.0 - uJoin); vec2 c = (abs(g - 0.5) - 0.5) * vec2(${FRAME.toFixed(4)}, 1.0) + cr; float box = length(max(c, 0.0)) + min(max(c.x, c.y), 0.0) - cr, bw = fwidth(box) + 1e-4;
          gIn = 1.0 - smoothstep(-bw, bw, box);
          float id = floor(fs.x), ragged = vS.x + 0.0012 * sin(vS.y * 44.0);
          vec3 img = uWave <= 0.0 ? cellOf(tA, id, g, e, e2) : mix(cellOf(tA, id, g, e, e2), cellOf(tB, id, g, e, e2), step(ragged, uWave));
          if (abs(id - uLive) < 0.5) {
            img = textureGrad(tLive, clamp(g, 0.001, 0.999), e, e2).rgb;
            vec3 warm = vec3(1.0, 0.0, -1.0) * uGrade.x;
            img = img * (1.0 + 0.42 * warm + 0.8 * uGrade.y) + 0.10 * warm * (1.0 - img) * vec3(0.6, 0.0, 0.9);
            img = (img - 0.42) * uGrade.z + 0.42 + 0.12 * (1.0 - uGrade.z);
            img = clamp(mix(vec3(dot(img, vec3(0.3, 0.59, 0.11))), img, uGrade.w), 0.0, 1.0);
          }
          float typed = step(uTyped.x - uTyped.z, id) * step(id, uTyped.y + uTyped.z);
          if (typed > 0.5) {
            vec4 card = frameOf(tTyped, id, g, e, e2); img = card.rgb; diffuseColor.a *= 1.0 - gIn * (1.0 - card.a);
            if (diffuseColor.a < 0.004) discard;
          }
          img = pow(img, vec3(2.2));
          vec3 base = vec3(0.011, 0.011, 0.012); // (No orange edge print in the app: the user, 2026-12-23.)
          // About to give: it goes pale in fine lines across, as real film does.
          float stress = uStress.y * exp(-pow((along - uStress.x) * 1.1, 2.0)), crease = stress * (0.35 + 0.65 * smoothstep(0.35, 0.65, fract(along * 17.0 + 0.4 * sin(fs.y * 23.0))));
          base += 0.5 * crease; img *= 1.0 - 0.5 * crease;
          float front = smoothstep(0.0032, 0.0, abs(ragged - uWave)) * step(0.0005, uWave) * step(uWave, 0.9995);
          float live = max(step(abs(id - uLive), 0.5), uJoin);
          gCell = img * gIn * mix(mix(uGlow, 0.82, typed), 1.0, live) + vec3(0.55, 1.0, 0.8) * front * 3.0;
          diffuseColor.rgb = mix(base, img * 0.42 * (1.0 - live), gIn);
          // (The light of the room does not lie on it.)`,
        )
        .replace('#include <roughnessmap_fragment>', 'float roughnessFactor = mix(0.3, 0.42, gIn);')
        .replace('#include <emissivemap_fragment>', 'totalEmissiveRadiance += gCell;');
    };
    this.depth = new THREE.MeshDepthMaterial({ depthPacking: THREE.RGBADepthPacking, side: THREE.DoubleSide });
    this.depth.onBeforeCompile = (s) => {
      for (const k of ['uFeed', 'uAsp', 'uCells', 'uSeen', 'uOn', 'uCut', 'uGap', 'uTyped', 'tTyped'] as const) s.uniforms[k] = u[k];
      s.vertexShader = attribute(s.vertexShader);
      s.fragmentShader = s.fragmentShader
        .replace('#include <common>', `#include <common>\nvarying vec2 vS; uniform float uFeed, uAsp, uCells, uSeen, uOn, uCut; uniform vec2 uGap; uniform vec3 uTyped; uniform sampler2D tTyped;\n${HOLES}`)
        .replace('#include <map_fragment>', `float along = vS.x * uCells; vec2 q = vec2(along + uFeed, vS.y);
          if (holeAt(q) > 0.0 || vS.x > uSeen || uOn < 0.5 || (uCut > 0.001 && abs(vS.x - 0.5) * uCells < 0.02) || (along > uGap.x && along < uGap.y)) discard;
          // (Light goes through a clear frame.)
          float id = floor(q.x), i = mod(id, 32.0); vec2 f = vec2((fract(q.x) - 0.5) / ${GAPU.toFixed(3)} + 0.5, (q.y - 0.5) / ${PIC.toFixed(3)} + 0.5);
          if (id >= uTyped.x - uTyped.z && id <= uTyped.y + uTyped.z && f.x > 0.0 && f.x < 1.0 && f.y > 0.0 && f.y < 1.0 && textureLod(tTyped, (vec2(mod(i, 8.0), 3.0 - floor(i / 8.0)) + f) / vec2(8.0, 4.0), 0.0).a < 0.5) discard;`);
    };
    this.mesh = new THREE.Mesh(geo, this.material);
    this.mesh.customDepthMaterial = this.depth;
    this.mesh.castShadow = this.mesh.receiveShadow = true;
    this.mesh.frustumCulled = false;
  }

  /** Works out the loop's rest shape: evenly spaced slices, their heading, and how it unrolls. */
  shape(loop: Loop) {
    this.loop = loop;
    const { A, B, up, W } = loop;
    const { rest, N } = this;
    const K = 6000;
    const P = (t: number) => (up ? [B * Math.sin(2 * t), A * Math.sin(t)] : [A * Math.sin(t), B * Math.sin(2 * t)]);
    const acc = [0];
    let p = P(-Math.PI);
    for (let k = 1; k <= K; k++) {
      const q = P(-Math.PI + (2 * Math.PI * k) / K);
      acc.push(acc[k - 1] + Math.hypot(q[0] - p[0], q[1] - p[1]));
      p = q;
    }
    this.length = acc[K];
    let k = 0;
    for (let i = 0; i <= N; i++) {
      const s = (this.length * i) / N;
      while (k < K - 1 && acc[k + 1] < s) k++;
      const t = -Math.PI + (2 * Math.PI * (k + (s - acc[k]) / Math.max(1e-6, acc[k + 1] - acc[k]))) / K;
      const [x, y] = P(t);
      const [x1, y1] = P(t + 1e-3);
      const [x0, y0] = P(t - 1e-3);
      let th = Math.atan2(y1 - y0, x1 - x0);
      if (i) {
        while (th - rest.th[i - 1] > Math.PI) th -= 2 * Math.PI;
        while (th - rest.th[i - 1] < -Math.PI) th += 2 * Math.PI;
      }
      rest.t[i] = t;
      rest.x[i] = x;
      rest.y[i] = y;
      rest.th[i] = th;
      rest.z[i] = Math.cos(t);
    }
    const turn = Math.round(rest.th[N / 2] / (2 * Math.PI)) * 2 * Math.PI;
    for (let i = 0; i <= N; i++) rest.th[i] -= turn;
    this.unroll(0, rest.ix, rest.iy);
    this.cells = Math.round(this.length / ((W * PIC * FRAME) / GAPU));
    this.cell = this.length / this.cells;
    this.uniforms.uCells.value = this.cells;
    this.uniforms.uAsp.value = this.cell / W;
  }

  /** A frame's picture, in world units, when the film's size is 1. */
  get picture() {
    return { w: this.cell * GAPU, h: this.loop.W * PIC };
  }

  private unroll(flat: number, ox: Float32Array, oy: Float32Array) {
    const { N, rest } = this;
    const h = this.length / N;
    const m = N / 2;
    const k = 1 - flat;
    ox[m] = oy[m] = 0;
    for (let i = m + 1; i <= N; i++) {
      const a = ((rest.th[i] + rest.th[i - 1]) / 2) * k;
      ox[i] = ox[i - 1] + Math.cos(a) * h;
      oy[i] = oy[i - 1] + Math.sin(a) * h;
    }
    for (let i = m - 1; i >= 0; i--) {
      const a = ((rest.th[i] + rest.th[i + 1]) / 2) * k;
      ox[i] = ox[i + 1] - Math.cos(a) * h;
      oy[i] = oy[i + 1] - Math.sin(a) * h;
    }
  }

  /** Everything the film is doing dies down into its rest over the next moments; `push`: a hand going by at x, y. */
  step(dt: number, closed: boolean, push: { x: number; y: number; vx: number; vy: number } | null) {
    const { N, D, V, C } = this;
    const n = Math.min(4, Math.ceil(dt / 0.006));
    const h = dt / n;
    for (let s = 0; s < n; s++) {
      for (let i = 0; i <= N; i++) {
        let g = 0;
        if (push) {
          const dx = C[i * 3] - push.x;
          const dy = C[i * 3 + 1] - push.y;
          g = Math.exp(-(dx * dx + dy * dy) / 1.1);
        }
        const l = (i ? i - 1 : closed ? N - 1 : 0) * 3;
        const r = (i < N ? i + 1 : closed ? 1 : N) * 3;
        for (let k = 0; k < 3; k++) {
          const a = i * 3 + k;
          let f = -26 * D[a] + 1300 * (D[l + k] + D[r + k] - 2 * D[a]) - 2.6 * V[a];
          if (push && g > 0.01) f += k === 0 ? g * push.vx * 9 : k === 1 ? g * push.vy * 9 : -g * Math.hypot(push.vx, push.vy) * 3;
          V[a] = Math.max(-40, Math.min(40, V[a] + f * h));
        }
      }
      for (let a = 0; a < D.length; a++) D[a] = Math.max(-2.2, Math.min(2.2, D[a] + V[a] * h));
    }
  }

  /** 1: glossy film; 0: the live frame as a plain picture. */
  gloss(k: number) {
    this.uniforms.uGloss.value = k;
    // (Never quite none: that would be another program. And the little that is left is dull, else a lamp still shows in it as a spot.)
    this.material.clearcoat = Math.max(0.001, k);
    this.material.clearcoatRoughness = 1 - 0.91 * k;
    this.material.specularIntensity = k;
    this.material.envMapIntensity = 0.9 * k;
  }

  shake(k: number) {
    for (let i = 0; i <= this.N; i++) {
      this.V[i * 3 + 1] += k * Math.sin(i * 0.09);
      this.V[i * 3 + 2] += k * 1.2 * Math.cos(i * 0.07);
    }
  }

  /** Whether all of it, as last drawn, is outside a screen of this size. */
  away(w: number, h: number) {
    const { C } = this;
    const [x, y] = [w / 2 + this.reach, h / 2 + this.reach];
    for (let i = 0; i < C.length; i += 3) if (Math.abs(C[i]) < x && Math.abs(C[i + 1]) < y) return false;
    return true;
  }

  /** Where every slice of it is in this frame (C), and the way across there (A). What leads it elsewhere changes both now. */
  lay(time: number, p: Pose, cut: number) {
    const { N, rest, D, C, A, tx, ty, loop, held } = this;
    this.unroll(p.flat, tx, ty);
    const keep = 1 - p.flat;
    const [ca, sa] = [Math.cos(p.a), Math.sin(p.a)];
    for (let i = 0; i <= N; i++) {
      const t = rest.t[i];
      const lx = (tx[i] + (rest.x[i] - rest.ix[i]) * keep) * p.s;
      const ly = (ty[i] + (rest.y[i] - rest.iy[i]) * keep) * p.s + keep * 0.07 * Math.sin(time * 0.9 + t * 2);
      // The cut: the two halves slip apart along the blade and hang a little.
      const side = i > N / 2 ? 1 : -1;
      const far = Math.min(1, Math.abs(i / N - 0.5) * 9);
      const cx = side * cut * 0.34 * p.s;
      const cy = -side * cut * 0.5 * p.s * (1 - 0.55 * far);
      C[i * 3] = p.x + (lx + cx) * ca - (ly + cy) * sa + D[i * 3];
      C[i * 3 + 1] = p.y + (lx + cx) * sa + (ly + cy) * ca + D[i * 3 + 1];
      C[i * 3 + 2] = p.z + rest.z[i] * loop.Z * keep * p.deep + D[i * 3 + 2];
    }
    Object.assign(this.as, { s: p.s, keep, cut: cut > 0.001 });
    this.reach = loop.W * p.s + 1;
    const way = this.way;
    for (let i = 0; i <= N; i++) {
      this.along(i, way);
      const [Tx, Ty] = way;
      // Across: in the picture's plane, leaned back, so that the loop is a band and not a drawing.
      const lean = keep * (0.62 + 0.3 * Math.sin(rest.t[i] * 2 + 0.5));
      const f = Math.sqrt(Tx * Tx + Ty * Ty) || 1;
      let wx = (-Ty / f) * Math.cos(lean);
      let wy = (Tx / f) * Math.cos(lean);
      let wz = Math.sin(lean);
      const o = i * 3;
      if (held) {
        wx += (held.W[o] - wx) * held.k;
        wy += (held.W[o + 1] - wy) * held.k;
        wz += (held.W[o + 2] - wz) * held.k;
      }
      A[o] = wx;
      A[o + 1] = wy;
      A[o + 2] = wz;
    }
  }

  private readonly way: [number, number, number] = [0, 0, 0];
  /** The film's line at a slice, one long; where it is in two, of its own side only. */
  private along(i: number, out: [number, number, number]) {
    const { C, N, held, as } = this;
    let a = Math.max(0, i - 1) * 3;
    let b = Math.min(N, i + 1) * 3;
    if (as.cut && i === N / 2) b = i * 3;
    if (as.cut && i === N / 2 + 1) a = i * 3;
    if (held && held.gap === i) a = i * 3;
    if (held && held.gap - 1 === i) b = i * 3;
    if (this.parted === i) a = i * 3;
    if (this.parted - 1 === i) b = i * 3;
    const [x, y, z] = [C[b] - C[a], C[b + 1] - C[a + 1], C[b + 2] - C[a + 2]];
    const l = Math.sqrt(x * x + y * y + z * z) || 1;
    out[0] = x / l;
    out[1] = y / l;
    out[2] = z / l;
  }

  /** Makes the ribbon's surface of where its slices are now. */
  skin() {
    const { N, C, A, wide, pos, nor, way, as: { s, keep } } = this;
    for (let i = 0; i <= N; i++) {
      this.along(i, way);
      const [Tx, Ty, Tz] = way;
      const W = this.loop.W * s * wide[i];
      let [wx, wy, wz] = [A[i * 3], A[i * 3 + 1], A[i * 3 + 2]];
      const d = wx * Tx + wy * Ty + wz * Tz;
      wx -= d * Tx;
      wy -= d * Ty;
      wz -= d * Tz;
      const l = Math.sqrt(wx * wx + wy * wy + wz * wz) || 1;
      wx /= l;
      wy /= l;
      wz /= l;
      const nx = Ty * wz - Tz * wy;
      const ny = Tz * wx - Tx * wz;
      const nz = Tx * wy - Ty * wx;
      for (let j = 0; j <= M; j++) {
        const v = j / M - 0.5;
        const o = (i * (M + 1) + j) * 3;
        const curl = 0.13 * (0.25 - v * v) * W * (0.35 + 0.65 * keep);
        pos[o] = C[i * 3] + wx * v * W + nx * curl;
        pos[o + 1] = C[i * 3 + 1] + wy * v * W + ny * curl;
        pos[o + 2] = C[i * 3 + 2] + wz * v * W + nz * curl;
        nor[o] = nx + wx * v * 0.26;
        nor[o + 1] = ny + wy * v * 0.26;
        nor[o + 2] = nz + wz * v * 0.26;
      }
    }
    this.mesh.geometry.attributes.position.needsUpdate = true;
    this.mesh.geometry.attributes.normal.needsUpdate = true;
  }

  dispose() {
    this.mesh.geometry.dispose();
    this.material.dispose();
    this.depth.dispose();
    this.uniforms.uPrint.value?.dispose();
  }
}

/** What is printed along a film's edge: its name, the frames' numbers, arrows. Four cells long. */
function printed(): THREE.Texture {
  const c = Object.assign(document.createElement('canvas'), { width: 2048, height: 32 });
  const g = c.getContext('2d')!;
  g.fillStyle = '#000';
  g.fillRect(0, 0, 2048, 32);
  g.fillStyle = '#fff';
  g.font = '700 20px "Segoe UI", Helvetica, Arial, sans-serif';
  g.textBaseline = 'middle';
  for (let i = 0; i < 4; i++) {
    g.fillText(i % 2 === 0 ? 'OPEN VFX STUDIO 5020' : 'SAFETY FILM', i * 512 + 20, 17);
    g.fillText(`▸ ${12 + i}`, i * 512 + 300, 17);
    g.fillText(`${12 + i}A`, i * 512 + 440, 17);
  }
  const t = new THREE.CanvasTexture(c);
  t.wrapS = THREE.RepeatWrapping;
  t.anisotropy = 8;
  return t;
}
