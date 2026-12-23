// The first screen's effects take turns: only their order is by chance, and none comes again before all the others have.
import { expect, it } from 'vitest'
import { inTurn, stands } from '../src/home/first/turns'

it('the order is by chance, and is then kept: none comes again before all the others have', () => {
  let n = 7
  const random = () => (n = (n * 16807) % 2147483647) / 2147483647
  const orders = new Set<string>()
  for (let start = 0; start < 100; start++) {
    const next = inTurn(['flood', 'night', 'hole'], random)
    const came = Array.from({ length: 12 }, next)
    for (let i = 0; i + 3 <= 12; i++) expect([...came.slice(i, i + 3)].sort()).toEqual(['flood', 'hole', 'night'])
    orders.add(came.slice(0, 3).join())
  }
  expect(orders.size).toBe(6)
})

it('each stands its time; while a hand plays with it, longer, but not for ever, and never goes out of a hand that holds something', () => {
  const calm = { played: 99, holds: false }
  expect([stands(9.9, 10, calm), stands(10, 10, calm)]).toEqual([true, false])
  expect([stands(12, 10, { played: 1, holds: false }), stands(12, 10, { played: 3, holds: false })]).toEqual([true, false])
  expect([stands(31, 10, { played: 0, holds: false }), stands(31, 10, { played: 0, holds: true })]).toEqual([false, true])
})
