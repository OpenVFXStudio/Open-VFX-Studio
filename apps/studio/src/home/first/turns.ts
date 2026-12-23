// Which of the first screen's effects comes next, and for how long it stays.

/** All of them, over and over, in an order that chance gives once: none comes again before all the others have. */
export function inTurn<T>(all: readonly T[], random: () => number = Math.random): () => T {
  const order = [...all]
  for (let i = order.length - 1; i > 0; i--) {
    const k = Math.floor(random() * (i + 1))
    ;[order[i], order[k]] = [order[k]!, order[i]!]
  }
  let at = 0
  return () => order[at++ % order.length]!
}

/** A hand has played with it when it moved less than this ago, in seconds; such a one stays so much longer at most. */
const PLAYS = 2.5
const LONGER = 20

/** Whether it still stands: `stood` since it was all there, `time` how long it is to; `played`: since the hand last moved. */
export const stands = (stood: number, time: number, hand: { played: number; holds: boolean }) => stood < time || hand.holds || (hand.played < PLAYS && stood < time + LONGER)
