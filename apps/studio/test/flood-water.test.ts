import { describe, expect, it } from 'vitest'
import { FILLS, Water } from '../src/home/first/flood/water'

const DT = 1 / 60
const FLOOR = -5
const chance = () => {
  let seed = 1
  return () => (seed = (seed * 16807) % 2147483647) / 2147483647
}
/** The flood of the home screen in a window half as wide as `half`, before anything is in it. */
const flood = (half: number, lite = false) => {
  const thrown: { x: number; y: number }[] = []
  const water: Water = new Water(lite ? 120 : 360, lite, { throw: (x, y) => void thrown.push({ x, y: y - water.at(x) }), strike: () => undefined }, chance())
  water.size({ half, floor: FLOOR, full: 10 }, [])
  water.reset()
  return { water, thrown }
}
/** How far the line moves at most from one picture to the next, the first break-in aside. */
const jump = (pictures: Iterable<Float32Array>) => {
  let was: Float32Array | null = null
  let most = 0
  for (const line of pictures) {
    line.forEach((y, i) => (most = was ? Math.max(most, Math.abs(y - was[i]!)) : 0))
    was = Float32Array.from(line)
  }
  return most
}

describe('the flood of the home screen', () => {
  // It fell upwards: thrown up at a wall it stood 3 to 4 units higher from one picture to the next, a quarter of the
  // window (seen while making the intro film, 2026-12-25).
  it.each([
    [6, false],
    [8, false],
    [11, false],
    [8, true],
  ])('climbs the walls instead of standing there at once (half %d, lite %s)', (half, lite) => {
    const { water, thrown } = flood(half, lite)
    const rise = function* () {
      for (let T = 0.4; T < FILLS; T += DT) {
        water.fill(DT, T)
        water.draw(0)
        yield water.line
      }
    }
    for (let T = 0; T < 0.4; T += DT) water.fill(DT, T)
    water.draw(0)
    thrown.length = 0
    expect(jump(rise())).toBeLessThan(1.3)
    // It is full in the end, and at the walls no drop hangs in the air over a wave that is not there yet.
    expect(Math.min(...water.line)).toBeGreaterThan(FLOOR + 9)
    expect(Math.max(...thrown.filter((d) => Math.abs(d.x) > 0.9 * half).map((d) => d.y))).toBeLessThan(1)
    // Undone, it goes down as it rose.
    const back = function* () {
      for (let T = FILLS; T > 0.4; T -= DT) {
        water.recall(T)
        water.draw(0)
        yield water.line
      }
    }
    expect(jump(back())).toBeLessThan(1.3)
  })
})
