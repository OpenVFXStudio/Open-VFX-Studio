// @ts-nocheck From our website's first screen (lib/film/flood/nets.ts, checked and tested there with three's types, which OVS does not carry).
// The nets of light on what lies under moving water, as they really come about: a grid of light falls through a sheet of
// waves, is bent by its slopes, and lands crowded or thin. How crowded is how bright. The waves fit the tile, so it repeats.
import * as THREE from 'three';

/** Whole waves across the tile and up it. */
const WAVES = [[2, 1], [-1, 3], [3, -2], [-3, -1], [1, -4], [4, 2], [-4, 3], [-2, -5], [5, -1], [3, 5], [-6, 1], [6, -4], [-5, -5], [1, 7], [-7, 4], [8, 1], [4, 9], [-9, 5], [10, -3], [-2, -11]];
/** What falls in from the neighbouring tiles. */
const MORE = 0.16;

export class Nets {
  readonly target: THREE.WebGLRenderTarget;
  readonly scene = new THREE.Scene();
  private readonly mesh: THREE.Mesh<THREE.InstancedBufferGeometry, THREE.ShaderMaterial>;
  private readonly t = { value: 0 };
  private readonly eye = new THREE.Camera();

  constructor(lite: boolean) {
    const n = lite ? 72 : 150;
    const g = new THREE.InstancedBufferGeometry();
    const p: number[] = [];
    const idx: number[] = [];
    for (let j = 0; j <= n; j++) for (let i = 0; i <= n; i++) p.push(-MORE + (1 + 2 * MORE) * (i / n), -MORE + (1 + 2 * MORE) * (j / n), 0);
    for (let j = 0; j < n; j++)
      for (let i = 0; i < n; i++) {
        const a = j * (n + 1) + i;
        idx.push(a, a + 1, a + n + 1, a + 1, a + n + 2, a + n + 1);
      }
    g.setAttribute('position', new THREE.Float32BufferAttribute(p, 3));
    // Once in each colour.
    g.setAttribute('ink', new THREE.InstancedBufferAttribute(new Float32Array([1, 0, 0, 0, 1, 0, 0, 0, 1]), 3));
    g.setIndex(idx);
    g.instanceCount = 3;
    const size = lite ? 256 : 512;
    this.target = new THREE.WebGLRenderTarget(size, size, { depthBuffer: false, generateMipmaps: true, minFilter: THREE.LinearMipmapLinearFilter, magFilter: THREE.LinearFilter, wrapS: THREE.RepeatWrapping, wrapT: THREE.RepeatWrapping, anisotropy: lite ? 1 : 4, colorSpace: THREE.NoColorSpace });
    const sum = WAVES.map(([a, b], i) => {
      const k = Math.hypot(a, b);
      const amp = (0.0040 / Math.pow(k, 1.45)).toFixed(6);
      return `f = 6.2831853 * dot(vec2(${a}.0, ${b}.0), p) + ${(1.15 * Math.sqrt(k)).toFixed(3)} * uT + ${(i * 2.399).toFixed(3)}; g += vec2(${a}.0, ${b}.0) * (-6.2831853 * ${amp} * sin(f));`;
    }).join('\n');
    this.mesh = new THREE.Mesh(g, new THREE.ShaderMaterial({
      uniforms: { uT: this.t, uSize: { value: size } }, depthTest: false, depthWrite: false, side: THREE.DoubleSide, blending: THREE.CustomBlending, blendSrc: THREE.OneFactor, blendDst: THREE.OneFactor, blendEquation: THREE.AddEquation,
      vertexShader: `attribute vec3 ink; uniform float uT; varying vec2 vO; varying vec3 vI;
        void main(){ vec2 p = position.xy, g = vec2(0.0); float f; ${sum}
          // (Blue is bent a little more than red.)
          vO = p; vI = ink; vec2 q = p - g * dot(ink, vec3(0.965, 1.0, 1.035)); gl_Position = vec4(q * 2.0 - 1.0, 0.0, 1.0); }`,
      fragmentShader: `precision highp float; varying vec2 vO; varying vec3 vI; uniform float uSize;
        void main(){ vec2 a = dFdx(vO), b = dFdy(vO); gl_FragColor = vec4(vI * min(3.0, abs(a.x * b.y - a.y * b.x) * uSize * uSize) * 0.25, 1.0); }`,
    }));
    this.mesh.frustumCulled = false;
    this.scene.add(this.mesh);
  }

  draw(renderer: THREE.WebGLRenderer, t: number) {
    this.t.value = t;
    const was = renderer.getRenderTarget();
    renderer.setRenderTarget(this.target);
    renderer.render(this.scene, this.eye);
    renderer.setRenderTarget(was);
  }

  dispose() {
    this.mesh.geometry.dispose();
    this.mesh.material.dispose();
    this.target.dispose();
  }
}
