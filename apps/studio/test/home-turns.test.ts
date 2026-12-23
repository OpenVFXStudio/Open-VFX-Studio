// The first screen's effects take turns: at random, but none twice in a row, and all of them before one comes again.
import { expect, it } from 'vitest'
import { inTurn, stands } from '../src/home/first/turns'

it('all of them come in every round, in another order, and none right after itself', () => {
  let n = 7
  const next = inTurn(['flood', 'night', 'hole'], () => (n = (n * 16807) % 2147483647) / 2147483647)
  const came = Array.from({ length: 300 }, next)
  for (let i = 0; i < 300; i += 3) expect([...came.slice(i, i + 3)].sort()).toEqual(['flood', 'hole', 'night'])
  for (let i = 1; i < 300; i++) expect(came[i]).not.toBe(came[i - 1])
  expect(new Set(Array.from({ length: 100 }, (_, i) => came.slice(i * 3, i * 3 + 3).join())).size).toBe(6)
})

it('each stands its time; while a hand plays with it, longer, but not for ever, and never goes out of a hand that holds something', () => {
  const calm = { played: 99, holds: false }
  expect([stands(9.9, 10, calm), stands(10, 10, calm)]).toEqual([true, false])
  expect([stands(12, 10, { played: 1, holds: false }), stands(12, 10, { played: 3, holds: false })]).toEqual([true, false])
  expect([stands(31, 10, { played: 0, holds: false }), stands(31, 10, { played: 0, holds: true })]).toEqual([false, true])
})
