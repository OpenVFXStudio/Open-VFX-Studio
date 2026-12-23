// The home screen in motion: the wall with the project's picture keyed onto it, the name before it in loose letters, and
// the film round it with the projects on it. One picture is drawn only while something moves; at rest, or hidden, nothing.
// Home.tsx says what hangs there; this says how it comes.
import { letters as signs } from '../../i18n/format'
import { hang, type Hung } from '../hang'
import { layout as blocks } from '../glyphs'
import { lightOf, mood, STUDIO, type Light } from '../mood'
import { nameFont } from '../name'
import { GREEN, nameIn, nextPicture } from '../opening'
import { Pace, untilCover } from '../pace'
import { loopOf, placesIn, roundOf, type Room } from '../place'
import { clamp, hit, mix, PIC, GAP, smooth, start, type Cell, type Ground, type Letter, type Word } from './film'
import { Swing, weigh, type Body, type Hand } from './swing'

/** What hangs on the wall: a project, or nothing yet (no `cover`: the bare green). */
export type Subject = { id: string; name: string; cover: string | null; loop: string | null; loopFrom: number }
/** A project on the film: the pictures of its cells, in its own shape. */
export type OnFilm = { id: string; aspect: number; pictures: string[] }
type Point = { x: number; y: number }
type Rect = { x: number; y: number; w: number; h: number }
export type StageOptions = {
  room: Room
  lang: string
  /** Before the first project: the loop stands in the page's middle and says `word`, one letter to a frame. */
  first: boolean
  word: string
  /** `fall`: the film falls in and the picture is keyed in from it. `held`: the picture
   *  and the film stand there, the letters come with begin(). `none`: all is there at once. */
  greet: 'fall' | 'held' | 'none'
  /** How long this screen takes from one picture to the next, in ms (home/pace.ts). */
  beat: number
  /** Draw even where the card does not help (our own checks). */
  weak: boolean
  /** The pointer rested on a project on the film. */
  onPoint: (id: string) => void
  onOpen: (id: string) => void
  /** Says for a point of the page (in parts of it, y from the foot) whether a picture is behind it now. */
  onDress: (over: (p: Point) => boolean) => void
  /** The first picture of it stands there: the still page under it can go. */
  onReady: () => void
  /** It draws too slowly here, or the card was taken away: the still page has to do. */
  onGiveUp: (why: 'slow' | 'lost') => void
}
export type Stage = NonNullable<ReturnType<typeof openStage>>

/** A letter with the body its springs move, and how far it is turned away (0: there, 1: gone). */
type Loose = Letter & { x0: number; y0: number; gone: number; way: number; body: Body }
type Name = { word: Word; loose: Loose[]; swing: Swing; unit: number; wide: number }
type Seen = { img: HTMLImageElement; hung: Hung; light: Light; aspect: number }

const SPREAD = 760
const PLAY = 8000
const SHEET = 24
const inOut = (x: number) => (x < 0.5 ? 4 * x * x * x : 1 - (-2 * x + 2) ** 3 / 2)
/** The frames of the first film: the colours of a leader. */
const PAIRS = [['#ffd21e', '#0b0b0c'], ['#e6402e', '#f3efe2'], ['#1f49c2', '#f3efe2'], ['#ff8a1f', '#0b0b0c'], ['#0b0b0c', '#f3efe2'], ['#f3efe2', '#0b0b0c']] as const

const load = (src: string) =>
  new Promise<HTMLImageElement | null>((ok) => {
    const img = new Image()
    img.onload = () => ok(img)
    img.onerror = () => ok(null)
    img.src = src
  })
function small(img: CanvasImageSource, w: number, h: number): Uint8ClampedArray {
  const c = Object.assign(document.createElement('canvas'), { width: w, height: h })
  const x = c.getContext('2d', { willReadFrequently: true })!
  x.drawImage(img, 0, 0, w, h)
  return x.getImageData(0, 0, w, h).data
}

export function openStage(host: HTMLElement, o: StageOptions) {
  const canvas = document.createElement('canvas')
  canvas.className = 'home-gl'
  canvas.setAttribute('aria-hidden', 'true')
  host.append(canvas)
  let made: ReturnType<typeof start> = null
  try {
    made = start(canvas, { light: [-0.2, 0.28, 1], eye: (w, h) => 2.17 * Math.max(h, w / 1.7), weak: o.weak })
  } catch {
    /* a driver that cannot build it */
  }
  if (!made) {
    canvas.remove()
    return null
  }
  const f = made
  const page = host.closest<HTMLElement>('.home') ?? host
  const { first } = o
  const G: Ground = { go: 1, shadow: 0.34, foot: 0.62, words: 0, from: [0.5, 0.5], now: [0, 1, 0, 0], was: [0, 1, 0, 0], fitNow: [1, 1, 0.5, 0.5], fitWas: [1, 1, 0.5, 0.5], green: GREEN }
  f.look.ground = G
  const film = f.ribbon({ slices: 420, stiff: 26, closed: true, curl: 0.05 })
  const font = nameFont(o.lang)
  const video = Object.assign(document.createElement('video'), { muted: true, playsInline: true, loop: true, preload: 'auto' })

  let room = o.room
  let W = room.width
  let H = room.height
  let one = 80
  let loop = { A: 1, B: 1, Z: 1, W: 100 }
  let subject: Subject | null = null
  let old: Name | null = null
  let shown: Name | null = null
  let hung: Seen | null = null
  let reel: OnFilm[] = []
  let time = 0
  let closed = false

  // ---------------------------------------------------------------- pictures
  const seen = new Map<string, Promise<Seen | null>>()
  const look = (src: string) => {
    let p = seen.get(src)
    if (!p) {
      p = load(src).then((img) => {
        if (!img) return null
        const h = hang(small(img, 128, 72), 128, 72)
        return { img, hung: h, light: lightOf(mood(small(img, 32, 32)), h.light), aspect: img.naturalWidth / Math.max(1, img.naturalHeight) }
      })
      seen.set(src, p)
      // The newest few stay at hand.
      if (seen.size > 8) seen.delete(seen.keys().next().value!)
    }
    return p
  }

  // ---------------------------------------------------------------- the light
  const light = structuredClone(STUDIO)
  const shine = (k: number) => {
    const to = hung?.light ?? STUDIO
    for (const n of ['key', 'amb', 'low', 'sky', 'floor', 'side'] as const) {
      light[n] = light[n].map((v, i) => mix(v, to[n][i]!, k)) as Light['key']
      f.look[n] = light[n]
    }
    light.faint = mix(light.faint, to.faint, k)
    f.look.faint = light.faint
  }

  // ---------------------------------------------------------------- the name
  const names = new Map<string, Name>()
  const forget = (key: string) => {
    const n = names.get(key)
    if (!n) return
    names.delete(key)
    f.drop(n.word)
  }
  function nameOf(text: string): Name {
    const had = names.get(text)
    if (had) return had
    const set = nameIn(room, first, o.lang, text)
    const { block } = set
    const size = Math.max(...set.lines.map((l) => l.size))
    const word = f.word({ lines: set.lines.map((l) => ({ size: l.size, y: l.y, mid: block ? 0.5 : 0.36, font, units: signs(l.text), ...(block ? { block: blocks(l.text).letters } : {}) })), deep: size * 0.15, fat: block ? 0 : 0.045 })
    word.at = [0, H / 2 - set.middle, 0]
    // In the springs' units a letter is about 2.4 high.
    const unit = size / 2.4
    const loose = word.letters.map((l, k): Loose => Object.assign(l, { x0: l.x, y0: l.y, gone: 1, way: 1, body: { x: l.x / unit, y: l.y / unit, w: Math.max(0.5, l.wide / unit), h: (2.4 * set.lines[l.row]!.size) / size, row: l.row, order: k, heavy: weigh(l.char), q: [0, 0, 0, 0, 0, 0], v: [0, 0, 0, 0, 0, 0], quiet: 0 } }))
    const swing = new Swing()
    swing.all = loose.map((l) => l.body)
    const n = { word, loose, swing, unit, wide: set.width }
    names.set(text, n)
    for (const key of [...names.keys()]) if (names.size > 7 && names.get(key) !== shown && names.get(key) !== old && key !== text) forget(key)
    return n
  }
  const settle = (n: Name) => n.loose.forEach((l) => (l.gone = 0))

  // ---------------------------------------------------------------- where everything stands
  /** How low the film's crossing hangs, and from where on it may come forward; where they are, and where they go. */
  const sag = { now: 0, to: 0 }
  const clear = { now: 0, to: 0 }
  const round = (n: Name) => {
    const to = roundOf(room, first, H / 2 - n.word.at[1], n.wide)
    sag.to = to.sag
    clear.to = to.clear
  }
  /** The site's loop: an 8 lying on its side, one strand before the name and one behind it. `open`: 1, it is the timeline. */
  let drop = 0
  let breath = 0
  function trace(open: number) {
    const { N, X } = film
    const way = loopOf(room, first, { sag: sag.now, clear: clear.now })
    for (let i = 0; i <= N; i++) {
      const t = (i / N) * Math.PI * 2
      const { at, across } = way(t)
      let [x, y, z] = at
      let [wx, wy, wz] = across
      y += 0.07 * one * Math.sin(time * 0.9 + 2 * t) * breath + drop
      if (open && row) {
        x = mix(x, row.x + (row.w * i) / N - W / 2, open)
        y = mix(y, H / 2 - row.y - row.h / 2, open)
        z = mix(z, 0, open)
        wx *= 1 - open
        wy = mix(wy, 1, open)
        wz *= 1 - open
      }
      X.set([x, y, z], i * 3)
      film.A.set([wx, wy, wz], i * 3)
    }
  }

  // ---------------------------------------------------------------- the film
  /** Which places of the sheet hold which picture. */
  let sheet = new Map<string, number>()
  let home = 0
  const long = (aspect: number) => PIC * aspect + GAP
  /** The projects at both ends of the loop, where nothing is before them; clear film in front of the name and behind it. */
  function thread() {
    const { S, N } = film
    const all = S[N]! / film.W
    const at = (t: number) => S[Math.round((t / (Math.PI * 2)) * N)]! / film.W
    const cells: Omit<Cell, 'x' | 'w'>[] = []
    const free = (len: number) => {
      const n = Math.max(1, Math.round(len / 1.285))
      for (let i = 0; i < n; i++) cells.push({ aspect: Math.max(0.1, (len / n - GAP) / PIC), layer: -3, id: -1 })
    }
    // Film may be spliced either way up: every picture is the right way up where it rests. (`from`: where the film begins.)
    const upright = (from: number) => {
      let x = from
      for (const c of cells) {
        const mid = x + long(c.aspect) / 2
        x += long(c.aspect)
        c.flip = mid > at(Math.PI / 2) && mid < at(1.5 * Math.PI)
      }
    }
    const near = Math.asin(clamp(((shown?.wide ?? 0) / 2 + film.W * 0.35) / loop.A, 0.5, 0.8))
    const lobe = (space: number, ids: number[]) => {
      const bag = ids.map((id) => ({ id, a: reel[id]!.aspect, pictures: reel[id]!.pictures, got: [] as number[] }))
      let used = 0
      for (let k = 0, miss = 0; bag.length && miss < bag.length && k < 40; k++) {
        const b = bag[k % bag.length]!
        if (used + long(b.a) > space) miss++
        else {
          b.got.push(sheet.get(b.pictures[b.got.length % Math.max(1, b.pictures.length)] ?? '') ?? -2)
          used += long(b.a)
          miss = 0
        }
      }
      return { used, list: bag.flatMap((b) => b.got.map((layer) => ({ aspect: b.a, layer, id: b.id }))) }
    }
    if (first) {
      // The word before the letters, our pictures at both ends, clear film behind. They are nobody's projects: no id.
      const word = signs(o.word)
      const mid = (long(16 / 9) * word.length) / 2
      word.forEach((_, i) => cells.push({ aspect: 16 / 9, layer: i, id: -1 }))
      const ours = (space: number, ids: number[]) => {
        const { used, list } = lobe(space, reel.length ? ids : [])
        return { used, list: list.map((c) => ({ ...c, id: -1 })) }
      }
      const [a, b] = [at(Math.PI - 0.7), at(Math.PI + 0.7)]
      const right = ours(a - mid, [0, 1])
      const left = ours(all - mid - b, [2, 3])
      cells.push(...right.list)
      free(all - 2 * mid - right.used - left.used)
      cells.push(...left.list)
      upright(-mid)
      f.fill(film, cells)
      home = feed = mid
      return
    }
    // The newest two at the right, the next two at the left; fewer projects go round.
    const n = reel.length
    const r0 = at(near)
    const right = lobe(at(Math.PI / 2 + 0.75) - r0, n > 2 ? [0, 1] : n ? [0] : [])
    const l1 = at(2 * Math.PI - near)
    const left = lobe(l1 - at(1.5 * Math.PI - 0.6), n > 3 ? [2, 3] : n === 3 ? [2] : n === 2 ? [1] : n ? [0] : [])
    free(r0)
    cells.push(...right.list)
    free(l1 - left.used - r0 - right.used)
    cells.push(...left.list)
    free(all - l1)
    upright(0)
    f.fill(film, cells)
    home = 0
  }
  if (first)
    signs(o.word).slice(0, SHEET).forEach((sign, i) => {
      const c = Object.assign(document.createElement('canvas'), { width: 768, height: 432 })
      const x = c.getContext('2d')!
      const [ground, ink] = PAIRS[i % PAIRS.length]!
      x.fillStyle = ground
      x.fillRect(0, 0, 768, 432)
      x.fillStyle = ink
      x.font = `800 300px ${font}`
      x.textAlign = 'center'
      const m = x.measureText(sign)
      x.fillText(sign, 384, 216 + (m.actualBoundingBoxAscent - m.actualBoundingBoxDescent) / 2)
      f.picture(i, c)
    })
  /** Where on the page a project is on the film. */
  function cellAt(id: string): Point {
    const c = film.cells.find((k) => reel[k.id]?.id === id)
    if (c)
      for (let i = 0; i <= film.N; i++) {
        const v = ((((film.S[i]! / film.W) * film.fit + film.feed) % film.period) + film.period) % film.period
        if (Math.abs(v - c.x - c.w / 2) > 0.06) continue
        const [x, y] = f.project(film.C[i * 3]!, film.C[i * 3 + 1]!, film.C[i * 3 + 2]!)
        return { x, y }
      }
    return { x: W * 0.8, y: H * 0.35 }
  }

  function measure() {
    W = room.width
    H = room.height
    f.resize()
    ;({ one, loop } = placesIn(room, first))
    f.look.wall = -2.15 * one
    f.look.quiet = first ? 0 : one
    f.look.soft = one * 0.11
    G.words = 1 - room.foot / H
    for (const key of [...names.keys()]) forget(key)
    old = null
    film.W = loop.W
    if (subject) {
      shown = nameOf(subject.name)
      shown.word.alpha = 1
      if (caught) settle(shown)
      round(shown)
      sag.now = sag.to
      clear.now = clear.to
    }
    trace(0)
    f.lay(film)
    thread()
    if (hung) G.fitNow = cover(hung.aspect)
  }
  const cover = (a: number): [number, number, number, number] => {
    const p = W / H
    return a > p ? [p / a, 1, 0.5, 0.5] : [1, a / p, 0.5, 1 - a / p / 2 - (1 - a / p) * (a < 1 ? 0.42 : 0.5)]
  }

  // ---------------------------------------------------------------- the key: it spreads from where it was called
  const reached = (p: Point, late = 0) => G.go >= 1 || (G.go > late && Math.hypot((p.x - G.from[0]) * (W / H), p.y - G.from[1]) < (G.go - late) * (Math.hypot(W / H, 1) + 0.35) + 0.02)
  const dress = () => o.onDress((p) => (reached(p) ? G.now : G.was)[0] > 0.5)
  let since = 0
  let takes = SPREAD
  let next: { to: Subject; pic: Seen | null; from: Point } | null = null
  let asked = 0
  /** What hangs on the wall now: a picture's address, or the green. */
  let up: string | null = null

  /** `sudden`: it hangs there at once, nothing spreads. */
  function key(to: Subject, pic: Seen | null, from: Point, sudden = false) {
    still = sudden
    const changed = !shown || to.name !== subject?.name
    subject = to
    G.was = [...G.now]
    G.fitWas = [...G.fitNow]
    hung = pic
    up = pic ? to.cover : null
    f.swap()
    // What played belongs to the one before.
    clearTimeout(watch)
    video.pause()
    playing = false
    if (pic) {
      f.live(pic.img)
      G.fitNow = cover(pic.aspect)
      G.now = [1, pic.hung.dim, pic.hung.soft, mix(pic.hung.dim, 1, 0.62)]
      if (to.loop) video.src = to.loop
    } else G.now = [0, 1, 0, 0]
    G.from = [from.x / W, 1 - from.y / H]
    G.go = sudden ? 1 : 0
    since = performance.now()
    if (changed) {
      // One name turns away and the next one in, where the edge of the key goes by.
      if (old && old !== shown) old.word.alpha = 0
      old = shown
      shown = nameOf(to.name)
      shown.word.alpha = 1
      shown.loose.forEach((l) => {
        l.gone = sudden && !held ? 0 : 1
        l.way = -1
      })
      old?.loose.forEach((l) => (l.way = 1))
      round(shown)
    }
    wake()
  }
  function spread(now: number): boolean {
    if (G.go >= 1) return false
    G.go = clamp(inOut(clamp((now - since) / (next ? Math.min(takes, 420) : takes))))
    dress()
    if (G.go < 1) return true
    if (next) {
      const n = next
      next = null
      key(n.to, n.pic, n.from)
    } else play(PLAY)
    return true
  }

  // ---------------------------------------------------------------- the clock: it runs only while something moves
  /** Calls the next drawing off; null: none is asked for. */
  let coming: (() => void) | null = null
  let last = 0
  let idle = 0
  let begun = 0
  /** In this picture all goes to its place at once. */
  let still = false
  let greeted = o.greet !== 'fall'
  let caught = o.greet !== 'fall'
  let held = o.greet === 'held'
  /** When the letters that waited began to come. */
  let rose = -Infinity
  let hand: Hand | null = null
  let over: ReturnType<typeof hit> = null
  let pull: { i: number; ox: number; oy: number } | null = null
  let feed = 0
  let speed = 0
  let row: Rect | null = null
  let leaving = 0
  const wake = () => {
    idle = 0
    if (coming || closed) return
    last = performance.now()
    coming = nextPicture(tick)
  }
  function turn(dt: number): boolean {
    let moves = false
    // A new letter comes in where the old one has gone.
    const taken = old && old !== shown && old.word.alpha > 0 ? old.loose.filter((l) => l.gone < 0.8) : []
    for (const n of new Set([old, shown])) {
      if (!n || n.word.alpha <= 0) continue
      const mine = n === shown
      const { unit, word, swing } = n
      const near = hand && mine && !pull ? { x: (hand.x - word.at[0]) / unit, y: (hand.y - word.at[1]) / unit, vx: hand.vx / unit, vy: hand.vy / unit } : null
      swing.step(dt, near)
      if (!swing.asleep && !(near && swing.still)) moves = true
      let left = 0
      for (const l of n.loose) {
        const here = reached({ x: 0.5 + (word.at[0] + l.x0) / W, y: 0.5 + (word.at[1] + l.y0) / H }, mine && old !== shown ? 0.09 : 0)
        // After the opening they come one after the other.
        const late = mine && (held || performance.now() - rose < l.body.order * 26)
        if (late && !held) moves = true
        const free = !late && !(l.gone === 1 && taken.some((t) => Math.abs(t.x0 - l.x0) < (t.w + l.w) * 0.42))
        const to = (here ? mine && free : !mine || old === shown) && !late ? 0 : 1
        if (l.gone !== to) {
          l.gone = to > l.gone ? Math.min(1, l.gone + dt * 8) : Math.max(0, l.gone - dt * 5)
          moves = true
          if (l.gone === 0) l.body.v[1]! += l.way * 2.2
        }
        const q = l.body.q as [number, number, number, number, number, number]
        l.on = l.gone < 0.97 ? 1 : 0
        left += l.on
        l.x = l.x0 + q[3] * unit
        l.y = l.y0 + q[4] * unit
        l.q = [q[0], q[1] + l.way * l.gone * l.gone * 1.57, q[2], q[5] * unit - l.gone * unit * 0.8]
      }
      if (!left && !mine) {
        word.alpha = 0
        old = shown
      }
    }
    return moves
  }
  function run(dt: number): boolean {
    let moves = true
    if (!pull) {
      // Pulled along, it runs; let go, it comes home.
      for (let k = 0; k < 4; k++) {
        speed += (((home - feed) * 42 - speed * 7.5) * dt) / 4
        feed += (speed * dt) / 4
      }
      if (Math.abs(speed) < 0.002 && Math.abs(home - feed) < 0.0008) {
        feed = home
        speed = 0
        moves = false
      }
    } else {
      const { D, V, S, N } = film
      const L = S[N]!
      for (let i = 0; i <= N; i++) {
        let d = Math.abs(S[i]! - S[pull.i]!)
        d = Math.min(d, L - d)
        const g = Math.exp(-((d / (film.W * 2.1)) ** 2))
        if (g < 0.02) continue
        const k = g * Math.min(1, dt * 60) * 16
        V[i * 3]! += (pull.ox - D[i * 3]!) * k
        V[i * 3 + 1]! += (pull.oy - D[i * 3 + 1]!) * k
      }
    }
    film.feed = feed
    return moves
  }
  /** The film has fallen into the name: the letters feel it. */
  function land() {
    caught = true
    if (!shown) return
    shown.swing.asleep = true
    shown.swing.ripple()
    for (let i = 0; i <= film.N; i++) film.V[i * 3 + 1]! -= (150 + 120 * Math.sin(i * 0.05)) * (one / 80)
  }
  const pace = new Pace(o.beat)
  function tick(now: number) {
    coming = null
    if (closed) return
    const slow = time < 0.4 || held || o.weak ? null : pace.frame(now - last)
    if (slow === 'calm') f.calmer()
    if (slow === 'stop') return o.onGiveUp('slow')
    const dt = clamp((now - last) / 1000, 0.001, 0.033)
    last = now
    begun ||= now
    time = (now - begun) / 1000
    let more = spread(now)
    // It falls in; the name catches it; then the project is keyed in from its own place on the film.
    drop = 0
    if (!caught) {
      const k = clamp((time - 0.1) / 0.42)
      drop = (1 - k * k) * (H * 0.62 + loop.B)
      more = true
      if (k >= 1) land()
    }
    if (!greeted && time > 0.72) {
      greeted = true
      if (wanted) show(wanted.to, wanted.from ?? cellAt(wanted.to.id))
      more = true
    }
    if (playing && video.readyState >= 2 && G.go >= 1 && hung) f.live(video)
    const calm = playing || G.go < 1 ? 1 : 0
    if (Math.abs(breath - calm) > 0.01) {
      breath += (calm - breath) * Math.min(1, dt * 1.6)
      more = true
    } else breath = calm
    if (shown && reached({ x: 0.5, y: 0.5 + shown.word.at[1] / H })) shine(still ? 1 : clamp(dt * 9))
    const open = smooth(leaving)
    film.W = open && row ? mix(loop.W, row.h, open) : loop.W
    if (open) for (const n of [old, shown]) if (n?.word.alpha) n.word.alpha = Math.max(0.011, 1 - leaving * 3)
    for (const s of [sag, clear]) {
      const d = s.to - s.now
      if (Math.abs(d) > 0.3 && !still) {
        s.now += d * Math.min(1, dt * 7)
        more = true
      } else s.now = s.to
    }
    trace(open)
    more = run(dt) || more
    more = turn(dt) || more
    more = f.step(dt, pull || !hand ? null : { ...hand, vx: hand.vx * 0.32, vy: hand.vy * 0.32 }) || more
    if (hand) {
      hand.vx *= 0.8
      hand.vy *= 0.8
    }
    film.hover = over?.cell?.id ?? -1
    f.draw()
    still = false
    if (ready) {
      ready = false
      canvas.style.visibility = ''
      o.onReady()
    }
    idle = more || playing || leaving > 0 || time < 1 ? 0 : idle + 1
    // (The light goes over a moment longer.)
    if (idle < 40 && !document.hidden) coming = nextPicture(tick)
  }

  // ---------------------------------------------------------------- the picture plays for a few seconds, then stands
  let playing = false
  let stopAt = 0
  let watch = 0
  function play(ms: number) {
    if (closed || !subject?.loop || !hung) return
    stopAt = performance.now() + ms
    if (playing) return
    playing = true
    if (video.currentTime === 0) video.currentTime = subject.loopFrom
    video.play().catch(() => (playing = false))
    wake()
    const look = () => {
      if (playing && !document.hidden) {
        const over = performance.now() - stopAt
        if (over < 0) return void (watch = window.setTimeout(look, 250))
        // It comes to rest on the cover, not in the middle of a movement. (A video that hangs is not waited for.)
        const left = untilCover(video.currentTime, subject?.loopFrom ?? 0, video.duration)
        if (left > 40 && over < 8000) return void (watch = window.setTimeout(look, Math.min(left, 250)))
      }
      video.pause()
      playing = false
    }
    look()
  }
  video.onloadedmetadata = () => (video.currentTime = subject?.loopFrom ?? 0)
  video.onerror = () => (playing = false)

  // ---------------------------------------------------------------- the hand
  const at = (e: PointerEvent): Point => ({ x: e.clientX - box().left - W / 2, y: H / 2 - e.clientY + box().top })
  const box = () => canvas.getBoundingClientRect()
  const control = (e: Event) => (e.target as Element).closest?.('button, input, a, .home-all, [role=menu], [role=dialog]') ?? null
  let dwell = 0
  let dwelt: string | null = null
  let moved = 0
  let grab: { moved: number; x: number; y: number; cell: Cell | null } | null = null
  const rest = (id: string | null) => {
    if (id === dwelt) return
    clearTimeout(dwell)
    dwelt = id
    if (id !== null) dwell = window.setTimeout(() => o.onPoint(id), 200)
  }
  const idOf = (c: Cell | null | undefined) => (c && c.id >= 0 ? (reel[c.id]?.id ?? null) : null)
  function onMove(e: PointerEvent) {
    if (leaving) return
    const p = at(e)
    const was = hand
    const now = performance.now()
    const gap = Math.max(8, now - moved)
    moved = now
    hand = { ...p, vx: was ? clamp(((p.x - was.x) / gap) * 1000, -2400, 2400) : 0, vy: was ? clamp(((p.y - was.y) / gap) * 1000, -2400, 2400) : 0 }
    if (grab && pull && was) {
      const [mx, my] = [p.x - was.x, p.y - was.y]
      grab.moved += Math.hypot(mx, my)
      const { C, N } = film
      const [a, b] = [((pull.i - 4 + N) % N) * 3, ((pull.i + 4) % N) * 3]
      const l = Math.hypot(C[b]! - C[a]!, C[b + 1]! - C[a + 1]!) || 1
      const [tx, ty] = [(C[b]! - C[a]!) / l, (C[b + 1]! - C[a + 1]!) / l]
      const d = mx * tx + my * ty
      feed -= (d / film.W) * film.fit
      speed = mix(speed, clamp((-d / film.W / gap) * 1000, -9, 9), 0.4)
      const far = (v: number) => (v / (1 + Math.abs(v) / (one * 1.6))) * 1.3
      grab.x += mx - d * tx * 0.8
      grab.y += my - d * ty * 0.8
      pull.ox = far(grab.x)
      pull.oy = far(grab.y)
    } else {
      const b = box()
      over = control(e) ? null : hit(f, film, e.clientX - b.left, e.clientY - b.top)
      rest(idOf(over?.cell))
    }
    page.style.cursor = pull ? 'grabbing' : control(e) ? '' : idOf(over?.cell) ? 'pointer' : over ? 'grab' : ''
    play(6000)
    wake()
  }
  function onDown(e: PointerEvent) {
    if (e.button || control(e) || leaving || !shown) return
    const b = box()
    const h = hit(f, film, e.clientX - b.left, e.clientY - b.top)
    const p = at(e)
    const [x, y] = [(p.x - shown.word.at[0]) / shown.unit, (p.y - shown.word.at[1]) / shown.unit]
    if (h && !(shown.swing.at(x, y) && h.z < 0 && !idOf(h.cell))) {
      grab = { moved: 0, x: 0, y: 0, cell: h.cell }
      pull = { i: h.i, ox: 0, oy: 0 }
    } else shown.swing.press(x, y)
    wake()
  }
  function onUp() {
    const g = grab
    grab = pull = null
    shown?.swing.release()
    const id = g && g.moved < 5 ? idOf(g.cell) : null
    if (id) o.onOpen(id)
    wake()
  }
  function onLeave() {
    hand = null
    over = null
    rest(null)
    wake()
  }
  /** A click or a key ends the opening. */
  function skip() {
    if (greeted || held) return
    caught = greeted = true
    if (shown) settle(shown)
    if (wanted) show(wanted.to, wanted.from, true)
    wake()
  }
  const onShown = () => {
    if (!document.hidden) wake()
  }
  const lost = (e: Event) => {
    e.preventDefault()
    if (!closed) o.onGiveUp('lost')
  }
  page.addEventListener('pointermove', onMove)
  page.addEventListener('pointerdown', onDown)
  page.addEventListener('pointerleave', onLeave)
  window.addEventListener('pointerup', onUp)
  window.addEventListener('pointercancel', onUp)
  window.addEventListener('pointerdown', skip, true)
  window.addEventListener('keydown', skip, true)
  document.addEventListener('visibilitychange', onShown)
  canvas.addEventListener('webglcontextlost', lost)
  function deaf() {
    page.removeEventListener('pointermove', onMove)
    page.removeEventListener('pointerdown', onDown)
    page.removeEventListener('pointerleave', onLeave)
    window.removeEventListener('pointerup', onUp)
    window.removeEventListener('pointercancel', onUp)
    window.removeEventListener('pointerdown', skip, true)
    window.removeEventListener('keydown', skip, true)
    document.removeEventListener('visibilitychange', onShown)
    page.style.cursor = ''
    clearTimeout(dwell)
    clearTimeout(watch)
  }

  // ---------------------------------------------------------------- what the page asks for
  let wanted: { to: Subject; from: Point | null } | null = null
  /** Hangs this on the wall, spreading from a point of the page (none: from its place on the film). */
  function show(to: Subject, from: Point | null = null, sudden = false) {
    wanted = { to, from }
    if (!shown) {
      if (greeted) sudden = true
      else ready = true
      // The first name stands on the bare wall until its picture is keyed in.
      subject = to
      shown = nameOf(to.name)
      shown.word.alpha = 1
      shown.loose.forEach((l) => {
        l.gone = held ? 1 : caught ? 0 : 0.6
        l.way = -1
      })
      old = shown
      round(shown)
      sag.now = sag.to
      clear.now = clear.to
      trace(0)
      f.lay(film)
      thread()
      wake()
    }
    if (!greeted) {
      if (to.cover) void look(to.cover)
      return
    }
    const mine = ++asked
    const go = (pic: Seen | null) => {
      if (mine !== asked || closed) return
      if (sudden) ready = canvas.style.visibility === 'hidden'
      if ((pic ? to.cover : null) === up && to.name === subject?.name && !next) {
        subject = to
        wake()
        return dress()
      }
      const start = from ?? cellAt(to.id)
      if (G.go < 1 && !sudden) next = { to, pic, from: start }
      else key(to, pic, start, sudden)
      dress()
    }
    if (to.cover) void look(to.cover).then(go)
    else go(null)
  }
  // Hidden until there is something to see.
  let ready = false
  canvas.style.visibility = 'hidden'
  measure()
  shine(1)

  return {
    canvas,
    show,
    dress,
    /** Held so far (`greet: 'held'`), it goes on: the letters come and the picture plays. */
    begin() {
      if (!held) return
      held = false
      rose = performance.now()
      land()
      play(PLAY)
      wake()
    },
    /** The page was measured anew. */
    place(to: Room) {
      room = to
      measure()
      dress()
      wake()
    },
    /** What is on the film: the newest four, each with its pictures. */
    async reel(list: OnFilm[]) {
      const four = list.slice(0, 4)
      // The word's letters have the first places of the sheet.
      const taken = first ? signs(o.word).length : 0
      const all = [...new Set(four.flatMap((p) => p.pictures))].slice(0, SHEET - taken)
      const imgs = await Promise.all(all.map(load))
      if (closed) return
      sheet = new Map()
      imgs.forEach((img, i) => {
        if (!img) return
        f.picture(taken + i, img)
        sheet.set(all[i]!, taken + i)
      })
      reel = four.map((p) => ({ ...p, pictures: p.pictures.filter((x) => sheet.has(x)) }))
      thread()
      wake()
    },
    /** Gets these ready while nobody waits, so that they are there at once: a name, a picture. */
    soon(list: Pick<Subject, 'name' | 'cover'>[]) {
      const rest = list.slice(0, 5)
      const one = () => {
        const s = rest.shift()
        if (!s || closed || leaving) return
        if (G.go >= 1 && greeted) {
          nameOf(s.name)
          if (s.cover) void look(s.cover)
        } else rest.unshift(s)
        setTimeout(() => requestIdleCallback(one, { timeout: 1500 }), 200)
      }
      setTimeout(one, 1200)
    },
    /** The page is under something: nothing moves there. */
    quiet(on: boolean) {
      if (on) onLeave()
    },
    /** What is on the wall now, as it is seen: for the way into the editor. */
    picture(): { image: CanvasImageSource; aspect: number; dim: number } | null {
      if (!hung) return null
      let image: CanvasImageSource = hung.img
      if (playing && video.readyState >= 2) {
        const c = Object.assign(document.createElement('canvas'), { width: video.videoWidth, height: video.videoHeight })
        c.getContext('2d')?.drawImage(video, 0, 0)
        image = c
      }
      return { image, aspect: hung.aspect, dim: hung.hung.dim }
    },
    /** The film lies down where the timeline is, and everything is given back. */
    leave(to: Rect, ms: number): Promise<void> {
      deaf()
      video.pause()
      playing = false
      hand = null
      f.look.ground = null
      row = to
      const from = performance.now()
      return new Promise((done) => {
        const go = () => {
          leaving = clamp((performance.now() - from) / ms, 0.0001, 1)
          if (leaving < 1 && !closed) return void requestAnimationFrame(go)
          close()
          done()
        }
        go()
        wake()
      })
    },
    close,
    /** For our own checks. */
    get state() {
      return { drawing: coming !== null, playing, go: G.go, greeted, up, time }
    },
  }

  function close() {
    if (closed) return
    closed = true
    coming?.()
    coming = null
    deaf()
    video.removeAttribute('src')
    video.load()
    seen.clear()
    f.dispose()
    canvas.remove()
  }
}
