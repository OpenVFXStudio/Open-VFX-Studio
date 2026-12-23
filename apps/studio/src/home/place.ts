// Where the name and the film stand on the wall, for the still page and the moving one alike.

/** The page, and the room between the title bar and Continue, in px from the page's top left. */
export type Room = { width: number; height: number; top: number; foot: number }

export type Places = {
  /** The website's measure: the page is 14.8 of it across, or 10 down. */
  one: number
  /** The film's loop, an 8 on its side: half its length and height, how far it comes forward, how wide the film is. */
  loop: { A: number; B: number; Z: number; W: number }
  /** The loop's middle, from the page's top. */
  middle: number
  /** The room for the name; from `large` px on, its letters stand on one line. */
  name: { width: number; height: number; large: number }
}

/** `first`: before the first project, all of it stands in the page's middle. */
export function placesIn(room: Room, first: boolean): Places {
  const one = Math.min(room.width / 14.8, room.height / 10)
  const high = room.foot - room.top
  const W = first ? 0.92 * one : Math.min(1.2 * one, high * 0.215)
  const A = Math.min(6.7 * one, room.width / 2 - W * 0.62)
  const B = Math.max(W * 0.4, Math.min((first ? 1.5 : 1.62) * one, high / 2 - W * 0.55))
  return {
    one,
    loop: { A, B, Z: 1.7 * one, W },
    // It hangs over the words and never reaches them; the name's foot is a little above its own.
    middle: first ? room.top + high / 2 : room.foot - B - W * 0.5,
    name: first ? { width: 9.2 * one, height: Math.min(5.4 * one, high * 0.9), large: Infinity } : { width: Math.min(9.4 * one, room.width * 0.62), height: Math.min(high - 34, 3.7 * one), large: 1.12 * one },
  }
}

/** The middle of a name `high` px high, from the page's top: low, so that the picture above it is free. */
export const nameAt = (room: Room, first: boolean, high: number): number => (first ? placesIn(room, true).middle : room.foot - 14 - high / 2)

type V3 = [number, number, number]
/** How the loop hangs round a name: how low its crossing comes, and from where on it may come forward. */
export type Round = { sag: number; clear: number }
/** For a name whose middle is `at` px from the page's top and which is `wide` px wide. */
export function roundOf(room: Room, first: boolean, at: number, wide: number): Round {
  const { one, middle } = placesIn(room, first)
  return first ? { sag: 0, clear: 0 } : { sag: Math.max(0, at - middle), clear: wide / 2 - one * 0.1 }
}

const smooth = (x: number) => {
  const t = Math.min(1, Math.max(0, x))
  return t * t * (3 - 2 * t)
}
/**
 * The site's loop as it hangs here: an 8 on its side, one strand before the name and one behind it. For `t` of 0 to 2π:
 * where it is (px from the page's middle, y up, z towards the eye) and the way across the film.
 */
export function loopOf(room: Room, first: boolean, { sag, clear }: Round): (t: number) => { at: V3; across: V3 } {
  const { one, middle, loop } = placesIn(room, first)
  const { A, B, Z } = loop
  const mix = (a: number, b: number, k: number) => a + (b - a) * k
  const off = (t: number) => B * Math.sin(2 * t) - sag * Math.cos(t) ** 2
  // However low its crossing hangs, it does not come down to the words.
  let low = B
  for (let t = 1.5 * Math.PI; t < 2.4 * Math.PI; t += 0.05) low = Math.max(low, -off(t), -off(t - Math.PI / 2 - 0.9))
  const way = (t: number): V3 => {
    const x = A * Math.sin(t)
    const v = off(t)
    const z = first ? Z * Math.cos(t) : Math.cos(t) > 0 ? mix(-1.15 * one, 0.2 * one, smooth((Math.abs(x) - clear * 0.8) / (A - clear * 0.8))) : mix(-1.8 * one, 0.2 * one, Math.sin(t) ** 2)
    return [x, v < 0 ? (v * B) / low : v, z]
  }
  return (t) => {
    const [x, y, z] = way(t)
    const [xa, ya] = way(t - 0.01)
    const [xb, yb] = way(t + 0.01)
    const l = Math.hypot(xb - xa, yb - ya) || 1
    const lean = 0.62 + 0.3 * Math.sin(2 * t + 0.5)
    return { at: [x, y + room.height / 2 - middle, z], across: [((ya - yb) / l) * Math.cos(lean), ((xb - xa) / l) * Math.cos(lean), Math.sin(lean)] }
  }
}
