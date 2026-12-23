// @ts-nocheck From our website's first screen (lib/film/happening.ts, checked and tested there with three's types, which OVS does not carry).
import type * as THREE from 'three';
import type { Act } from './act';
import type { Letters } from './letters';
import type { Strip } from './strip';
import type { Hand } from './swing';
import { longest } from './beat';

/** The screen in px, and in the scene's units: `u` of them to a px, `H` high, the name's middle at `cy`. */
export interface View { w: number; h: number; u: number; H: number; tall: boolean; cy: number }
export interface Block { x: number; y: number; w: number; h: number }
export interface Box { top: number; height: number }

/** What it gets of the page. */
export interface Stage {
  renderer: THREE.WebGLRenderer;
  /** Everything that stands on the page: what it adds, it takes out again (dispose). */
  scene: THREE.Scene;
  camera: THREE.PerspectiveCamera;
  /** The screen in the scene's units; how far off the eye is: `camera.position.z`. Kept up to date. */
  view: View;
  /** The canvas in its own pixels. Kept up to date. */
  res: THREE.Vector2;
  letters: Letters;
  strip: Strip;
  act: Act;
  suns: readonly { l: THREE.DirectionalLight; part: number }[];
  rim: THREE.DirectionalLight;
  glow: THREE.PointLight;
  /** What catches the shadows on the page's green. */
  shade: THREE.Mesh<THREE.PlaneGeometry, THREE.ShadowMaterial>;
  /** A phone or a tablet; a visitor who asked for less motion. */
  lite: boolean;
  still: boolean;
  /** The words of the first screen as they stand, all at once (it is measured now: not for every frame). */
  blocks(): Block[];
  /** The first screen's box as it is now, in the page's pixels (measured now too). */
  hero(): Box;
}

/** One frame. */
export interface Moment {
  /** Seconds since the last one, never more than 0.033; as they truly were, however many. */
  dt: number;
  raw: number;
  /** The page's clock: it stands while the visitor has stopped what moves by itself. `runs`: it goes. */
  time: number;
  runs: boolean;
  /** The pointer, from the screen's middle, in the scene's units; null: none, or it holds something. */
  hand: Hand | null;
  /** How much of a screen the page has gone on; how high it has gone up with that (scene units). */
  away: number;
  up: number;
  /** The first screen's box, in the page's pixels. */
  hero: Box;
}

export interface Happening {
  /**
   * Its programs and pictures, one small step to each turn (a promise is waited for): done in idle moments, or without a pause
   * once somebody waits for it. Asked for again after free().
   */
  prepare(): Iterable<unknown>;
  /** It is asked for, and not yet ready: the first answer, at once. Then `on` is true. */
  ask?(): void;
  /**
   * It begins, or, while it runs back, goes on from there. Answers when all of it is there, or when it was undone. Where the
   * stage is `still`, the next frame shows it finished.
   */
  start(from: { x: number; y: number }): Promise<void>;
  /** It runs back, `quick` times as long as it would of itself. Answers when all is as it was, or when it was started again. */
  undo(quick: number): Promise<void>;
  /** Whether there is anything of it: it is asked for, runs, stands, runs back, drips. */
  readonly on: boolean;
  /** It stays behind with the first screen when the page goes on. Else it is undone then, quickly, and ended out of sight. */
  readonly stays: boolean;
  step(m: Moment): void;
  /** The letters stand where they are in this frame. */
  after?(m: Moment): void;
  /**
   * Draws the page, on the canvas, as large as that is. False: the page is to draw itself. The lights, `shade.visible` and
   * `shadowMap.autoUpdate` may be changed: they are given back. What is its own shows only in the first screen's box (`hero`):
   * the canvas is over the whole window, and elsewhere stays as clear as the scene leaves it.
   */
  draw?(m: Moment): boolean;
  /** Whether what is behind this block of words is no longer the page's green: then they are white. */
  behind(b: Block): boolean;
  /** The screen, or the room on it, is another one: also while it is on, and whether or not it is. */
  layout(): void;
  /** All as it was, at once. */
  end(): void;
  /** Its textures go: the first screen is far. (Only while it is not on.) */
  free(): void;
  dispose(): void;
}
/** What each module of one has: `export const make: Make = (stage) => ...`. */
export type Make = (stage: Stage) => Happening;

/**
 * A copy of a material with more in its shaders, to be worn while something happens (Letters.wear, Strip.mesh.material). It is
 * lit, shadowed and fed as the one it is made of; compile it in prepare(), against the target and the scene it is drawn in.
 */
export function dressed<M extends THREE.Material>(of: M, name: string, change: (s: THREE.WebGLProgramParametersWithUniforms) => void): M {
  const m = of.clone() as M;
  m.onBeforeCompile = (s, renderer) => {
    of.onBeforeCompile(s, renderer);
    change(s);
  };
  m.customProgramCacheKey = () => name;
  return m;
}

/**
 * How finely something is to be drawn on this machine, 1 downwards to `least`: it looks at how long the frames take and goes
 * down before they are missed, at once when the first ones are slow, and never up again.
 */
export class Pace {
  scale = 1;
  private readonly last: number[] = [];
  constructor(
    private readonly least = 0.6,
    /** Frames that are looked at together, and the longest they may take, in seconds. */
    private readonly n = 10,
    private readonly most = 0.021,
  ) {}
  /** One more frame, so many seconds long; true: from now on it is drawn less finely. */
  frame(raw: number) {
    // (A tab that was away, a page that was stopped: no frame at all.)
    if (raw > 0.25) return false;
    this.last.push(raw);
    if (this.last.length < this.n) return false;
    // (The middle one: a single long frame, a garbage collection, says nothing.)
    const middle = this.last.sort((a, b) => a - b)[this.n >> 1];
    this.last.length = 0;
    if (middle <= longest(this.most) || this.scale <= this.least) return false;
    this.scale = Math.max(this.least, this.scale * Math.max(0.7, Math.sqrt(0.0167 / middle)));
    return true;
  }
}
