// The grade's arithmetic (grade.ts) against conformance/grade/tables.json, which the Rust twin checks too.
import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { curveLevel, gradeAt, gradeTable, isLutPath, isTableNeutral, type GradeFields, type GradeValues } from '../src/grade.js'

type Case = { name: string; color: GradeFields; frame: number; expect: { grade: GradeValues; table: number[][] } }
const cases = JSON.parse(readFileSync(new URL('../../../conformance/grade/tables.json', import.meta.url), 'utf8')) as Case[]

describe('the grade', () => {
  it.each(cases.map((c) => [c.name, c] as const))('%s', (_, c) => {
    const g = gradeAt(c.color, c.frame)!
    expect(g).toStrictEqual(c.expect.grade)
    expect([...gradeTable(g)]).toEqual(c.expect.table.flat())
  })

  it('is absent from a colour block that uses none of its fields', () => {
    expect(gradeAt(undefined, 0)).toBeUndefined()
    expect(gradeAt({ exposure: 1 } as GradeFields, 0)).toBeUndefined()
    expect(isTableNeutral(gradeAt({ lut: 'luts/a.cube' }, 0)!)).toBe(true)
    expect(isTableNeutral(gradeAt({ liftR: 0 }, 0)!)).toBe(true)
    expect(isTableNeutral(gradeAt({ curve: [[0, 0], [1, 1]] }, 0)!)).toBe(false)
  })

  it('a curve never goes past its points', () => {
    const p: [number, number][] = [[0, 0.1], [0.3, 0.1], [0.5, 0.8], [1, 0.9]]
    for (const [x, y] of p) expect(curveLevel(p, x)).toBeCloseTo(y, 12)
    for (let i = 0; i <= 500; i++) {
      const v = curveLevel(p, i / 500)
      expect(v >= 0.1 && v <= 0.9).toBe(true)
    }
  })

  it('a LUT path is a .cube file directly in luts/', () => {
    for (const p of ['luts/필름 룩.cube', 'luts/Look v1..2.cube']) expect(isLutPath(p)).toBe(true)
    for (const p of ['luts/.cube', 'luts/../a.cube', 'luts/..', 'luts/..\\a.cube', 'a.cube', 'luts/x/a.cube', 'luts/a.txt', 'luts/a:b.cube']) expect(isLutPath(p)).toBe(false)
  })
})
