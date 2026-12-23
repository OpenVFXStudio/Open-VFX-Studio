// Night falls: the moonlit sea of our website's film spreads over the wall behind the name, which stands over the water and
// shows in it. A letter that is struck makes rings there. (On the website the engine itself does this; here it is one of three.)
// @ts-expect-error OVS carries three without its types
import * as THREE from 'three'
import type { Happening, Make, Moment, Stage } from '../happening'
import { compiled } from '../start'
import { ground } from './ground'
import { HERE, moonShift } from './skies'
import { WORLD, WORLDS } from './worlds'

const { clamp, lerp } = THREE.MathUtils
const smooth = (x: number) => {
  const t = clamp(x, 0, 1)
  return t * t * (3 - 2 * t)
}
/** How long it takes to spread, and dusk to become night, in seconds; undone, all of it goes in `BACK`. */
const SPREAD = 1.4
const DARKENS = 2.6
const BACK = 0.7
/** The moon's light, its edge on the letters, and the ship's lamp. */
const LIGHT = { key: 0x7ea6ff, k: 1.7, rim: 0xc4d8ff, r: 5, glow: 0xff8a30, g: 5, at: [-6.4, -1.2, 2.2], env: 0.3, from: [8, 3, -3] } as const

export class Night implements Happening {
  readonly stays = true
  private readonly pic = new THREE.WebGLRenderTarget(16, 9, { depthBuffer: false })
  private readonly mirror = new THREE.WebGLRenderTarget(16, 9, { type: THREE.HalfFloatType })
  private readonly ground = ground(this.pic.texture, this.mirror.texture)
  private readonly eye = new THREE.Camera()
  private readonly sky = new THREE.ShaderMaterial({
    depthTest: false,
    depthWrite: false,
    uniforms: { uRes: { value: new THREE.Vector2(16, 9) }, uT: { value: 0 }, uP: { value: 0 }, uK: { value: WORLD.sea }, uShift: { value: new THREE.Vector3(...HERE) } },
    vertexShader: 'void main(){ gl_Position = vec4(position.xy, 0.0, 1.0); }',
    fragmentShader: `precision highp float;\n#define ONLY ${WORLD.sea}\nuniform vec2 uRes; uniform float uT, uP; uniform int uK; uniform vec3 uShift;\n${WORLDS}\nvoid main(){ SHIFT = uShift; vec2 v = (gl_FragCoord.xy - 0.5 * uRes) / uRes.y; PX = 1.0 / uRes.y; gl_FragColor = vec4(world(uK, v, uT, uP), 1.0); }`,
  })
  private readonly quad = new THREE.Mesh(new THREE.PlaneGeometry(2, 2), this.sky)
  private readonly flat = new THREE.Scene().add(this.quad)
  /** How far it has spread, how far night has fallen; which way it goes and how fast. */
  private is = 0
  private dark = 0
  private way = 0
  private back = BACK
  private done: (() => void) | null = null

  constructor(private readonly s: Stage) {
    this.pic.texture.colorSpace = THREE.NoColorSpace
    this.quad.frustumCulled = false
    this.ground.mesh.visible = false
    s.scene.add(this.ground.mesh)
    this.layout()
  }

  *prepare() {
    const { renderer, scene, camera } = this.s
    yield compiled(renderer, this.flat, this.eye, this.pic)
    yield compiled(renderer, this.ground.mesh, camera, null)
    yield compiled(renderer, scene, camera, this.mirror)
  }
  get on() {
    return this.is > 0 || this.way > 0
  }
  start(from: { x: number; y: number }) {
    const { view } = this.s
    this.done?.()
    this.way = 1
    this.ground.u.uFrom.value.set(from.x / view.w, 1 - from.y / view.h)
    return new Promise<void>((done) => (this.done = done))
  }
  undo(quick: number) {
    this.done?.()
    this.done = null
    if (!this.on) return Promise.resolve()
    this.way = -1
    this.back = BACK * quick
    return new Promise<void>((done) => (this.done = done))
  }
  step({ dt }: Moment) {
    this.ground.go(dt)
    if (this.way > 0) {
      this.is = Math.min(1, this.is + dt / SPREAD)
      this.dark = Math.min(1, this.dark + dt / DARKENS)
      if (this.dark === 1) this.settle()
    } else if (this.way < 0) {
      this.is = Math.max(0, this.is - dt / this.back)
      if (!this.is) this.end()
    }
  }
  /** A letter was struck: rings go out from its foot. `x`: from the screen's middle. */
  struck(x: number, hard: number) {
    const { view } = this.s
    if (this.on) this.ground.ring(0.5 + x / (view.w * view.u), Math.min(1, hard / 2.2))
  }

  draw({ time }: Moment) {
    const { renderer, scene, camera, shade, suns, rim, glow } = this.s
    const { u, mesh } = this.ground
    const spread = this.is < 0.5 ? 4 * this.is ** 3 : 1 - (-2 * this.is + 2) ** 3 / 2
    this.sky.uniforms.uT.value = u.uTime.value = time
    this.sky.uniforms.uP.value = lerp(0.35, 1, smooth(this.dark))
    renderer.setRenderTarget(this.pic)
    renderer.render(this.flat, this.eye)
    u.uIn.value = spread
    u.uWet.value = 0.62
    u.uShade.value = 0.4

    const on = smooth(spread * 1.4)
    for (const { l, part } of suns) {
      l.intensity = lerp(l.intensity, LIGHT.k * part, on)
      l.color.lerp(new THREE.Color(LIGHT.key), on)
    }
    rim.color.lerp(new THREE.Color(LIGHT.rim), on)
    rim.intensity = lerp(rim.intensity, LIGHT.r, on)
    rim.position.lerp(new THREE.Vector3(...LIGHT.from), on)
    glow.color.set(LIGHT.glow)
    glow.intensity = LIGHT.g * on
    glow.position.set(...LIGHT.at)
    scene.environmentIntensity = lerp(1, LIGHT.env, on)
    shade.material.opacity *= 1 - on

    // The letters and the film alone, for the water to show.
    const wall = scene.getObjectByName('wall')
    wall.visible = shade.visible = mesh.visible = false
    renderer.shadowMap.autoUpdate = false
    renderer.setRenderTarget(this.mirror)
    renderer.clear()
    renderer.render(scene, camera)
    renderer.setRenderTarget(null)
    renderer.shadowMap.autoUpdate = true
    wall.visible = shade.visible = mesh.visible = true
    renderer.render(scene, camera)
    mesh.visible = false
    return true
  }

  behind() {
    return this.on
  }
  layout() {
    const { res, view, letters } = this.s
    const k = Math.min(1, 1600 / Math.max(1, res.x)) * 0.72
    const [w, h] = [Math.max(16, Math.round(res.x * k)), Math.max(9, Math.round(res.y * k))]
    this.pic.setSize(w, h)
    this.mirror.setSize(Math.max(16, Math.round(res.x / 2)), Math.max(9, Math.round(res.y / 2)))
    this.sky.uniforms.uRes.value.set(w, h)
    this.sky.uniforms.uShift.value.set(...moonShift(view.w / view.h))
    this.ground.u.uRes.value.copy(res)
    this.ground.u.uFoot.value = 0.5 + (view.cy - letters.height / 2) / view.H
  }
  private settle() {
    const { done } = this
    this.done = null
    done?.()
  }
  end() {
    this.is = this.dark = this.way = 0
    this.settle()
  }
  free() {
    this.pic.dispose()
    this.mirror.dispose()
  }
  dispose() {
    this.free()
    this.s.scene.remove(this.ground.mesh)
    this.ground.mesh.geometry.dispose()
    this.ground.material.dispose()
    this.quad.geometry.dispose()
    this.sky.dispose()
  }
}

export const make: Make = (stage) => new Night(stage)
