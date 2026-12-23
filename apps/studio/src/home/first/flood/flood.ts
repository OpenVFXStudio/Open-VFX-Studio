// @ts-nocheck From our website's first screen (lib/film/flood/flood.ts, checked and tested there with three's types, which OVS does not carry).
// "Flood it." The page is a glass tank: water bursts in at its foot, rises past the name, and then there is no wall behind it
// any more, only sea; and a whale goes by in it, its eye by the gap in the name. All that happens while it rises hangs on one
// clock (T), so that Undo is that clock run back. This file puts the parts together; each is a file of its own beside it.
//
// All of it is worked out as if the page had not gone on: `up` is taken off what comes in, and put on again where it is drawn
// (uUp in sea.ts). So what stands in the water is seen exactly where the page would draw it.
import * as THREE from 'three';
import { dressed, Pace, type Block, type Happening, type Make, type Moment, type Stage } from '../happening';
import type { Letter } from '../letters';
import type { Hand } from '../swing';
import { Air, type Point } from './air';
import { Current } from './current';
import { Drift, type Loop } from './drift';
import { Drops } from './drops';
import { Glass, HANDS } from './glass';
import { Nets } from './nets';
import { Cast, type Pass, type Stage as Room } from './pass';
import { seaUniforms, soaked } from './sea';
import { between, clamp, lerp, ss, type Vec } from './sums';
import { aside, slowness, softness, sway } from './sway';
import { Swim } from './swim';
import { bubbles, motes, spray, surface, wall } from './tank';
import { drop, END, FILLS, GLASS, IN, OVER, Water } from './water';
import { Whale } from './whale';

/** One picture stands for all of it: the eye, in the room the letters make for it; on a tall screen all of the whale. */
const STILL = { wide: 8.1, tall: 6.8 };
/** How fast its clock runs back. */
const BACK = 2.5;
/** So long the last of it drips, in seconds. */
const DRIPS = 1.45;
/** How the page is lit in the deep: from high up, and its edges from behind. */
const LIGHT = { k: 2.5, at: new THREE.Vector3(-3.4, 16.5, 16), rim: new THREE.Color(0xd8fbff), r: 3.4, from: new THREE.Vector3(-3, 10, 4), env: 0.8 };
/** How much more the film's pictures shine there; and what of that lies on top of the water's light. */
const GLOW = 1.15;
const SHINES = 'gl_FragColor.rgb += gCell * 0.85 * inn * uSea.y;';
/** Nobody has seen it for so long (ms): what was under way is over; its pictures are given back. */
const LEFT = 700;
const FAR = 4000;
const chance = Math.random;
const rnd = between(chance);

export class Flood implements Happening {
  readonly stays = true;

  /** There is water, or it still drips. */
  private wet = false;
  /** 0 a tank, 1 the sea; how far the letters are under. */
  private deep = 0;
  private sunk = 0;
  /** How far it is made ready. 1: the drops, that answer the click at once; 2: all of the rise; 3: the deep, with the whale. */
  private made = 0;

  /** The clock of the rise; which way it goes (1 it rises, 0 it stands, -1 it runs back); the sea's own life. */
  private T = 0;
  private way = 0;
  private life = 0;
  /** Seconds since it was gone, while things still drip; -1: it is not. */
  private dry = -1;
  /** Seconds since it was asked for, until it comes. */
  private eve = 0;
  /** How many times as fast as of itself it is to run back; how fast it has come to run. */
  private haste = 1;
  private pace = 0;
  private there: (() => void) | null = null;
  private gone: (() => void) | null = null;

  private readonly group = new THREE.Group();
  private readonly sea = seaUniforms();
  private readonly nets: Nets;
  private readonly drops: Drops;
  private readonly water: Water;
  private readonly air: Air;
  private readonly current = new Current();
  private readonly drift: Drift;
  private readonly loop: Loop;
  private readonly medium = { stiff: 1, lost: 1 };
  private readonly swim: Swim;
  private readonly whale: Whale;
  private readonly line: THREE.DataTexture;
  private readonly target = new THREE.WebGLRenderTarget(16, 9, { type: THREE.HalfFloatType, samples: 4, minFilter: THREE.LinearFilter, magFilter: THREE.LinearFilter });
  private readonly mask = new THREE.WebGLRenderTarget(512, 256, { depthBuffer: false, colorSpace: THREE.NoColorSpace });
  private readonly wall;
  private readonly surface;
  private readonly spray;
  private readonly bubbles;
  private readonly motes;
  private readonly glass: Glass;
  /** What the letters and the film are made of in it. */
  private readonly stone: THREE.MeshStandardMaterial;
  private readonly film: THREE.MeshPhysicalMaterial;

  /** How far off the eye is; how wide and high the picture is at the name; how high the first screen is, by the window. */
  private eye = 21;
  private W = 16;
  private H = 9;
  private share = 1;
  private laid = '';
  private up = 0;
  private readonly finer = new Pace(0.5);
  private fine = 0;
  /** The tank: half its width; the first screen's top and foot, at its glass; its floor. */
  private half = 8;
  private top = 4;
  private low = -4;
  private floor = -5;
  /** How far its face goes on up once it is over the top. */
  private sink = 2;
  /** What a pass is laid in; `gap`: the gap in the name that the eye goes by. */
  private room: Omit<Room, 'm' | 'n'> = { gap: [0, 0], L: 32, eye: 21, W: 16, H: 9 };
  private cast = new Cast(false);
  private pass: Pass | null = null;
  private readonly struck = new Set<Letter>();
  /** How much the whale is here, how far the water lets it be, how much room the letters make. */
  private here = 0;
  private calm = 1;
  private part = 0;
  private odd = 0;
  private readonly hand = { x: 0, y: 0, vx: 0, vy: 0 };
  private readonly trail: [x: number, y: number, vx: number, vy: number, k: number][] = [];
  private seen = 0;
  private watch: ReturnType<typeof setInterval> | undefined;
  private dead = false;

  constructor(private readonly s: Stage) {
    const { lite, letters, strip, act } = s;
    const { sea } = this;
    this.nets = new Nets(lite);
    sea.uCaus.value = this.nets.target.texture;
    const n = lite ? 64 : 384;
    this.line = new THREE.DataTexture(new Uint16Array(n * 4), n, 1, THREE.RGBAFormat, THREE.HalfFloatType);
    this.line.minFilter = this.line.magFilter = THREE.LinearFilter;
    sea.uLine.value = this.line;
    this.drops = new Drops(lite ? 560 : 3600);
    this.water = new Water(n, lite, { throw: this.fling, strike: this.splash });
    this.air = new Air(lite ? 220 : 1200, lite);
    this.swim = new Swim(lite ? 18 : 32, lite ? -2.6 : -3.4);
    this.current.wake = this.swim;
    const { n: joints, R } = act.rope;
    this.drift = new Drift(joints, lite, this.flow, this.over);
    this.loop = { R, t: new Float32Array(joints), A: 1, B: 1, Z: 1, up: false, length: 1 };
    this.whale = new Whale(lite, sea, this.swim);
    this.wall = wall(sea, lite);
    this.surface = surface(sea, lite, this.mask.texture);
    this.spray = spray(sea, this.drops);
    this.bubbles = bubbles(sea, this.air);
    this.motes = motes(sea, lite, this.bubbles.pix);
    this.glass = new Glass(sea, this.target.texture, lite);
    this.stone = dressed(letters.material, `flood ${lite}`, soaked(sea, lite));
    this.film = dressed(strip.material, `flood film ${lite}`, soaked(sea, lite, SHINES));
    this.group.add(this.whale.mesh, this.wall.mesh, this.surface.mesh, this.spray.mesh, this.bubbles.points, this.motes.points);
    this.show();
    this.group.visible = false;
    s.scene.add(this.group);
  }

  get on() {
    return this.wet || this.eve > 0;
  }

  private readonly fling = (x: number, y: number, z: number, vx: number, vy: number, vz: number, r: number, clock = this.T) => this.drops.throw(x, y, z, vx, vy, vz, r, clock);
  private readonly flow = (x: number, y: number, z: number, t: number, out: Vec) => this.current.at(x, y, z, t, out);
  private readonly over = (x: number) => this.water.at(x);
  /** How high the water stands where one sees it at x, y (its face leans). */
  private at(x: number, y: number) {
    const lean = this.sea.uLean.value;
    return this.water.at(x + lean.x * (y - lean.y));
  }

  // ---------------------------------------------------------------- sizes
  layout() {
    this.lay();
    if (this.wet) this.size();
  }
  /** The window has another size, or the first screen has: the tank is as wide as the one and as deep as the other. */
  private lay() {
    const { sea, glass, s } = this;
    const { view, letters, strip } = s;
    const { H, tall, cy } = view;
    const [eye, W] = [s.camera.position.z, view.w * view.u];
    const share = s.hero().height / view.h || 1;
    const now = [eye, W, H, cy, letters.width, strip.loop.B, share].map((x) => x.toFixed(3)).join();
    if (now === this.laid) return;
    const turned = this.laid !== '' && tall !== this.loop.up;
    Object.assign(this, { laid: now, eye, W, H, share });
    const near = (eye - GLASS) / eye;
    this.half = (W / 2) * near * 1.06;
    this.top = (H / 2) * near;
    this.low = H * (0.5 - share) * near;
    this.floor = this.low - 0.7;
    this.sink = Math.max(1.4, H * 0.36);
    sea.uTank.value.set(-this.half, 1 / (2 * this.half), GLASS, this.floor);
    sea.uHalf.value.set(W / 2 / eye, H / 2 / eye);
    glass.u.uPer.value.set(1 / (W * near), 1 / (H * near));
    this.motes.span.value.set(W * 1.75, H * 1.75, 34);
    this.wall.roof.value = H * 0.5 + 5.5;
    const { all } = letters;
    this.water.size({ half: this.half, floor: this.floor, full: this.top + 0.75 - this.floor }, all.map((l) => ({ x: l.x, y: cy + l.y, w: l.w, h: l.h })));
    this.flat();
    this.edges();
    const { A, B, Z, up } = strip.loop;
    Object.assign(this.loop, { A, B, Z, up, length: strip.length });
    this.loop.t.forEach((_, i, t) => (t[i] = strip.rest.t[(i * strip.N) / t.length]));
    // The gap in the name that the eye goes by: between the words; on a tall screen beside the foot of the V.
    const [p, q] = [all[3], all[4]];
    const gap: [number, number] = tall ? [q.x + q.w * 0.46, cy + q.y - q.h * 0.22] : [(p.x + p.w / 2 + q.x - q.w / 2) / 2, cy + p.y + 0.1];
    this.room = { gap, L: this.swim.length, eye, W, H };
    if (this.pass && !turned) return;
    this.pass = null;
    this.cast = new Cast(tall, chance, this.life);
  }
  /** The name, flat, for the water to show. */
  private flat() {
    const { renderer, letters, view } = this.s;
    const [w, h] = [letters.width + 0.4, letters.height + 0.4];
    this.surface.box.value.set(0, view.cy, w, h);
    const eye = new THREE.OrthographicCamera(-w / 2, w / 2, h / 2, -h / 2, 0.1, 50);
    eye.position.z = 10;
    const white = new THREE.MeshBasicMaterial({ color: 0xffffff });
    const scene = new THREE.Scene();
    for (const l of letters.all) {
      const one = new THREE.Mesh(l.mesh.geometry, white);
      one.position.set(l.x, l.y, 0);
      one.scale.setScalar(l.scale);
      scene.add(one);
    }
    const was = renderer.getRenderTarget();
    renderer.setRenderTarget(this.mask);
    renderer.clear();
    renderer.render(scene, eye);
    renderer.setRenderTarget(was);
    white.dispose();
  }
  /** Points along the letters' edges, for air to cling to. */
  private edges() {
    const { letters, lite, view } = this.s;
    const points: Point[] = [];
    const down: boolean[] = [];
    for (const l of letters.all) {
      const { position: p, normal: n } = l.mesh.geometry.attributes;
      const every = Math.max(1, Math.floor(p.count / (lite ? 120 : 460)));
      for (let i = 0; i < p.count; i += every) {
        if (Math.abs(n.getZ(i)) > 0.4) continue;
        points.push([l.x + p.getX(i) * l.scale, view.cy + l.y + p.getY(i) * l.scale, p.getZ(i) * l.deep]);
        down.push(n.getY(i) < -0.8);
      }
    }
    this.air.stand(points, (i) => down[i]);
  }
  /** How finely it is drawn: a phone draws the deep, where all is soft, with half the points; a slow machine all of it with fewer. */
  private get wants() {
    return this.finer.scale * (this.s.lite && this.T > OVER + 0.7 ? 0.71 : 1);
  }
  private size() {
    const { res, camera } = this.s;
    this.fine = this.wants;
    const h = Math.round(res.y * this.fine);
    this.target.setSize(Math.round(res.x * this.fine), h);
    this.glass.u.uRes.value.copy(res);
    this.bubbles.pix.value = h / 2 / Math.tan((camera.fov * Math.PI) / 360);
  }

  // ---------------------------------------------------------------- asked for, begun, undone
  /** It has been asked for: at once the name trembles, and at the foot the first of it breaks in. */
  ask() {
    if (this.on || this.s.still) return;
    this.lay();
    this.eve = 1e-3;
    this.drops.clear();
    this.sea.uLean.value.x = 0;
    const a = this.line.image.data as Uint16Array;
    for (let i = 0; i < a.length; i += 4) a[i] = THREE.DataUtils.toHalfFloat(this.floor - 1);
    this.line.needsUpdate = true;
  }
  private dread(dt: number) {
    if (!this.eve) return;
    const e = (this.eve += dt);
    // (Nobody waits for ever.)
    if (e > 9) this.eve = 0;
    const { letters, lite } = this.s;
    const k = Math.min(1, 0.45 + e * 0.8) * dt;
    letters.asleep = false;
    for (const { v } of letters.all) {
      v[0] += rnd(1, -1) * 42 * k;
      v[2] += rnd(1, -1) * 26 * k;
      v[4] += rnd(1, -1) * 40 * k;
    }
    // Jets at the foot, on the right, higher and higher.
    [0.93, 0.62, 0.78].forEach((x, i) => {
      if (e < 0.02 + i * 0.16) return;
      const beat = 0.6 + 0.4 * Math.sin(e * (17 + i * 5) + i);
      for (let c = lite ? 2 : 7; c > 0; c--) this.fling(x * this.half + rnd(0.1, -0.1), this.low - 0.05, rnd(1.6, 0.2), rnd(0.9, -2.4), (rnd(9.5, 5) + Math.min(3, e * 3)) * beat, rnd(0.6, -0.6), drop(chance), e - rnd(dt));
    });
    this.spray.clock.value = e;
    this.spray.renew();
    this.group.visible = this.spray.mesh.visible = this.made > 0 && this.eve > 0;
  }

  start() {
    this.answer();
    if (!this.wet || this.dry >= 0) this.begin();
    else if (this.way < 0) this.again();
    if (!this.way) return Promise.resolve();
    return new Promise<void>((done) => (this.there = done));
  }
  private begin() {
    const { s, water, drops, air } = this;
    const { letters, act, view } = s;
    if (this.wet) this.end();
    this.lay();
    drops.begin(this.eve);
    this.eve = 0;
    this.wet = true;
    this.T = this.life = this.pace = this.deep = this.sunk = 0;
    this.way = this.calm = 1;
    this.dry = -1;
    water.reset();
    air.reset();
    this.pass = null;
    this.cast = new Cast(view.tall, chance);
    this.size();
    act.shake(0.6);
    letters.wear(() => this.stone);
    this.group.visible = false;
    // (It stays with the first screen when the page goes on: its pictures go then, and are made anew if anybody comes back.)
    this.seen = performance.now();
    this.watch = setInterval(() => {
      if (!document.hidden && performance.now() - this.seen > FAR) this.forget();
    }, 2000);
    if (s.still) [this.T, this.way, this.life] = [END, 0, view.tall ? STILL.tall : STILL.wide];
  }
  /** It was running back, and comes again from where it is. */
  private again() {
    const { T } = this;
    this.way = 1;
    if (T < FILLS) {
      this.water.resume(T);
      this.drops.forget(T);
      this.air.again(this.over);
    }
    if (T > 2.4) return;
    // (Nothing was to be seen of the whale: its first time comes again.)
    this.life = Math.min(this.life, T);
    this.pass = null;
    this.cast = new Cast(this.s.view.tall, chance);
  }

  undo(quick: number) {
    this.answer();
    this.eve = 0;
    if (!this.wet || this.s.still) {
      this.end();
      return Promise.resolve();
    }
    this.haste = 1 / quick;
    if (this.way >= 0 && this.dry < 0) {
      this.drops.forget();
      this.way = -1;
      this.pace = 0;
    }
    // (Undone by hand it is over when the last of it is out, and drips a second longer. Whatever comes next waits for that too.)
    if (this.dry >= 0 && quick >= 1) return Promise.resolve();
    return new Promise<void>((done) => (this.gone = done));
  }
  /** Whoever waits for it to be there, or to be gone, waits no longer. */
  private answer() {
    const { there, gone } = this;
    this.there = this.gone = null;
    there?.();
    gone?.();
  }

  end() {
    const { sea, glass } = this;
    const { letters, act } = this.s;
    this.group.visible = this.wet = false;
    this.way = this.T = this.eve = this.deep = this.sunk = this.part = this.here = 0;
    this.dry = -1;
    clearInterval(this.watch);
    this.show();
    sea.uSea.value.set(0, 0, 0, 0);
    sea.uWetness.value = sea.uMood.value = sea.uLean.value.x = sea.uShadeB.value.x = glass.u.uWipe.value.z = 0;
    glass.u.uInk.value.set(0, 0, 0);
    this.swim.away();
    letters.wear(null);
    letters.medium = null;
    for (const l of letters.all) letters.force(l, 'flood', null);
    act.rope.medium = null;
    act.takeBack();
    // (As large as the screen: what happens next needs the room.)
    this.target.dispose();
    this.answer();
  }
  /** What there is to be seen of it. */
  private show() {
    const { wet } = this;
    const full = wet && this.dry < 0;
    this.wall.mesh.visible = wet;
    this.surface.mesh.visible = full;
    this.spray.mesh.visible = wet && (!full || this.T < OVER + 1.4);
    this.bubbles.points.visible = wet && this.air.count > 0;
    this.motes.points.visible = full && this.deep > 0 && this.made > 2;
    this.whale.mesh.visible = full && this.here > 0.004;
  }

  behind({ x, y }: Pick<Block, 'x' | 'y'>) {
    if (!this.wet || this.dry >= 0) return false;
    if (this.s.still) return true;
    // (Seen through the glass, which stands nearer to us than the name.)
    const near = GLASS / this.eye;
    const high = lerp(this.H * (0.5 - (1 - y) * this.share), -this.up, near);
    return this.at((x - 0.5) * this.W * (1 - near), high) > high;
  }

  /** A letter is struck by the line as it rises, and water shoots up at its sides. */
  private readonly splash = (i: number, up: number) => {
    const { letters, lite, view } = this.s;
    const l = letters.all[i];
    letters.strike(l.x, l.y - l.h * 0.4, rnd(1, -1) * 2.2, 3 + up, -2 - rnd(3), 0.7);
    const foot = view.cy + l.y - l.h / 2;
    for (let k = lite ? 10 : 46; k > 0; k--) {
      const side = chance() < 0.5 ? -1 : 1;
      this.fling(l.x + side * (l.w / 2 + rnd(0.09)), foot + rnd(0.1), rnd(1.1, -0.6), side * rnd(1.6, -0.8), rnd(8.6, 2.4), rnd(2.4, -0.6), drop(chance));
    }
  };

  // ---------------------------------------------------------------- every frame
  step({ dt, raw, runs, hand: page, up, hero, away }: Moment) {
    const { s, sea, water, air } = this;
    const { lite, still, act, letters, view } = s;
    this.up = sea.uUp.value = up;
    const share = hero.height / view.h;
    this.glass.u.uHero.value.set(1 - (hero.top + hero.height) / view.h, share);
    if (Math.abs(share - this.share) > 0.004) this.lay();
    if (this.made < 3) this.tend();
    if (!this.wet) return this.dread(dt);
    const now = performance.now();
    const left = now - this.seen > LEFT;
    this.seen = now;
    if (left && this.way) this.catchUp();
    if (!this.wet) return;
    if (!still) this.finer.frame(raw);

    const hand = page && Object.assign(this.hand, { x: page.x, y: page.y - up, vx: page.vx, vy: page.vy });
    this.current.hand = hand;
    // (Stopped by the visitor, it still comes when it is asked for, as far as its best picture; there it stands.)
    const goes = !still && (runs || this.way !== 0 || this.life < (view.tall ? STILL.tall : STILL.wide));
    if (goes) this.life += dt;
    if (this.way > 0) {
      if (this.T < FILLS) water.fill(dt, this.T);
      this.T = Math.min(END, this.T + dt);
      if (this.T >= END) this.arrived();
    } else if (this.way < 0) {
      // Back: slowly off, fast in the middle, and the last of it is sucked out at the foot.
      this.pace = lerp(this.pace, BACK * this.haste, 1 - Math.exp(-dt * 5));
      this.T = Math.max(0, this.T - dt * this.pace * (1 + 0.45 * ss(OVER, END, this.T)));
      water.recall(this.T);
      if (this.T <= 0) this.drip();
    } else if (this.dry < 0) water.stand(dt);
    if (this.dry >= 0) {
      this.dry += dt * (this.haste > 1 ? this.haste * 1.4 : 1);
      water.empty();
      if (this.dry > DRIPS) return this.end();
    }
    const wet = this.dry < 0;
    const { T } = this;
    sea.uWetness.value = wet ? (this.way < 0 ? 1 : 0) : 1 - ss(0.1, 1.25, this.dry);
    this.spray.clock.value = wet ? T : 100 + this.dry;
    this.drawn(this.sink * ss(OVER - 0.1, END, T));
    this.deep = wet ? ss(2.35, 5, T) : 0;
    this.sunk = wet ? ss(IN + 0.5, OVER + 0.2, T) : 0;
    sea.uSea.value.set(1, this.deep, this.life, wet ? (1 - ss(OVER - 0.6, OVER + 1, T)) * ss(0, 0.4, T) : 0);
    sea.uLean.value.set(wet ? water.tilt * (1 - ss(2.7, 3.5, T)) : 0, this.floor + 0.35 * water.h[water.n >> 1]);
    this.goBy(goes ? dt : 0, hand);
    if (wet && goes) {
      if (this.way >= 0) this.breathe(dt);
      if (air.step(dt, this.life, this.flow, this.over, this.top)) this.bubbles.renew();
    }
    if (this.spray.mesh.visible) this.spray.renew();
    this.wake(dt, hand);
    if (still) {
      if (!view.tall) for (const l of letters.all) letters.force(l, 'flood', [0, 0, 0, aside(l.x, l.y + view.cy, this.room.gap), 0, 0]);
    } else {
      const { medium } = this;
      [medium.stiff, medium.lost] = [softness(this.sunk), slowness(this.sunk)];
      letters.medium = this.sunk > 0 ? medium : null;
      sway(letters.all, dt, this.life, this.sunk, view.cy, this.flow, this.part, this.room.gap);
      // (As long as the page has not taken the film along.)
      if (!act.lent && away < 0.18) act.lend(lite ? 'sparely' : 'swings');
      this.hang(dt, wet ? ss(2.7, 4.6, T) : 0);
    }
    this.show();
    this.inked(dt);
    if (this.fine !== this.wants) this.size();
  }
  /** The film hangs in it, so far off its place. */
  private hang(dt: number, adrift: number) {
    const { drift, sunk, life, loop, pass } = this;
    const { act, view } = this.s;
    Object.assign(drift, { loose: sunk, adrift, life, up: view.cy });
    drift.wander(dt, loop, pass);
    act.rope.medium = sunk > 0 ? drift : null;
  }

  /** All of it is there. */
  private arrived() {
    this.way = 0;
    this.answer();
  }
  /** Nobody has seen it for a while (the page had gone on): what was under way is over. */
  private catchUp() {
    if (this.way < 0) return this.end();
    for (; this.T < FILLS; this.T += 1 / 30) this.water.fill(1 / 30, this.T);
    this.T = END;
    this.life = Math.max(this.life, END);
    this.arrived();
  }

  /** Where words are read it is darker: at the field, the headline, the top, each when the water has come to it. */
  private inked(dt: number) {
    const { still, view } = this.s;
    const ink = this.glass.u.uInk.value;
    const over = (x: number, y: number) => this.behind({ x, y });
    const say = view.tall ? 0.35 : 0.24;
    const to = (is: boolean, was: number) => (still ? Number(is) : clamp(was + (is ? 7 : -7) * dt, 0, 1));
    ink.set(to(over(0.84, 0.13), ink.x), to(over(0.16, say) && over(0.3, say), ink.y), to(over(0.75, 0.97) && over(0.04, 0.97), ink.z));
  }

  /** The line goes to the shaders: height, foam, how it streams. */
  private drawn(over: number) {
    const { water } = this;
    water.draw(over);
    const a = this.line.image.data as Uint16Array;
    const half = THREE.DataUtils.toHalfFloat;
    for (let i = 0; i < water.n; i++) {
      a[i * 4] = half(water.line[i]);
      a[i * 4 + 1] = half(water.foam[i]);
      a[i * 4 + 2] = half(water.v[i]);
    }
    this.line.needsUpdate = true;
  }

  /** The last of it is out: it drips from the letters. */
  private drip() {
    this.way = this.dry = 0;
    if (this.haste <= 1) this.answer();
    for (let i = this.s.lite ? 40 : 190; i > 0; i--) {
      const e = this.air.cap();
      if (e) this.fling(e[0], e[1] - 0.02, e[2] + 0.05, 0, 0, 0, rnd(0.024, 0.012), 100 + Math.pow(chance(), 1.6));
    }
  }

  /** Air comes off the letters as the water takes them, and is beaten into it where it is wild. */
  private breathe(dt: number) {
    const { air, water, T, half } = this;
    if (T < OVER + 0.4) {
      air.cling(this.over, (x, y, z) => this.fling(x, y, z, rnd(1.4, -1.4), rnd(4.4, 1), rnd(1.6), rnd(0.016, 0.006)));
      for (let j = Math.floor((this.s.lite ? 40 : 200) * dt + chance()); j > 0; j--) {
        const i = Math.floor(chance() * water.n);
        if (water.foam[i] < 0.25 || water.h[i] < 0.5) continue;
        air.puff(-half + ((i + 0.5) / water.n) * 2 * half, water.line[i] - rnd(Math.min(2, water.h[i])) * 0.9, rnd(2.2, -2), 0.01 + 0.045 * Math.pow(chance(), 3), water.v[i] * 0.4, rnd(-1));
      }
    }
    air.leak(dt, this.life, this.over);
  }

  /** The hand draws a wake; on the line it throws the water up. */
  private wake(dt: number, hand: Hand | null) {
    const { trail, water, air } = this;
    const e = Math.exp(-dt * 2.3);
    for (const k of trail) k[4] *= e;
    const v = hand ? Math.hypot(hand.vx, hand.vy) : 0;
    if (hand && v > 0.6) {
      const l = trail[0];
      if (!l || Math.hypot(l[0] - hand.x, l[1] - hand.y) > 0.55) {
        trail.unshift(trail.length < HANDS ? [0, 0, 0, 0, 0] : trail.pop()!);
        if (this.way >= 0 && this.at(hand.x, hand.y) > hand.y)
          for (let c = 0; c < 1 + Math.min(3, v * 0.22); c++) air.puff(hand.x + rnd(0.2, -0.2), hand.y + rnd(0.2, -0.2), rnd(1.9, 0.9), 0.012 + 0.05 * Math.pow(chance(), 2.2), hand.vx * 0.2, hand.vy * 0.2);
      }
      const k = trail[0];
      [k[0], k[1], k[2], k[3], k[4]] = [hand.x, hand.y, hand.vx, hand.vy, 1];
      if (this.way > 0 && Math.abs(this.over(hand.x) - hand.y) < 0.5) water.push(hand.x, clamp(hand.vx, -12, 12) * 0.12);
    }
    this.glass.u.uHand.value.forEach((m, i) => {
      const l = trail[i];
      if (l) m.set(l[0], l[1], clamp(l[2], -10, 10) * l[4], clamp(l[3], -10, 10) * l[4]);
      else m.set(0, 0, 0, 0);
    });
    if (hand) this.motes.push.value.set(hand.x, hand.y, clamp(hand.vx, -9, 9), clamp(hand.vy, -9, 9));
    else this.motes.push.value.set(0, 0, 0, 0);
  }

  // ---------------------------------------------------------------- the whale
  private goBy(dt: number, hand: Hand | null) {
    const { swim, whale, sea, life, T, room, s } = this;
    const wipe = this.glass.u.uWipe.value;
    const back = this.way < 0;
    const pass = this.cast.at(life, room);
    if (pass !== this.pass) this.struck.clear();
    this.pass = pass;
    const t = life - pass.t0;
    const { shot, m } = pass;
    // (It is gone into the dark before the line comes down into the picture; and comes softly where it was not ready yet, or where the water comes again.)
    if (this.made < 3 || this.dry >= 0) this.calm = 0;
    else if (back) this.calm = Math.min(this.calm, ss(OVER + 0.1, END - 0.6, T));
    else this.calm = s.still ? 1 : Math.min(1, this.calm + dt * 0.8);
    const { calm } = this;
    this.here = pass.here(t) * ss(2.9, 4.2, Math.max(T, life)) * calm;
    // The dark before it, and its shadow: it goes over the name before there is anything to be seen.
    sea.uMood.value = pass.mood(t) * calm;
    const sh = (t + 4.3 + shot.lead) / 2.9;
    const wide = this.half * 1.2;
    const sx = m * lerp(wide + 7, -wide - 9, sh);
    sea.uShadeA.value.set(sx, room.gap[1] - 1.6, sx + m * 6, room.gap[1] - 0.6);
    sea.uShadeB.value.set(shot.dark && sh > 0 && sh < 1 ? 0.76 * calm : 0, s.view.tall ? 5 : 6.4);
    this.part = 0;
    wipe.z = 0;
    whale.uniforms.uMurk.value = 1 - this.here;
    if (this.here <= 0.004) return swim.away();
    whale.uniforms.uClear.value = shot.clear;
    whale.uniforms.uFill.value = shot.fill;
    swim.near = this.here;
    swim.step(dt, t, pass, life, this.eye, hand, s.still);
    whale.pose();
    this.part = shot.look ? ss(-1.5, -0.35, t) * (1 - ss(0.7, 1.9, t)) * this.here : 0;
    swim.sweep = 0;
    if (shot.wipe && t >= shot.wipe[0] && !back) this.press(dt, t, pass, shot.wipe, wipe);
  }
  /** Its flukes sweep the picture, and throw the letters about, one after another. */
  private press(dt: number, t: number, { m }: Pass, when: [number, number], wipe: THREE.Vector4) {
    const { swim, struck, air, eye, H } = this;
    const { letters, lite, view } = this.s;
    const [tx, ty, tz] = swim.tail;
    const k = eye / (eye - tz);
    const dir = Math.sign(swim.go) || -m;
    const x = tx * k;
    const on = ss(when[0], when[0] + 0.7, t) * (1 - ss(when[1] - 0.2, when[1] + 0.9, t));
    wipe.set(x + dir * 1.6, ty * k * 0.6, on, dir);
    swim.sweep = on;
    if (on < 0.05 || dt <= 0) return;
    const hard = view.tall ? 0.6 : 1;
    for (const l of letters.all) {
      if (struck.has(l) || (x - l.x) * dir < -0.6) continue;
      struck.add(l);
      l.v[0] += rnd(2.4, -2.4) + (ty * k - view.cy - l.y) * 0.5;
      l.v[1] += dir * rnd(6.2, 3.6) * hard;
      l.v[2] -= dir * rnd(1.6, 0.4);
      l.v[3] += dir * 1.7;
      l.v[5] += rnd(4.6, 2.4);
    }
    for (let c = Math.floor((lite ? 45 : 330) * on * dt + chance()); c > 0; c--)
      air.puff(x + rnd(1.4, -2.2) * -dir, ty * k + rnd(1, -1) * H * 0.34, rnd(2.4, -4), 0.01 + 0.075 * Math.pow(chance(), 3.2), dir * rnd(7, 1.5), rnd(2, -2));
  }

  // ---------------------------------------------------------------- drawing
  /** Draws the page into the tank's picture, and that through the glass. */
  draw() {
    if (!this.wet) return false;
    const { sea, target, glass, up, deep, film } = this;
    const { renderer, scene, camera, lite, strip, letters, shade, suns, rim, glow } = this.s;
    renderer.setRenderTarget(null);
    renderer.clear();
    const foot = glass.u.uHero.value.x;
    if (foot > 0 && this.hangsOut(foot)) this.under(foot);
    // (Its things are in the scene for this drawing only: once the first screen has gone, the page draws the film without them.)
    this.group.visible = true;
    strip.mesh.material = film;
    for (const { l, part } of suns) {
      l.intensity = lerp(l.intensity, LIGHT.k * part, deep);
      l.position.lerp(LIGHT.at, deep);
    }
    rim.color.lerp(LIGHT.rim, deep);
    rim.intensity = lerp(rim.intensity, LIGHT.r, deep);
    rim.position.lerp(LIGHT.from, deep);
    glow.intensity *= 1 - deep;
    scene.environmentIntensity = lerp(scene.environmentIntensity, LIGHT.env, deep);
    shade.material.opacity = 0.6 * (1 - 0.45 * this.sunk) * (1 - deep) * letters.rise;
    shade.visible = deep < 1;
    const { clearcoat, specularIntensity, envMapIntensity } = strip.material;
    Object.assign(film, { clearcoat, specularIntensity, envMapIntensity });
    // (On a phone the nets and the shadows are drawn at every second frame, in turn: both move slowly.)
    this.odd = lite ? this.odd ^ 1 : 0;
    if (!this.odd) this.nets.draw(renderer, sea.uSea.value.z);
    renderer.shadowMap.autoUpdate = !lite || !!this.odd;
    sea.uEyeP.value.copy(camera.position).y -= up;
    glass.u.uBack.value.multiplyMatrices(camera.matrixWorld, camera.projectionMatrixInverse);
    const { uGlow } = strip.uniforms;
    const own = uGlow.value;
    uGlow.value = own + GLOW * deep;
    renderer.setRenderTarget(target);
    renderer.clear();
    renderer.render(scene, camera);
    renderer.setRenderTarget(null);
    uGlow.value = own;
    strip.mesh.material = strip.material;
    this.group.visible = false;
    renderer.autoClear = false;
    renderer.render(glass.scene, glass.eye);
    renderer.autoClear = true;
    return true;
  }
  /** Whether any of the film is under the first screen's foot (a share of the window's height). */
  private hangsOut(foot: number) {
    const { strip } = this.s;
    const y = this.H * (foot - 0.5) + strip.loop.W;
    if (strip.mesh.visible) for (let i = 1; i < strip.C.length; i += 9) if (strip.C[i] < y) return true;
    return false;
  }
  /** There it is dry: the page as it draws itself. */
  private under(foot: number) {
    const { renderer, scene, camera, view } = this.s;
    renderer.setScissor(0, 0, view.w, foot * view.h);
    renderer.setScissorTest(true);
    renderer.render(scene, camera);
    renderer.setScissorTest(false);
  }

  // ---------------------------------------------------------------- made ready
  private below: Iterator<unknown> | null = null;
  private busy = false;

  /** In idle moments all of it. Where somebody waits, all of the rise: the deep has the seconds of that to finish in. */
  *prepare() {
    const { renderer, scene, letters, strip } = this.s;
    yield* this.whale.build();
    this.lay();
    yield this.compile(null, scene, this.spray.mesh);
    this.made = Math.max(this.made, 1);
    const tank = [this.wall.mesh, this.surface.mesh, this.spray.mesh, this.bubbles.points];
    // (Each with the scene it is drawn in: another one, with other lights, makes another program of it.)
    for (const o of tank) yield void this.compile(this.target, scene, o);
    for (const [g, m] of [[letters.all[0].mesh.geometry, this.stone], [strip.mesh.geometry, this.film]] as const) {
      const one = new THREE.Mesh(g, m);
      one.receiveShadow = true;
      yield void this.compile(this.target, scene, one);
    }
    yield void this.compile(null, null, this.glass.scene);
    yield void this.compile(this.nets.target, null, this.nets.scene);
    yield this.linked();
    // Once, unseen: what a graphics chip puts off until the first drawing is done here.
    this.size();
    this.nets.draw(renderer, 0);
    yield;
    this.warm(tank);
    this.corner();
    this.made = Math.max(this.made, 2);
    this.below ??= this.deepen();
    while (!this.on) {
      const { done, value } = this.below.next();
      if (done) {
        if (!this.on) this.target.dispose();
        return;
      }
      yield value;
    }
  }
  private *deepen() {
    const { whale, motes: { points } } = this;
    const { renderer, scene, lite } = this.s;
    for (const o of [whale.mesh, points]) yield void this.compile(this.target, scene, o);
    for (const o of whale.baker) yield void this.compile(whale.first, null, o);
    yield this.linked();
    while (!whale.paint(renderer, lite ? 14 : 28)) yield;
    this.warm([whale.mesh, points]);
    this.made = 3;
  }
  /** Begun before the deep was ready: a piece of it at each frame. */
  private tend() {
    if (this.made < 2 || this.busy) return;
    const { value } = (this.below ??= this.deepen()).next();
    if (!(value instanceof Promise)) return;
    this.busy = true;
    void value.then(() => (this.busy = false));
  }
  /** Asks for the program of this, as it is drawn into that. */
  private compile(into: THREE.WebGLRenderTarget | null, where: THREE.Scene | null, o: THREE.Object3D) {
    const { renderer, camera } = this.s;
    const was = renderer.getRenderTarget();
    renderer.setRenderTarget(into);
    const made = renderer.compileAsync(o, camera, where).catch(() => {});
    renderer.setRenderTarget(was);
    return made;
  }
  /**
   * Until every program is there. (`compileAsync` looks at the program a material has at that moment, and what is being
   * drawn meanwhile puts its old one back: it says ready too early, and the first drawing waits, with the page.)
   */
  private async linked() {
    const all = this.s.renderer.info.programs as unknown as { isReady(): boolean }[];
    while (!this.dead && all.some((p) => !p.isReady())) await new Promise((r) => setTimeout(r, 12));
  }
  /** Draws the page with these parts of it, where nobody sees it. */
  private warm(list: THREE.Object3D[]) {
    const { renderer, scene, camera, letters, strip } = this.s;
    const { children, visible } = this.group;
    this.group.visible = true;
    const was = children.map((o) => o.visible);
    for (const o of children) o.visible = list.includes(o);
    const worn = strip.mesh.material;
    // (Something else may be happening to them by now: they get back what they wore.)
    const dress = this.wet ? null : letters.wear(() => this.stone);
    strip.mesh.material = this.film;
    renderer.setRenderTarget(this.target);
    renderer.clear();
    renderer.render(scene, camera);
    renderer.setRenderTarget(null);
    if (!this.wet) letters.wear(dress);
    strip.mesh.material = worn;
    children.forEach((o, i) => (o.visible = was[i]));
    this.group.visible = visible;
  }
  /** The same for what is drawn on the page itself: one point of it, in a corner. */
  private corner() {
    const { renderer } = this.s;
    renderer.setScissor(0, 0, 1, 1);
    renderer.setScissorTest(true);
    renderer.render(this.glass.scene, this.glass.eye);
    renderer.setScissorTest(false);
  }
  /** Its pictures' memory goes back; they are made anew when they are wanted. */
  private forget() {
    if (this.made < 2) return;
    this.target.dispose();
    this.nets.target.dispose();
    this.whale.free();
    this.made = 2;
    this.below = null;
  }
  free() {
    this.forget();
    this.made = Math.min(this.made, 1);
  }

  dispose() {
    this.dead = true;
    if (this.on) this.end();
    for (const o of [this.nets, this.whale, this.glass, this.line, this.target, this.mask, this.stone, this.film]) o.dispose();
    for (const o of [this.wall.mesh, this.surface.mesh, this.spray.mesh, this.bubbles.points, this.motes.points]) {
      o.geometry.dispose();
      (o.material as THREE.Material).dispose();
    }
    this.group.removeFromParent();
  }
}

export const make: Make = (stage) => new Flood(stage);
