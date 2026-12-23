import { describe, expect, it } from 'vitest'
import { levelFor, Pace, STEP, tick, toRgba } from '../src/opening/work.js'

describe('how much work the film may be', () => {
  const card = (cheap: number, dear: number) => {
    const asked: number[] = []
    return { asked, probe: (l: number) => (asked.push(l), cheap + (dear - cheap) * l) }
  }
  it('all of it on a quick card, less on a slower one, none on one that cannot', () => {
    expect(levelFor(card(0.5, 5).probe)).toBe(1)
    expect(levelFor(card(1, 17).probe)).toBe(0.6)
    expect(levelFor(card(2, 60).probe)).toBe(0.15)
    expect(levelFor(card(4, 400).probe)).toBe(0)
    expect(levelFor(card(20, 200).probe)).toBeNull()
  })
  it('a slow card is asked for the cheapest only: the test itself must not hold OVS up', () => {
    for (const cheap of [8, 30]) {
      const c = card(cheap, 500)
      levelFor(c.probe)
      expect(c.asked).toEqual([0])
    }
  })

  it('steps down when pictures come late again and again, not for one of them', () => {
    const p = new Pace(1)
    for (const gap of [16, 60, 16, 16, 16, 16, 16]) p.frame(gap)
    expect(p.level).toBe(1)
    for (let i = 0; i < 3; i++) p.frame(40)
    expect(p.level).toBe(0.6)
    for (let i = 0; i < 40; i++) p.frame(40)
    expect(p.level).toBe(0)
  })
})

it('a late picture skips nothing of the film', () => {
  expect(tick(1, 16)).toBeCloseTo(1.016)
  expect(tick(1, 400)).toBeCloseTo(1 + STEP)
})

it('gives the canvas red where Electron has blue', () => {
  expect([...toRgba(new Uint8Array([1, 2, 3, 255, 250, 128, 0, 255]))]).toEqual([3, 2, 1, 255, 0, 128, 250, 255])
})
