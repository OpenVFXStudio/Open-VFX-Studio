// @ts-nocheck From our website's first screen (lib/film/start.ts, checked and tested there with three's types, which OVS does not carry).
// What the engine needs before its first picture, made ahead: programs compiled beside the page's work instead of in its
// way, and the rest in pieces, between which the page has its turn.
import * as THREE from 'three';
import { turn } from './turn';

/** Compiles what is in `it` as it will be drawn into a target (`into`), and answers when each program can be used. */
export async function compiled(renderer: THREE.WebGLRenderer, it: THREE.Object3D, eye: THREE.Camera, into: THREE.WebGLRenderTarget | null, lit?: THREE.Scene) {
  const was = renderer.getRenderTarget();
  renderer.setRenderTarget(into);
  // (What it cannot compile it cannot draw either: that shows then.)
  const ready = renderer.compileAsync(it, eye, lit).catch(() => {});
  renderer.setRenderTarget(was);
  await ready;
}

/**
 * Asks the driver for each new program's uniforms and attributes, one program to a turn: the first picture would ask for all
 * of them at once, and wait each time.
 */
export async function asked(renderer: THREE.WebGLRenderer, done: Set<unknown>) {
  for (const program of [...(renderer.info.programs ?? [])]) {
    if (done.has(program)) continue;
    done.add(program);
    program.getUniforms();
    await turn();
    program.getAttributes();
    await turn();
  }
}

// ---------------------------------------------------------------- the room
/** What three's generator does inside, as of 0.187 (a unit test looks whether it is still so). */
interface Inside {
  _setSize(size: number): void;
  _allocateTarget(): THREE.WebGLCubeRenderTarget;
  _getSourceTarget(depth: boolean): THREE.WebGLCubeRenderTarget;
  _blur(to: THREE.WebGLCubeRenderTarget, sigma: number): void;
  _applyPMREM(to: THREE.WebGLCubeRenderTarget): void;
  _renderCube(to: THREE.WebGLCubeRenderTarget, lod: number, material: THREE.ShaderMaterial): void;
}
export const INSIDE = ['_setSize', '_allocateTarget', '_getSourceTarget', '_blur', '_applyPMREM', '_renderCube'] as const satisfies readonly (keyof Inside)[];

/**
 * The room that is seen in the film's gloss, softened for every roughness. Its texture is there at once, for the programs
 * that will read it; `fill` draws it: PMREMGenerator.fromScene in pieces, its programs compiled first.
 */
export class Room {
  private readonly maker: THREE.PMREMGenerator;
  private readonly target: THREE.WebGLCubeRenderTarget;
  private readonly steps: (() => void)[] = [];
  private readonly programs = new THREE.Group();

  constructor(
    private readonly renderer: THREE.WebGLRenderer,
    private readonly room: THREE.Scene,
    sigma: number,
  ) {
    this.maker = new THREE.PMREMGenerator(renderer);
    const maker = this.maker as unknown as Inside;
    maker._setSize(256);
    this.target = maker._allocateTarget();
    const source = maker._getSourceTarget(true);
    const eye = new THREE.CubeCamera(0.1, 100, source);
    this.steps.push(() => {
      // (Softened, its smaller sizes are made of the soft one.)
      source.texture.mipmapsAutoUpdate = sigma <= 0;
      eye.update(renderer, room);
      source.texture.mipmapsAutoUpdate = true;
    });
    // What it would draw is noted down, each with its numbers as they are at that moment.
    const draw = maker._renderCube.bind(maker);
    const box = new THREE.BoxGeometry();
    const seen = new Set<THREE.Material>();
    maker._renderCube = (to, lod, material) => {
      const numbers = Object.entries(material.uniforms).map(([k, u]) => [k, u.value] as const);
      this.steps.push(() => {
        for (const [k, v] of numbers) material.uniforms[k].value = v;
        draw(to, lod, material);
      });
      if (!seen.has(material)) this.programs.add(new THREE.Mesh(box, material));
      seen.add(material);
    };
    if (sigma > 0) maker._blur(this.target, sigma);
    maker._applyPMREM(this.target);
  }

  get texture() {
    return this.target.texture;
  }

  /** `alive`: whether it is still wanted. */
  async fill(alive: () => boolean) {
    const { renderer, room, programs, target, steps } = this;
    const eye = new THREE.PerspectiveCamera();
    await Promise.all([compiled(renderer, room, eye, target), compiled(renderer, programs, eye, target)]);
    for (const step of steps) {
      await turn();
      if (!alive()) return;
      step();
    }
    this.maker.dispose();
    room.traverse((o) => o instanceof THREE.Mesh && (o.geometry.dispose(), (o.material as THREE.Material).dispose()));
  }

  dispose() {
    this.target.dispose();
  }
}

// ---------------------------------------------------------------- the shadows
/**
 * What a scene's shadows are drawn with, as things that can be compiled. WebGLShadowMap keeps its materials to itself, so it
 * goes through its pass once and what it would draw is only noted down. Its maps are made with that too, and it has told
 * every material that shadows are of another kind now: so before the scene is compiled.
 */
export function shadows(renderer: THREE.WebGLRenderer, lights: THREE.Light[], scene: THREE.Scene, eye: THREE.Camera): THREE.Group {
  const all = new THREE.Group();
  const seen = new Set<string>();
  const draw = renderer.renderBufferDirect;
  renderer.renderBufferDirect = (_eye, _scene, geometry, material) => {
    // (The two that soften are the same for every light, with other numbers in them: each as it is now.)
    const key = material.uuid + JSON.stringify(material.defines);
    if (seen.has(key)) return;
    seen.add(key);
    const { defines, vertexShader, fragmentShader } = material as THREE.ShaderMaterial;
    all.add(new THREE.Mesh(geometry, material instanceof THREE.ShaderMaterial ? new THREE.ShaderMaterial({ defines: { ...defines }, vertexShader, fragmentShader }) : material));
  };
  try {
    scene.updateMatrixWorld();
    eye.updateMatrixWorld();
    renderer.shadowMap.render(lights, scene, eye);
  } finally {
    renderer.renderBufferDirect = draw;
  }
  return all;
}
