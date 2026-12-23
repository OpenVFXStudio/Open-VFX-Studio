import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { freshLook, mayStack, plainBox, stackLine, stackShifts, stackUnder, type Sequence, type StackBox, type StackLine } from '../src/index.js'

type Case = { name: string; height: number; lines: (StackLine & { box: StackBox | null })[]; shifts: number[] }
const cases = JSON.parse(readFileSync(new URL('../../../conformance/captions/stack.json', import.meta.url), 'utf8')) as Case[]

describe('captions at the same time stand over each other', () => {
  it.each(cases.map((c) => [c.name, c] as const))('%s', (_, c) => {
    const at = stackShifts(c.lines, (i) => c.lines[i]!.box, c.height)
    expect(c.lines.map((_l, i) => at(i))).toEqual(c.shifts)
  })

  it('measures only the lines that share a moment with one that waits', () => {
    const line = (start: number, end: number): StackLine => ({ start, end, place: 'bottom', fixed: false })
    const lines = [line(0, 10), line(10, 20), line(500, 510), line(12, 18)]
    expect(stackUnder(lines)).toEqual([[], [], [], [1]])
    const asked: number[] = []
    const at = stackShifts(lines, (i) => (asked.push(i), { x: 0, y: 80, w: 10, h: 10 }), 100)
    expect([at(0), at(2), asked]).toEqual([0, 0, []])
    expect(at(3)).toBe(-12)
    expect(asked).toEqual([3, 1])
  })

  it('takes a caption as put by hand only when it was moved from its place', () => {
    const of = (look?: Parameters<typeof stackLine>[1], frame = { width: 1920, height: 1080 }) => stackLine({ start: 0, end: 1 }, look, frame)
    expect(of()).toEqual({ start: 0, end: 1, place: 'bottom', fixed: false })
    expect([of({ dx: 0, dy: 0 }).fixed, of({ dy: -40 }).fixed, of({ dx: 1 }).fixed, of({ place: 'top' })]).toEqual([false, true, true, { start: 0, end: 1, place: 'top', fixed: false }])
    // A new track of a tall picture stands higher by itself.
    const tall = { width: 1080, height: 1920 }
    expect(freshLook(tall)).toEqual({ dy: -230 })
    expect([of(freshLook(tall), tall).fixed, of({ dy: -229 }, tall).fixed, of({ place: 'top', dy: -230 }, tall).fixed]).toEqual([false, true, true])
  })

  it('is asked for only with two caption tracks in use', () => {
    const track = (id: string, muted = false, n = 1) => ({ id, kind: 'caption', name: id, muted, items: Array(n).fill({}) })
    const seq = (...tracks: unknown[]) => ({ id: 'q', name: 'q', tracks, markers: [], comments: [] }) as unknown as Sequence
    expect(mayStack([seq(track('a'))])).toBe(false)
    expect(mayStack([seq(track('a'), track('b', true), track('c', false, 0))])).toBe(false)
    expect(mayStack([seq(track('a')), seq(track('b'))])).toBe(true)
  })

  it('knows where the plain text of older projects stands', () => {
    expect(plainBox('one', { width: 1920, height: 1080 })).toEqual({ x: 0, y: 885, w: 1920, h: 56 })
    expect(plainBox('one\ntwo', { width: 1920, height: 1080 })).toEqual({ x: 0, y: 811, w: 1920, h: 130 })
    expect(plainBox(' \n', { width: 1920, height: 1080 })).toBeNull()
  })
})
