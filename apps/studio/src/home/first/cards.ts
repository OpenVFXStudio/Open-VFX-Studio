// @ts-nocheck From our website's first screen (lib/film/cards.ts, checked and tested there with three's types, which OVS does not carry).
// Title cards: what is typed, one letter to a frame, printed straight into a sheet of the film. A frame nothing is printed
// in is clear: a window.
import * as THREE from 'three';
import { GLYPHS, glyphPath } from './glyphs';
import { COLS, ROWS } from './strip';

const INK = '#0b0b0c';
const CREAM = '#f3efe2';
/** Ground and letter, in turn. */
const PAIRS = [['#ffd21e', INK], ['#e6402e', CREAM], ['#1f49c2', CREAM], [CREAM, INK], ['#ff8a1f', INK], [INK, CREAM]] as const;
const CELLS = COLS * ROWS;

export class Cards {
  readonly sheet: THREE.WebGLRenderTarget;
  private readonly w: number;
  private readonly h: number;
  private readonly pen: CanvasRenderingContext2D;
  private readonly mask: THREE.CanvasTexture;
  private readonly material: THREE.ShaderMaterial;
  private readonly quad: THREE.Mesh;
  private readonly scene: THREE.Scene;
  private readonly eye = new THREE.Camera();

  constructor(
    private readonly renderer: THREE.WebGLRenderer,
    lite: boolean,
  ) {
    [this.w, this.h] = lite ? [288, 162] : [512, 288];
    this.sheet = new THREE.WebGLRenderTarget(this.w * COLS, this.h * ROWS, { depthBuffer: false, generateMipmaps: true, minFilter: THREE.LinearMipmapLinearFilter, magFilter: THREE.LinearFilter, anisotropy: lite ? 4 : 8 });
    this.sheet.texture.colorSpace = THREE.NoColorSpace;
    this.sheet.scissorTest = true;
    this.pen = Object.assign(document.createElement('canvas'), { width: this.w, height: this.h }).getContext('2d')!;
    this.mask = new THREE.CanvasTexture(this.pen.canvas);
    this.mask.generateMipmaps = false;
    this.mask.minFilter = THREE.LinearFilter;
    this.material = new THREE.ShaderMaterial({
      depthTest: false,
      depthWrite: false,
      blending: THREE.NoBlending,
      uniforms: { uMask: { value: this.mask }, uBack: { value: new THREE.Color() }, uInk: { value: new THREE.Color() }, uSize: { value: 1 }, uOn: { value: 0 } },
      vertexShader: 'varying vec2 v; void main(){ v = uv; gl_Position = vec4(position.xy, 0.0, 1.0); }',
      fragmentShader: `varying vec2 v; uniform sampler2D uMask; uniform vec3 uBack, uInk; uniform float uSize, uOn;
        void main(){ vec2 q = (v - 0.5) / uSize + 0.5; float m = texture2D(uMask, clamp(q, 0.001, 0.999)).r * step(abs(q.x - 0.5), 0.5) * step(abs(q.y - 0.5), 0.5); gl_FragColor = uOn > 0.5 ? vec4(mix(uBack, uInk, m), 1.0) : vec4(0.0); }`,
    });
    this.quad = new THREE.Mesh(new THREE.PlaneGeometry(2, 2), this.material);
    this.quad.frustumCulled = false;
    this.scene = new THREE.Scene().add(this.quad);
    this.wipe();
  }

  /** All of it is clear. */
  wipe() {
    this.draw(0, 0, this.w * COLS, this.h * ROWS, false);
  }
  /** Nothing is typed any more: the sheet's memory goes back, until wipe(). */
  rest() {
    this.sheet.dispose();
  }
  /** Frame i is clear again. */
  clear(i: number) {
    this.frame(i, false);
  }

  /** Draws the letter that is to be printed; `turn`: which of the grounds it stands on. */
  ink(char: string, turn: number) {
    const { pen: g, w, h } = this;
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.fillStyle = '#000';
    g.fillRect(0, 0, w, h);
    g.fillStyle = '#fff';
    const up = char.toLocaleUpperCase('en');
    const glyph = GLYPHS[up.length === 1 ? up : char];
    if (glyph) {
      const s = h * 0.74;
      g.setTransform(s, 0, 0, s, (w - glyph.width * s) / 2, h * 0.13);
      g.fill(new Path2D(glyphPath(glyph)));
    } else {
      g.font = `900 ${Math.round(h * 0.8)}px Pretendard, 'Hiragino Sans', 'Yu Gothic', 'Microsoft YaHei', 'PingFang SC', system-ui, sans-serif`;
      g.textAlign = 'center';
      g.textBaseline = 'alphabetic';
      const b = g.measureText(char);
      g.fillText(char, w / 2, h / 2 + (b.actualBoundingBoxAscent - b.actualBoundingBoxDescent) / 2);
    }
    this.mask.needsUpdate = true;
    const pair = PAIRS[turn % PAIRS.length];
    // (The sheet holds the screen's colours as they are.)
    const set = (c: THREE.Color, hex: string) => {
      const n = parseInt(hex.slice(1), 16);
      c.setRGB(((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255, THREE.LinearSRGBColorSpace);
    };
    set(this.material.uniforms.uBack.value as THREE.Color, pair[0]);
    set(this.material.uniforms.uInk.value as THREE.Color, pair[1]);
  }

  /** Prints it into frame i, `size` times its own. */
  print(i: number, size = 1) {
    this.material.uniforms.uSize.value = size;
    this.frame(i, true);
  }

  private frame(i: number, on: boolean) {
    const n = ((i % CELLS) + CELLS) % CELLS;
    this.draw((n % COLS) * this.w, (ROWS - 1 - Math.floor(n / COLS)) * this.h, this.w, this.h, on);
  }
  private draw(x: number, y: number, w: number, h: number, on: boolean) {
    this.material.uniforms.uOn.value = on ? 1 : 0;
    this.sheet.viewport.set(x, y, w, h);
    this.sheet.scissor.set(x, y, w, h);
    this.renderer.setRenderTarget(this.sheet);
    this.renderer.render(this.scene, this.eye);
    this.renderer.setRenderTarget(null);
  }

  dispose() {
    this.sheet.dispose();
    this.mask.dispose();
    this.material.dispose();
    this.quad.geometry.dispose();
  }
}
