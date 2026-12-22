// "One colour only" (pick.ts) against conformance/grade/pick.json, which the Rust twin checks too, and what counts as near.
import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { PICK_SIZE, pickAt, pickAxes, pickLevel, pickScale, pickTable, type PickFields, type PickValues } from '../src/pick.js'

type Case = { name: string; color: PickFields; frame: number; expect: { pick: PickValues; sum: number; some: number[]; levels: number[] } }
const cases = JSON.parse(readFileSync(new URL('../../../conformance/grade/pick.json', import.meta.url), 'utf8')) as Case[]

/** The distance of colour `of` from `pick`, 0..1 and beyond. */
function far(pick: string, of: string): number {
  const { rows, at } = pickAxes(pick)
  const s = [1, 3, 5].map((i) => pickScale(parseInt(of.slice(i, i + 2), 16) / 255))
  return Math.hypot(...rows.map((r, i) => r[0] * s[0]! + r[1] * s[1]! + r[2] * s[2]! - at[i]!))
}

describe('one colour only', () => {
  it.each(cases.map((c) => [c.name, c] as const))('%s', (_, c) => {
    const v = pickAt(c.color, c.frame)!
    expect(v).toStrictEqual(c.expect.pick)
    const t = pickTable(v.color)
    expect(t.length).toBe(PICK_SIZE ** 3)
    expect([...t].filter((_, i) => i % 4096 === 0)).toEqual(c.expect.some)
    expect(Array.from({ length: 256 }, (_, d) => pickLevel(d, v))).toEqual(c.expect.levels)
  })

  it('is absent without a colour', () => {
    expect(pickAt(undefined, 0)).toBeUndefined()
    expect(pickAt({ pickRange: 0.5 }, 0)).toBeUndefined()
    expect(pickAt({ pick: '#ff0000' }, 0)).toEqual({ color: '#ff0000', range: 0.2, edge: 0.1, invert: false })
  })

  it('a coat is one colour in light and shadow; skin, wood, sky and grey are others', () => {
    const red = '#c81e1e'
    expect(far(red, red)).toBeCloseTo(0, 12)
    // Within what a new pick takes whole.
    for (const shade of ['#8c1414', '#501010', '#e63232']) expect(far(red, shade)).toBeLessThan(0.2)
    // Beyond its soft edge.
    for (const other of ['#dcaa8c', '#e6781e', '#808080', '#3c64c8', '#ffffff', '#000000']) expect(far(red, other)).toBeGreaterThan(0.3)
  })

  it('a dull colour is not the greys around it', () => {
    // A dark green apron, skin, a pale sky: their own shades, then what stands beside them.
    for (const [pick, own, others] of [
      ['#26382a', ['#2f4a33', '#1a281c', '#3a5c3c'], ['#808080', '#404040', '#c0c8d8', '#3a2a28']],
      ['#dcaa8c', ['#be9078', '#e8c0a8', '#a08070'], ['#808080', '#c0c0c0', '#f0e8e0']],
      ['#7fa8d0', ['#a8c4e0', '#5080b0'], ['#808080', '#c0c0c0']],
    ] as const) {
      for (const c of own) expect(far(pick, c)).toBeLessThan(0.21)
      for (const c of others) expect(far(pick, c)).toBeGreaterThan(0.29)
    }
  })

  it('a grey goes by its brightness', () => {
    expect(far('#f0f0f0', '#d8d8d8')).toBeLessThan(0.1)
    expect(far('#f0f0f0', '#404040')).toBeGreaterThan(0.3)
  })
})
