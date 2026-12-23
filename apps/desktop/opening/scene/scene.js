// The opening as the shell's page drives it (the shape: apps/desktop/opening/scene/scene.d.ts). All of time comes from outside.
import { wind, RUSH, REST, HAND, BACK } from './wind.js'

export function open({ canvas, place, radius }) {
  const film = wind(canvas, place, radius)
  if (!film) return null
  const bare = new OffscreenCanvas(place.w, place.h), pen = bare.getContext('2d'); pen.fillStyle = '#1d1e21'; pen.fillRect(0, 0, place.w, place.h)
  /** The film is wound to its end before it is pulled tight, however early the studio is ready. */
  const handAt = (ready) => Math.max(0, RUSH + REST - ready) + HAND
  const draw = (t, go, level, through) => {
    if (go >= 0 && go >= handAt(t - go) + BACK) return film.clear()
    film.draw(t, go < 0 ? 1e9 : Math.max(t - go, RUSH + REST), { most: Math.round(1 + 39 * level), taps: level < 0.5 ? 4 : undefined, back: !through })
  }
  return {
    handAt, tail: BACK, draw,
    prepare() { film.home(bare, false); film.warm() },
    back: (picture) => (picture ? film.home(picture, true) : film.home(bare, false)),
    probe(level) { draw(0.06, -1, level); film.finish(); film.clear() },
    dispose: () => film.dispose(),
  }
}
