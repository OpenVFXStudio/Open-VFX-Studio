// @ts-nocheck From our website's first screen (lib/film/letters.ts, checked and tested there with three's types, which OVS does not carry).
// The name in solid letters: our own block capitals, cut deep, standing in front of the page. It is never away: the flat
// name of the page gets its depth where it stands. How they move is swing.ts's.
import * as THREE from 'three';
import { GAP, GLYPH, SPACE } from './letter-shapes';
import { Swing, WAYS, weigh, type Body, type Hand } from './swing';

export { WAYS };

export interface Letter extends Body {
  mesh: THREE.Mesh;
  /** How large its shape is drawn, and how deep. */
  scale: number;
  deep: number;
}

/** How deep they are cut, for a letter one high. (They stand as far out as they did; what is more goes back.) */
const DEPTH = 0.2;
/** Where its face is, before its middle. */
const FACE = 0.077;
/** Their sides are in the shade of the blue they stand in, so that a letter that turns is seen to. */
const SIDE = [0.42, 0.5, 0.6];
function shaded(geo: THREE.BufferGeometry) {
  const n = geo.attributes.normal;
  const c = new Float32Array(n.count * 3).fill(1);
  for (let i = 0; i < n.count; i++) if (Math.abs(n.getZ(i)) < 0.35) c.set(SIDE, i * 3);
  geo.setAttribute('color', new THREE.BufferAttribute(c, 3));
}

export class Letters extends Swing<Letter> {
  readonly group = new THREE.Group();
  /** 0: flat, 1: as deep as they are. */
  rise = 0;
  width = 1;
  height = 1;
  readonly material = new THREE.MeshStandardMaterial({ color: 0xf6f3e9, vertexColors: true, roughness: 0.62, envMapIntensity: 0.55 });

  /** What each is made of while something happens to it (happening.ts); null: what it always is. */
  private dress: ((l: Letter) => THREE.Material) | null = null;
  /** Answers what they wore until now, for one who only tries something on. */
  wear(dress: ((l: Letter) => THREE.Material) | null) {
    const was = this.dress;
    this.dress = dress;
    for (const l of this.all) l.mesh.material = dress?.(l) ?? this.material;
    return was;
  }
  /** How deep they are cut, by their common depth: what is more goes back, away from the eye. */
  depth = 1;

  /** `lite`: fewer corners in its round parts. */
  constructor(private readonly lite = false) {
    super();
  }

  /** Every letter that was cut, once for all the places it stands in. */
  private readonly shapes = new Map<string, THREE.BufferGeometry>();
  /** Cuts a letter, one high, round its own middle; in two pieces, so that the page can have its turn between them. */
  *cutting(c: string): Generator<void, THREE.BufferGeometry> {
    let geo = this.shapes.get(c);
    if (!geo) {
      const [w, shape] = GLYPH[c];
      geo = new THREE.ExtrudeGeometry(shape(), { depth: DEPTH, bevelEnabled: true, bevelThickness: 0.012, bevelSize: 0.008, bevelOffset: -0.008, bevelSegments: this.lite ? 2 : 4, curveSegments: this.lite ? 10 : 20 });
      yield;
      geo.translate(-w / 2, -0.5, 0.065 - DEPTH);
      shaded(geo);
      geo.computeBoundingSphere();
      this.shapes.set(c, geo);
    }
    return geo;
  }

  /** One letter; cut at once when it is not yet. */
  one(c: string): THREE.Mesh {
    const all = this.cutting(c);
    let step = all.next();
    while (!step.done) step = all.next();
    const mesh = new THREE.Mesh(step.value, this.material);
    mesh.castShadow = mesh.receiveShadow = true;
    return mesh;
  }

  /** Sets the lines, each as wide as `width`, one under another round the group's middle; answers the block's height. */
  set(lines: string[], width: number, gap: number): number {
    const old = this.all;
    this.clear();
    const sizes = lines.map((l) => [...l].reduce((w, c) => w + (c === ' ' ? SPACE : GLYPH[c][0] + GAP), -GAP));
    const hs = sizes.map((w) => width / w);
    const height = hs.reduce((a, b) => a + b, 0) + gap * (lines.length - 1);
    let y = height / 2;
    lines.forEach((l, row) => {
      const s = hs[row];
      let x = -width / 2;
      for (const c of l) {
        if (c === ' ') {
          x += SPACE * s;
          continue;
        }
        const [w] = GLYPH[c];
        const mesh = this.one(c);
        const i = this.all.length;
        this.all.push({ mesh, x: x + (w * s) / 2, y: y - s / 2, w: w * s, h: s, row, order: i, heavy: weigh(c), quiet: 0, scale: s, deep: hs[0], q: old[i]?.q ?? new Array<number>(WAYS).fill(0), v: old[i]?.v ?? new Array<number>(WAYS).fill(0) });
        this.group.add(mesh);
        x += (w + GAP) * s;
      }
      y -= s + gap;
    });
    if (this.dress) this.wear(this.dress);
    [this.width, this.height] = [width, height];
    return height;
  }

  /** (One that is not there cannot be struck.) */
  override at(x: number, y: number) {
    const l = super.at(x, y);
    return l?.mesh.visible ? l : undefined;
  }

  /** Goes on by dt, and stands them where they are. */
  override step(dt: number, hand: Hand | null) {
    super.step(dt, hand);
    for (const { mesh, q, x, y, scale, deep } of this.all) {
      mesh.scale.set(scale, scale, deep * Math.max(0.004, this.rise) * this.depth);
      // (Their faces stay where they are.)
      mesh.position.set(x + q[3], y + q[4], q[5] - (this.depth - 1) * FACE * deep);
      mesh.rotation.set(q[0], q[1], q[2]);
    }
  }

  private clear() {
    this.group.clear();
    this.all = [];
  }

  dispose() {
    this.clear();
    this.shapes.forEach((g) => g.dispose());
    this.material.dispose();
  }
}
