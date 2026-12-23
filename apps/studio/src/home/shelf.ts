// The row of projects at the foot of the home screen: how wide a card is, and how many fit.

/** A card is as wide as its picture is, but never so narrow that its name is lost nor so wide that it fills the row. */
export const cardShape = (aspect: number): number => Math.min(2.4, Math.max(0.5625, aspect))
/** The least a card is wide for its name, of its picture's height. */
const LEAST = 0.95

/** How many cards of these shapes fit into `room` px, whole. When not all do, `more` px are kept for the button that shows
 *  the rest. One is always shown. */
export function cardsThatFit(aspects: readonly number[], room: number, high: number, gap: number, more: number): number {
  const wide = aspects.map((a) => Math.max(LEAST, cardShape(a)) * high)
  const count = (space: number) => {
    let used = -gap
    let n = 0
    for (const w of wide) {
      used += w + gap
      if (used > space + 0.5) break
      n++
    }
    return n
  }
  const all = count(room)
  return all === wide.length ? all : Math.max(1, count(room - more - gap))
}
