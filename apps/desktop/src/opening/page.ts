// The opening's page: a clear canvas over the whole display, and the clock of the scene on it. Everything that costs something
// the first time is done before the clock starts. The scene (../../opening/scene) only draws the moment it is told.
import { open, type Rect } from '../../opening/scene/scene.js'
import type { Picture, Said } from './opening.js'
import { levelFor, Pace, tick, toRgba } from './work.js'

declare const opening: {
  say(s: Said): void
  onPlace(on: boolean): void
  onBack(then: (p: Picture | null) => void): void
  onThrough(then: () => void): void
}
const fail = (why: string) => opening.say({ kind: 'failed', why })

async function main(): Promise<void> {
  const q = new URLSearchParams(location.search)
  const place = JSON.parse(q.get('place')!) as Rect
  const [width, height] = JSON.parse(q.get('size')!) as [number, number]
  const canvas = document.querySelector('canvas')!
  canvas.width = width
  canvas.height = height
  canvas.addEventListener('webglcontextlost', () => fail('lost'))
  const scene = open({ canvas, place, scale: devicePixelRatio, radius: +q.get('radius')!, lang: q.get('lang')!, theme: q.get('theme') === 'light' ? 'light' : 'dark' })
  if (!scene) return fail('webgl')
  await scene.prepare()
  const level = levelFor((l) => {
    const from = performance.now()
    scene.probe(l)
    return performance.now() - from
  })
  if (level === null) return fail('slow')
  const pace = new Pace(level)

  let back: ImageBitmap | null | undefined
  let through = false
  opening.onBack((p) => {
    if (!p) return void (back = null)
    const image = new ImageData(toRgba(p.bgra) as Uint8ClampedArray<ArrayBuffer>, p.width, p.height)
    createImageBitmap(image, { premultiplyAlpha: 'none', colorSpaceConversion: 'none' }).then(
      (b) => (back = b),
      () => (back = null),
    )
  })
  opening.onThrough(() => (through = true))

  // The clear window lets everything through to the desktop; it hears the pointer move, and takes a click on the studio's place.
  let on = false
  addEventListener('pointermove', (e) => {
    const x = e.clientX * devicePixelRatio - place.x
    const y = e.clientY * devicePixelRatio - place.y
    const now = x >= 0 && y >= 0 && x < place.w && y < place.h
    if (now !== on) opening.onPlace((on = now))
  })
  addEventListener('pointerdown', () => opening.say({ kind: 'skip' }))

  let t = 0
  let go = -1
  let covers = Infinity
  let last = 0
  let drawn = 0
  let told = false
  requestAnimationFrame(function next(now) {
    const gap = last ? now - last : 0
    last = now
    t = tick(t, gap)
    if (go >= 0) go = tick(go, gap)
    else if (back !== undefined) {
      scene.back(back)
      go = 0
      covers = scene.handAt(t)
    }
    // What goes on after the window is covered may be over before the studio stands beneath: then its place waits.
    if (go >= covers + scene.tail && through) {
      canvas.style.visibility = 'hidden'
      return void requestAnimationFrame(() => requestAnimationFrame(() => opening.say({ kind: 'gone' })))
    }
    scene.draw(t, go, drawn > 2 ? pace.frame(gap) : pace.level, through)
    if (++drawn === 2) opening.say({ kind: 'out' })
    if (go >= covers && !told) {
      told = true
      // Said once that picture is on the screen.
      requestAnimationFrame(() => opening.say({ kind: 'covered' }))
    }
    requestAnimationFrame(next)
  })
}
main().catch((e: unknown) => fail(e instanceof Error ? (e.stack ?? e.message) : String(e)))
