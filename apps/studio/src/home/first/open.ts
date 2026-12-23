// The first screen of a new person, in motion: OPEN VFX STUDIO in solid letters with our film round them, in a dark room. Then
// one thing after the other happens to it, at random: water breaks in and rises past the name until all is sea, and a whale
// goes by (flood/); night falls over a moonlit sea (night/); a black hole opens in the last O and takes wall and film (hole/).
// All of it answers the hand. It is the first screen of our website, whose parts lie beside this file; this puts them together
// for the app. (Spec: 2026-12-23-home-screen, "First start".)
// @ts-expect-error OVS carries three without its types
import * as THREE from 'three'
import { letters as signs } from '../../i18n/format'
import type { Stage } from '../stage/stage'
import { nextPicture } from '../opening'
import { Pace } from '../pace'
import { placesIn, type Room as Place } from '../place'
import { Act } from './act'
import { make as flood } from './flood/flood'
import { ROOM } from './flood/tank'
import { glyphPath, GLYPHS } from './glyphs'
import type { Happening, Moment, View } from './happening'
import { make as hole } from './hole/hole'
import { Letters } from './letters'
import { Night } from './night/night'
import { asked, compiled, Room, shadows } from './start'
import { COLS, ROWS, Strip } from './strip'
import { inTurn, stands } from './turns'

/** What the page asks of either: the wall with their projects (stage/), or this. */
export type Shown = Pick<Stage, 'canvas' | 'show' | 'reel' | 'soon' | 'place' | 'dress' | 'begin' | 'picture' | 'leave' | 'close'>
export type FirstOptions = {
  room: Place
  /** What the film says, one letter to a frame. */
  word: string
  /** What else is on it. */
  film: string[][]
  /** `held`: the bare room stands there until begin(). */
  held: boolean
  /** They have seen the film fall since the app was started: it hangs there, and the first thing happens at once. */
  again: boolean
  beat: number
  weak: boolean
  onDress(over: (p: { x: number; y: number }) => boolean): void
  onReady(): void
  onGiveUp(why: 'slow' | 'lost'): void
}

/** From the first picture until the first thing happens, in seconds: the film has fallen and hangs. */
const COMES = 2.4
/** What happens, and how long each stands there once it is all there, in seconds (the whale needs its time to go by). */
const STANDS = { flood: 13, night: 9, hole: 9 } as const
type What = keyof typeof STANDS
/** Between one gone and the next, in seconds. */
const BETWEEN = 1.1
/** Their order is by chance, a new one each time the app starts; it goes on where the last such screen stopped. */
const next = inTurn(Object.keys(STANDS) as What[])
const IDLE = 0.3
/** So long after the window lost the person's eye it still moves, in ms: then it stands, and costs nothing. */
const AWAKE = 4000
const CELL = [256, 144] as const
/** Ground and letter of the word's frames, in turn, as the website prints them. */
const CARDS = [['#ffd21e', '#0b0b0c'], ['#e6402e', '#f3efe2'], ['#1f49c2', '#f3efe2'], ['#f3efe2', '#0b0b0c'], ['#ff8a1f', '#0b0b0c']] as const
const { clamp, lerp } = THREE.MathUtils

/** Soft boxes in a dim room: what the film's gloss shows. */
function boxes() {
  const s = new THREE.Scene()
  s.background = new THREE.Color(0x25292e)
  for (const [w, h, x, y, z, k] of [[9, 2.2, 0, 9, 3, 14], [2, 9, -10, 1, 4, 7], [1.2, 9, 10, 2, 2, 9], [14, 1, 0, -8, 5, 0.8], [6, 6, 0, 2, 14, 0.9]] as const) {
    const m = new THREE.Mesh(new THREE.PlaneGeometry(w, h), new THREE.MeshBasicMaterial({ color: new THREE.Color(1, 1, 1).multiplyScalar(k), side: THREE.DoubleSide }))
    m.position.set(x, y, z)
    m.lookAt(0, 0, 0)
    s.add(m)
  }
  return s
}

/** The film's 32 frames, side by side: the word's letters, then our pictures as they come. */
function sheet(word: string[], film: string[][], alive: () => boolean) {
  const [w, h] = CELL
  const c = Object.assign(document.createElement('canvas'), { width: w * COLS, height: h * ROWS })
  const g = c.getContext('2d')!
  g.fillStyle = '#0a1830'
  g.fillRect(0, 0, c.width, c.height)
  const texture = new THREE.CanvasTexture(c)
  Object.assign(texture, { colorSpace: THREE.NoColorSpace, anisotropy: 8 })
  word.forEach((char, i) => {
    const [ground, ink] = CARDS[i % CARDS.length]!
    const [x, y] = [(i % COLS) * w, Math.floor(i / COLS) * h]
    g.fillStyle = ground
    g.fillRect(x, y, w, h)
    g.fillStyle = ink
    const own = GLYPHS[char.toLocaleUpperCase('en')]
    g.save()
    if (own) {
      const s = h * 0.74
      g.translate(x + (w - own.width * s) / 2, y + h * 0.13)
      g.scale(s, s)
      g.fill(new Path2D(glyphPath(own)))
    } else {
      g.font = `900 ${Math.round(h * 0.78)}px 'Malgun Gothic', 'Yu Gothic', 'Microsoft YaHei', 'Microsoft JhengHei', system-ui, sans-serif`
      g.textAlign = 'center'
      const b = g.measureText(char)
      g.fillText(char, x + w / 2, y + h / 2 + (b.actualBoundingBoxAscent - b.actualBoundingBoxDescent) / 2)
    }
    g.restore()
  })
  const all = COLS * ROWS
  const from = Math.min(word.length, all)
  const each = Math.ceil((all - from) / film.length)
  film.forEach((pictures, f) => {
    pictures.forEach((src, k) => {
      const img = new Image()
      img.onload = () => {
        if (!alive()) return
        const s = Math.max(w / img.width, h / img.height)
        for (let i = from + f * each; i < Math.min(all, from + (f + 1) * each); i++) {
          if ((i - from - f * each) % pictures.length !== k) continue
          const [x, y] = [(i % COLS) * w, Math.floor(i / COLS) * h]
          g.save()
          g.beginPath()
          g.rect(x, y, w, h)
          g.clip()
          g.drawImage(img, x + (w - img.width * s) / 2, y + (h - img.height * s) / 2, img.width * s, img.height * s)
          g.restore()
        }
        texture.needsUpdate = true
      }
      img.src = src
    })
  })
  return texture
}

export function openFirst(host: HTMLElement, o: FirstOptions): Shown | null {
  const canvas = document.createElement('canvas')
  canvas.className = 'home-gl'
  canvas.setAttribute('aria-hidden', 'true')
  const context = canvas.getContext('webgl2', { alpha: false, depth: true, antialias: true, powerPreference: 'high-performance', failIfMajorPerformanceCaveat: !o.weak })
  if (!context) return null
  host.append(canvas)
  const page = host.closest<HTMLElement>('.home') ?? host
  const renderer = new THREE.WebGLRenderer({ canvas, context, antialias: true, alpha: false, powerPreference: 'high-performance' })
  renderer.toneMapping = THREE.NeutralToneMapping
  renderer.shadowMap.enabled = true
  renderer.shadowMap.type = THREE.VSMShadowMap
  renderer.setClearColor(0, 0)
  renderer.debug.checkShaderErrors = import.meta.env.DEV

  let dead = false
  const alive = () => !dead
  const scene = new THREE.Scene()
  const camera = new THREE.PerspectiveCamera(26, 1, 1, 100)
  const around = new Room(renderer, boxes(), 0.02)
  scene.environment = around.texture

  // One sun, thrown twice: a sharp shadow for where things touch, a soft one for how far off they are.
  const sun = (part: number, size: number, radius: number, samples: number) => {
    const l = new THREE.DirectionalLight(0xffffff, 2.6 * part)
    l.position.set(-4.6, 6.4, 22.8)
    l.castShadow = true
    l.shadow.mapSize.setScalar(size)
    Object.assign(l.shadow, { radius, blurSamples: samples, bias: -0.003 })
    Object.assign(l.shadow.camera, { left: -13, right: 13, top: 11, bottom: -11, near: 1, far: 46 })
    scene.add(l, l.target)
    return { l, part }
  }
  const suns = [sun(0.42, 2048, 3, 8), sun(0.58, 1024, 12, 20)]
  const rim = new THREE.DirectionalLight(0xffffff, 0.7)
  rim.position.set(9, 3, 5)
  const glow = new THREE.PointLight(0xffffff, 0, 15, 1.4)
  /** The wall before the water, the same as the water shows it (tank.ts). */
  const wall = new THREE.Mesh(
    new THREE.PlaneGeometry(2, 2),
    new THREE.ShaderMaterial({
      depthTest: false,
      depthWrite: false,
      vertexShader: 'varying vec2 vQ; void main(){ vQ = position.xy * 0.5 + 0.5; gl_Position = vec4(position.xy, 0.0, 1.0); }',
      fragmentShader: `precision highp float; varying vec2 vQ; ${ROOM} float h2(vec2 p){ p = fract(p * vec2(123.34, 456.21)); p += dot(p, p + 45.32); return fract(p.x * p.y); }
        void main(){ gl_FragColor = vec4(roomAt(vQ), 1.0);\n#include <tonemapping_fragment>\n#include <colorspace_fragment>\ngl_FragColor.rgb += (h2(gl_FragCoord.xy) + h2(gl_FragCoord.yx) - 1.0) / 255.0; }`,
    }),
  )
  wall.name = 'wall'
  wall.frustumCulled = false
  wall.renderOrder = -4
  const shade = new THREE.Mesh(new THREE.PlaneGeometry(90, 70), new THREE.ShadowMaterial({ color: 0x00040c, opacity: 0 }))
  shade.position.z = -2.5
  shade.receiveShadow = true
  shade.renderOrder = -1

  const letters = new Letters(false)
  const strip = new Strip(420)
  const u = strip.uniforms
  u.uSeen.value = 1.02
  const word: string[] = signs(o.word).filter((c: string) => c.trim())
  const reel = sheet(word, o.film, alive)
  u.tA.value = u.tB.value = u.tLive.value = reel
  const act = new Act(strip, letters, renderer, false, false, { onTorn() {}, onGone() {} })
  scene.add(rim, glow, wall, shade, letters.group, strip.mesh)

  // ---------------------------------------------------------------- where all of it stands
  const view: View = { w: 1, h: 1, u: 1, H: 1, tall: false, cy: 0 }
  const res = new THREE.Vector2()
  let room = o.room
  let fine = 1
  let laid = ''
  /** A new size empties the canvas: it is drawn again, also while it stands. */
  let stale = false
  let began = 0
  const layout = () => {
    stale = true
    const [w, h] = [Math.max(1, room.width), Math.max(1, room.height)]
    renderer.setPixelRatio(Math.min(devicePixelRatio, 1.75) * fine)
    renderer.setSize(w, h, false)
    renderer.getDrawingBufferSize(res)
    const { one, middle, loop, name } = placesIn(room, true)
    const H = h / one
    camera.aspect = w / h
    camera.position.set(0, 0, H / 2 / Math.tan((camera.fov * Math.PI) / 360))
    camera.updateProjectionMatrix()
    Object.assign(view, { w, h, u: 1 / one, H, cy: H / 2 - middle / one })
    const now = [w, h, room.foot, room.top].join()
    if (now !== laid) {
      laid = now
      const wide = name.width / one
      const high = letters.set(['OPEN VFX', 'STUDIO'], wide, 0.22)
      const most = name.height / one
      if (high > most) letters.set(['OPEN VFX', 'STUDIO'], (wide * most) / high, 0.22)
      strip.shape({ A: loop.A / one, B: loop.B / one, Z: loop.Z / one, W: loop.W / one, up: false })
      // The film keeps off the words at the foot.
      const side = strip.loop.W * 0.5
      const box = canvas.getBoundingClientRect()
      act.shape(
        [...page.querySelectorAll('[data-block]')].map((el) => {
          const r = el.getBoundingClientRect()
          return { left: (r.left - box.left - w / 2) / one - side, right: (r.right - box.left - w / 2) / one + side, top: (h / 2 - r.top + box.top) / one + side }
        }),
      )
      // The word stands before the name when the film hangs.
      if (!began) u.uFeed.value = (word.length - strip.cells) / 2 - IDLE * 3
    }
    for (const thing of made.values()) thing.layout()
  }
  const given: Parameters<typeof flood>[0] = {
    renderer, scene, camera, view, letters, strip, act, suns, rim, glow, shade, lite: false, still: false, res,
    hero: () => ({ top: 0, height: view.h }),
    blocks: () => [],
  }
  /** What can happen, as far as it is made. */
  const made = new Map<What, Happening>()
  const readied = new Map<What, Promise<Happening | null>>()
  const make = { flood, hole, night: () => new Night(given) }
  /** It, made ready in small steps, the picture going on between them; null: the page was closed. */
  const get = (id: What) => {
    const work =
      readied.get(id) ??
      (async () => {
        const thing = make[id](given)
        made.set(id, thing)
        for (const step of thing.prepare()) {
          await step
          await new Promise<void>((go) => nextPicture(() => go()))
          if (dead) return null
        }
        return thing
      })()
    readied.set(id, work)
    return work
  }
  letters.onStruck = (l, hard) => {
    act.jolt(l, hard)
    ;(made.get('night') as Night | undefined)?.struck(l.x, hard)
  }

  // ---------------------------------------------------------------- the hand
  const hand = { x: 0, y: 0, vx: 0, vy: 0, wasX: 0, wasY: 0, on: false }
  let looked = performance.now()
  /** When it last moved, by the page's own clock. */
  let played = -99
  const at = (e: PointerEvent) => {
    const r = canvas.getBoundingClientRect()
    return [(e.clientX - r.left - view.w / 2) * view.u, (view.h / 2 - e.clientY + r.top) * view.u] as const
  }
  const free = (e: Event) => !(e.target as Element | null)?.closest?.('button, a, input, textarea, [role=dialog], [role=menu]')
  const onMove = (e: PointerEvent) => {
    const [x, y] = at(e)
    looked = performance.now()
    played = clock
    if (!hand.on) [hand.wasX, hand.wasY] = [x, y]
    Object.assign(hand, { x, y, on: true })
    if (!act.held && !letters.pressed) page.style.cursor = free(e) && (act.over(x, y) || letters.at(x, y - view.cy)) ? 'grab' : ''
  }
  const onDown = (e: PointerEvent) => {
    if (e.button !== 0 || !free(e)) return
    const [x, y] = at(e)
    Object.assign(hand, { x, y, wasX: x, wasY: y, on: true, vx: 0, vy: 0 })
    if (!act.take(x, y, false) && !letters.press(x, y - view.cy)) return
    page.style.cursor = 'grabbing'
    e.preventDefault()
  }
  const onUp = () => {
    if (act.held) act.drop()
    letters.release()
    page.style.cursor = ''
  }
  const onLeave = () => (hand.on = act.held)
  page.addEventListener('pointermove', onMove, { passive: true })
  page.addEventListener('pointerdown', onDown)
  page.addEventListener('pointerleave', onLeave)
  window.addEventListener('pointerup', onUp)
  window.addEventListener('pointercancel', onUp)

  // ---------------------------------------------------------------- every frame
  let held = o.held
  let warm = false
  let clock = 0
  let last = 0
  let feed = IDLE
  let told = false
  /** What happens now, and whether all of it is there. */
  let now: Happening | null = null
  let there = false
  let pace = new Pace(o.beat)
  let off = () => {}
  const pose = { flat: 0, x: 0, y: 0, z: 0, s: 1, a: 0, deep: 1, on: 1 }
  const moment: Moment = { dt: 0, raw: 0, time: 0, runs: true, hand: null, away: 0, up: 0, hero: { top: 0, height: 1 } }
  const kept = suns.map(({ l }) => ({ k: l.intensity, at: l.position.clone(), to: l.target.position.clone() }))
  const say = () => o.onDress(() => true)

  const ready = () => {
    if (told) return
    told = true
    say()
    o.onReady()
  }
  /** So many seconds of the page's own clock, which stands when nobody looks. */
  let waits: { at: number; done: () => void }[] = []
  const after = (s: number) => new Promise<void>((done) => waits.push({ at: clock + s, done }))
  /** One thing after the other, for as long as the page is there. */
  const turns = async () => {
    for (let first = true; ; first = false) {
      const id = next()
      const [thing] = await Promise.all([get(id), after(first ? (o.again ? 0.3 : COMES) : BETWEEN)])
      if (!thing || dead) return
      now = thing
      await thing.start({ x: view.w / 2, y: view.h })
      // (A page that closes ends what comes: nothing is begun after that.)
      if (dead) return
      ;[there, pace] = [true, new Pace(o.beat)]
      // The others are made ready while this one stands.
      for (const other of Object.keys(STANDS) as What[]) void get(other)
      const from = clock
      do await after(0.2)
      while (stands(clock - from, STANDS[id], { played: clock - played, holds: act.held || !!letters.pressed }))
      if (dead) return
      there = false
      await thing.undo(1)
      if (dead) return
      now = null
    }
  }
  const draw = (t: number) => {
    if (dead) return
    off = nextPicture(draw)
    const raw = last ? (t - last) / 1000 : 0
    last = t
    if (held) return
    if (!warm || document.hidden) return
    // Nobody looks: it stands.
    if (!o.weak && there && !document.hasFocus() && t - looked > AWAKE && !stale) return
    stale = false
    if (document.hasFocus()) looked = t
    const dt = clamp(raw, 0, 0.033)
    clock += dt
    if (waits.some((w) => w.at <= clock)) {
      const due = waits.filter((w) => w.at <= clock)
      waits = waits.filter((w) => w.at > clock)
      for (const w of due) w.done()
    }
    if (!began) {
      began = t
      if (!o.again) act.begin(view.H / 2 - view.cy + strip.loop.B + 1.6)
      void turns()
    }
    const since = (t - began) / 1000
    pose.y = view.cy
    const ran = u.uFeed.value
    feed += (IDLE - feed) * Math.min(1, dt * 0.9)
    u.uFeed.value += feed * dt
    if (dt > 0) {
      const e = 1 - Math.exp(-dt * 28)
      hand.vx += (clamp((hand.x - hand.wasX) / dt, -30, 30) - hand.vx) * e
      hand.vy += (clamp((hand.y - hand.wasY) / dt, -30, 30) - hand.vy) * e
      ;[hand.wasX, hand.wasY] = [hand.x, hand.y]
    }
    const mine = hand.on ? hand : null
    u.uFeed.value = act.step(dt, { hand: mine, far: camera.position.z, up: view.cy, low: -view.H / 2 - 1.5, away: 0, kept: ran, runs: u.uFeed.value })
    if (act.k <= 0) strip.step(dt, true, mine)
    strip.lay(clock, pose, 0)
    strip.mesh.visible = act.shown
    letters.group.position.y = view.cy
    const going = now?.on ? now : null
    Object.assign(moment, { dt, raw, time: clock, hand: letters.pressed ? null : mine, hero: { top: 0, height: view.h } })
    going?.step(moment)
    strip.skin()
    strip.gloss(1)
    letters.rise = o.again ? 1 : 1 - (1 - clamp(since / 0.42, 0, 1)) ** 3
    letters.step(dt, mine && !act.held && since > 0.8 ? { x: hand.x, y: hand.y - view.cy, vx: hand.vx, vy: hand.vy } : null)
    going?.after?.(moment)

    // The eye moves a little with the hand.
    camera.position.x += ((mine ? hand.x * 0.045 : 0) - camera.position.x) * Math.min(1, dt * 3)
    camera.position.y += ((mine ? hand.y * 0.045 : 0) - camera.position.y) * Math.min(1, dt * 3)
    camera.lookAt(0, 0, 0)
    camera.updateMatrixWorld()
    // What happens has lights of its own: the room gets its own back for the next picture.
    suns.forEach(({ l }, i) => {
      l.intensity = kept[i]!.k
      l.position.copy(kept[i]!.at)
      l.target.position.copy(kept[i]!.to)
      l.color.set(0xffffff)
    })
    rim.color.set(0xffffff)
    rim.intensity = 0.7
    rim.position.set(9, 3, 5)
    glow.intensity = 0
    scene.environmentIntensity = 1
    // (The black hole tears the wall itself down: behind it is space.)
    const drawn = going?.on ? going : null
    wall.visible = drawn !== made.get('hole') || !drawn
    shade.visible = renderer.shadowMap.autoUpdate = true
    shade.material.opacity = 0.5 * letters.rise
    if (!drawn?.draw?.(moment)) renderer.render(scene, camera)
    ready()

    if (o.weak || !there || !raw) return
    const slow = pace.frame(raw * 1000)
    if (slow === 'stop') return o.onGiveUp('slow')
    if (slow === 'calm') {
      fine = 0.7
      layout()
    }
  }
  const lost = (e: Event) => {
    e.preventDefault()
    if (!dead) o.onGiveUp('lost')
  }
  canvas.addEventListener('webglcontextlost', lost)
  const close = () => {
    if (dead) return
    dead = true
    off()
    page.removeEventListener('pointermove', onMove)
    page.removeEventListener('pointerdown', onDown)
    page.removeEventListener('pointerleave', onLeave)
    window.removeEventListener('pointerup', onUp)
    window.removeEventListener('pointercancel', onUp)
    page.style.cursor = ''
    canvas.removeEventListener('webglcontextlost', lost)
    for (const x of [...made.values(), act, strip, letters, reel, around, wall.geometry, wall.material, renderer]) x.dispose()
    context.getExtension('WEBGL_lose_context')?.loseContext()
    canvas.remove()
  }

  layout()
  // The bare room at once: the opening waits for it. All else is compiled beside the page's work.
  letters.group.visible = strip.mesh.visible = false
  renderer.render(scene, camera)
  letters.group.visible = strip.mesh.visible = true
  if (held) ready()
  void (async () => {
    const cast = shadows(renderer, suns.map(({ l }) => l), scene, camera)
    await Promise.all([compiled(renderer, scene, camera, null), compiled(renderer, cast, camera, null, scene), around.fill(alive)])
    if (dead) return
    await asked(renderer, new Set())
    warm = true
  })()
  off = nextPicture(draw)

  return {
    canvas,
    show() {},
    async reel() {},
    soon() {},
    place(to) {
      room = to
      layout()
    },
    dress: say,
    begin() {
      held = false
    },
    picture: () => null,
    leave: () => Promise.resolve(),
    close,
  }
}
