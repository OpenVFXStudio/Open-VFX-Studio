// STAND-IN (mock-up b, "the film winds the window") until the dark one (b2) replaces this whole folder. The shape of a scene:
// scene.d.ts.
import { wind, RUSH, HAND } from './wind.js'

/** Plain cells: the mock-up has pictures of its own, the stand-in none. */
const cell = (colour) => {
  const c = new OffscreenCanvas(384, 384)
  const x = c.getContext('2d')
  x.fillStyle = colour
  x.fillRect(0, 0, 384, 384)
  return c
}

export function open({ canvas, place, scale }) {
  const rect = { x: place.x / scale, y: place.y / scale, w: place.w / scale, h: place.h / scale }
  const film = wind(canvas, rect, ['#0a7a4c', '#0fa868', '#e9f5e4', '#1c4f3c'].map(cell))
  if (!film) return null
  const bare = new OffscreenCanvas(place.w, place.h)
  const ground = bare.getContext('2d')
  ground.fillStyle = '#1d1e21'
  ground.fillRect(0, 0, place.w, place.h)
  const work = (level) => ({ most: Math.round(1 + 39 * level), n: level === 0 ? 1 : 0, taps: level < 0.5 ? 5 : undefined })
  const draw = (t, go, level, through) => (through ? wipe() : film.draw(t, go < 0 ? 1e9 : t - go, work(level)))
  const wipe = () => {
    const { g } = film
    g.bindFramebuffer(g.FRAMEBUFFER, null)
    g.clearColor(0, 0, 0, 0)
    g.clear(g.COLOR_BUFFER_BIT)
  }
  return {
    handAt: () => HAND,
    tail: 0,
    prepare() {
      film.home(bare)
      // The rush, the wait, the jerk, the turning rows: every program with everything it reads.
      for (const [t, go] of [[0.1, -1], [RUSH * 0.8, -1], [RUSH + 0.3, -1], [RUSH + 0.05, 0.05], [RUSH + 0.3, 0.3]]) draw(t, go, 0.1)
      film.finish()
      wipe()
    },
    back: (picture) => film.home(picture ?? bare),
    draw,
    probe(level) {
      draw(0.2, -1, level)
      film.finish()
    },
    dispose: () => film.dispose(),
  }
}
