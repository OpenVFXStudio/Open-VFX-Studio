// Which of the first screen's effects comes next, and for how long it stays.

/** At random, all of them before one comes again, and none twice in a row. */
export function inTurn<T>(all: readonly T[], random: () => number = Math.random): () => T {
  let bag: T[] = []
  let last: T | undefined
  return () => {
    if (!bag.length) {
      bag = [...all]
      for (let i = bag.length - 1; i > 0; i--) {
        const k = Math.floor(random() * (i + 1))
        ;[bag[i], bag[k]] = [bag[k]!, bag[i]!]
      }
      // (Taken from the end: the first of this round is not the last of the one before.)
      if (bag.length > 1 && bag.at(-1) === last) {
        const k = Math.floor(random() * (bag.length - 1))
        ;[bag[bag.length - 1], bag[k]] = [bag[k]!, bag[bag.length - 1]!]
      }
    }
    return (last = bag.pop()!)
  }
}

/** A hand has played with it when it moved less than this ago, in seconds; such a one stays so much longer at most. */
const PLAYS = 2.5
const LONGER = 20

/** Whether it still stands: `stood` since it was all there, `time` how long it is to; `played`: since the hand last moved. */
export const stands = (stood: number, time: number, hand: { played: number; holds: boolean }) => stood < time || hand.holds || (hand.played < PLAYS && stood < time + LONGER)
