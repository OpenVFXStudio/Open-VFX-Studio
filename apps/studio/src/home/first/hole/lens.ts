// @ts-nocheck From our website's first screen (lib/film/hole/lens.ts, checked and tested there with three's types, which OVS does not carry).
// The pictures the hole is drawn through. The page is drawn into one; the bend looks at that through the light table and puts
// the stars, the gas and the disc in; what is brighter than white glows; the last step brings it onto the canvas. The table and
// the three baked pictures are made once, in idle moments.
import * as THREE from 'three';
import { BEND, DOWN, GAS, LAST, QUAD, SKY, THREADS, UP } from './glsl';
import { ROWS, table } from './light';

type Pass = THREE.ShaderMaterial;
function pass(fragmentShader: string, uniforms: Record<string, unknown>): Pass {
  return new THREE.ShaderMaterial({ depthTest: false, depthWrite: false, blending: THREE.NoBlending, vertexShader: QUAD, fragmentShader, uniforms: Object.fromEntries(Object.entries(uniforms).map(([k, value]) => [k, { value }])) });
}
const target = (w: number, h: number, o: THREE.RenderTargetOptions = {}) => new THREE.WebGLRenderTarget(w, h, { depthBuffer: false, type: THREE.HalfFloatType, ...o });
const tiled = (wrap: THREE.Wrapping, anisotropy: number): THREE.RenderTargetOptions => ({ generateMipmaps: true, minFilter: THREE.LinearMipmapLinearFilter, wrapS: wrap, wrapT: wrap, anisotropy });
const V = (x = 0, y = 0) => new THREE.Vector2(x, y);

export class Lens {
  /** What the page is drawn into. */
  readonly page: THREE.WebGLRenderTarget;
  /** The bend's uniforms: hole.ts says all of them, at every frame. */
  readonly u: Record<string, THREE.IUniform>;
  w = 0;
  h = 0;
  private readonly seen = target(16, 9);
  private readonly glow: THREE.WebGLRenderTarget[];
  private readonly threads: THREE.WebGLRenderTarget;
  private readonly sky: THREE.WebGLRenderTarget;
  private readonly gas: THREE.WebGLRenderTarget;
  private readonly light: THREE.DataTexture;
  private known = false;
  private readonly m: Record<'threads' | 'sky' | 'gas' | 'bend' | 'down' | 'up' | 'last', Pass>;
  private readonly quad: THREE.Mesh<THREE.PlaneGeometry, THREE.Material>;
  private readonly flat: THREE.Scene;
  private readonly eye = new THREE.Camera();

  constructor(
    private readonly renderer: THREE.WebGLRenderer,
    lite: boolean,
  ) {
    // (On a phone's small points two samples do, and are 17 MB less.)
    this.page = target(16, 9, { depthBuffer: true, samples: lite ? 2 : 4 });
    this.glow = Array.from({ length: lite ? 4 : 6 }, () => target(4, 4));
    this.threads = target(512, 512, { type: THREE.UnsignedByteType, ...tiled(THREE.RepeatWrapping, lite ? 4 : 16) });
    const sky = lite ? 1024 : 2048;
    this.sky = target(sky, sky, tiled(THREE.MirroredRepeatWrapping, lite ? 2 : 8));
    this.gas = target(512, 512, tiled(THREE.MirroredRepeatWrapping, 2));
    const cols = lite ? 256 : 512;
    this.light = new THREE.DataTexture(new Uint16Array(cols * ROWS * 2), cols, ROWS, THREE.RGFormat, THREE.HalfFloatType);
    this.light.magFilter = this.light.minFilter = THREE.LinearFilter;
    this.m = {
      threads: pass(THREADS, { uRes: V(512, 512) }),
      sky: pass(SKY, { uRes: V(sky, sky) }),
      gas: pass(GAS, { uRes: V(512, 512) }),
      bend: pass(BEND(lite), {
        tPage: this.page.texture, tSky: this.sky.texture, tGas: this.gas.texture, tThreads: this.threads.texture, tLight: this.light, tFilm: null,
        uRes: V(1, 1), uC: V(), uDrift: V(), uW: V(3, 3), uN: new THREE.Vector3(0, 1, 0.1), uX: new THREE.Vector3(-1, 0, 0), uY: new THREE.Vector3(0, 0, 1),
        uU: 1, uRs: 1, uK: 0, uKs: 14, uRout: 11, uTime: 0, uPitch: 2.4, uCells: 26, uCut: 0, uFeed: 0, uT: 0, uIn: 0, uGone: 0, uV: 10, uAll: 0, uHeat: 0, uCoil: 0, uShow: 0, uSpace: 1, uGain: 1, uBeam: 2.2, uSkyPx: sky, uFoot: 0, uEat: 0,
      }),
      down: pass(DOWN, { t: null, uPx: V(), uFirst: 0 }),
      up: pass(UP, { t: null, uPx: V(), uTo: V(), uK: 0.74 }),
      last: pass(LAST, { t: this.seen.texture, tGlow: this.glow[0].texture, uRes: V(), uBox: V(0, 1), uGlow: 0.12, uDark: 0 }),
    };
    Object.assign(this.m.up, { blending: THREE.CustomBlending, blendSrc: THREE.OneFactor, blendDst: THREE.OneFactor, transparent: true });
    this.u = this.m.bend.uniforms;
    this.quad = new THREE.Mesh<THREE.PlaneGeometry, THREE.Material>(new THREE.PlaneGeometry(2, 2), this.m.bend);
    this.quad.frustumCulled = false;
    this.flat = new THREE.Scene().add(this.quad);
  }

  /** Compiles what is in `of` for one target: another one makes another program of it. */
  compile(to: THREE.WebGLRenderTarget | null, of: THREE.Object3D, eye: THREE.Camera = this.eye, scene: THREE.Scene | null = null) {
    const { renderer } = this;
    renderer.setRenderTarget(to);
    const made = (scene ? renderer.compileAsync(of, eye, scene) : renderer.compileAsync(of, eye)).catch(() => {});
    renderer.setRenderTarget(null);
    return made;
  }

  *prepare() {
    const { m, light } = this;
    const inside = new THREE.Scene();
    for (const k of ['threads', 'sky', 'gas', 'bend', 'down', 'up'] as const) inside.add(new THREE.Mesh(this.quad.geometry, m[k]));
    yield this.compile(this.seen, inside);
    yield this.compile(null, new THREE.Mesh(this.quad.geometry, m.last));
    if (!this.known) {
      const half = light.image.data as Uint16Array;
      const rows = table(light.image.width);
      let step = rows.next();
      for (; !step.done; step = rows.next()) yield;
      step.value.forEach((x, i) => (half[i] = THREE.DataUtils.toHalfFloat(x)));
      light.needsUpdate = this.known = true;
      yield;
    }
    for (const k of ['threads', 'sky', 'gas'] as const) {
      this.paint(m[k], this[k]);
      yield;
    }
    // Once unseen and small: a program's first use is the dear one.
    for (const [i, k] of (['bend', 'down', 'up'] as const).entries()) {
      this.paint(m[k], this.glow[i]);
      yield;
    }
  }

  /** `res`: the canvas; `k`: how finely it is drawn, by that. */
  size(res: THREE.Vector2, k: number) {
    (this.m.last.uniforms.uRes.value as THREE.Vector2).copy(res);
    const [w, h] = [Math.max(2, Math.round(res.x * k)), Math.max(2, Math.round(res.y * k))];
    if (this.w === w && this.h === h) return;
    [this.w, this.h] = [w, h];
    this.u.uSkyPx.value = this.sky.width * k;
    (this.u.uRes.value as THREE.Vector2).set(w, h);
    this.page.setSize(w, h);
    this.seen.setSize(w, h);
    let [a, b] = [w, h];
    for (const g of this.glow) {
      a = Math.max(2, Math.round(a / 2));
      b = Math.max(2, Math.round(b / 2));
      g.setSize(a, b);
    }
  }

  private paint(material: THREE.Material, to: THREE.WebGLRenderTarget | null) {
    const { renderer } = this;
    this.quad.material = material;
    renderer.setRenderTarget(to);
    renderer.render(this.flat, this.eye);
    renderer.setRenderTarget(null);
  }

  /** The page's picture onto the canvas. `foot`, `tall`: the first screen's box, in parts of the canvas, up from its foot. */
  show(foot: number, tall: number, glows: number, dark: number) {
    const { bend, last } = this.m;
    this.paint(bend, this.seen);
    if (glows > 0) this.bloom();
    last.uniforms.uGlow.value = 0.12 * glows;
    last.uniforms.uDark.value = dark;
    (last.uniforms.uBox.value as THREE.Vector2).set(foot, tall);
    this.paint(last, null);
  }

  private bloom() {
    const { m: { down, up }, glow, renderer } = this;
    let from = this.seen;
    glow.forEach((g, i) => {
      down.uniforms.t.value = from.texture;
      (down.uniforms.uPx.value as THREE.Vector2).set(1 / from.width, 1 / from.height);
      down.uniforms.uFirst.value = i ? 0 : 1;
      this.paint(down, g);
      from = g;
    });
    renderer.autoClear = false;
    for (let i = glow.length - 1; i > 0; i--) {
      const [g, to] = [glow[i], glow[i - 1]];
      up.uniforms.t.value = g.texture;
      (up.uniforms.uPx.value as THREE.Vector2).set(1 / g.width, 1 / g.height);
      (up.uniforms.uTo.value as THREE.Vector2).set(1 / to.width, 1 / to.height);
      this.paint(up, to);
    }
    renderer.autoClear = true;
  }

  /** The pictures that are as large as the screen go: nobody needs them now. (Drawn into again, they come back.) */
  rest() {
    for (const t of [this.page, this.seen, ...this.glow]) t.dispose();
  }
  free() {
    this.rest();
    for (const t of [this.threads, this.sky, this.gas]) t.dispose();
  }
  dispose() {
    this.free();
    this.light.dispose();
    for (const m of Object.values(this.m)) m.dispose();
    this.quad.geometry.dispose();
  }
}
