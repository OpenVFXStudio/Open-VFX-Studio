// The numbers of the home screen: how a name fills its room, how a picture hangs behind it, how many cards fit.
import { describe, expect, it } from 'vitest'
import { hang } from '../src/home/hang'
import { letters } from '../src/i18n/format'
import { nameFont, setName, TALL } from '../src/home/name'
import { cardsThatFit } from '../src/home/shelf'

const measure = (t: string) => letters(t).reduce((n, l) => n + (/[ -~]/.test(l) ? 0.55 : 0.95), 0)
const room = { width: 800, height: 300 }

describe('a name on the wall', () => {
  it('stands on one line where its letters are large', () => {
    const n = setName('밤의 항해', room, 90, measure)
    expect(n.lines.map((l) => l.text)).toEqual(['밤의 항해'])
    expect(n.width).toBeCloseTo(800, 0)
  })
  it('takes two or three lines of one width when one would be small, inside its room', () => {
    const n = setName('우리 가족 제주도 여름 휴가 브이로그 최종 수정본', room, 90, measure)
    expect(n.lines.length).toBeGreaterThan(1)
    expect(new Set(n.lines.map((l) => Math.round(l.width))).size).toBe(1)
    expect(n.width).toBeLessThanOrEqual(800.5)
    expect(n.height).toBeLessThanOrEqual(300.5)
    // From the top down, none over another.
    n.lines.slice(1).forEach((l, i) => expect(n.lines[i]!.y - l.y).toBeGreaterThan(((n.lines[i]!.size + l.size) * TALL) / 2))
  })
  it('breaks what is written without spaces between its letters, never before a small kana', () => {
    const n = setName('ずっと夢を見て安心してた夏のちょっとした記録', { width: 500, height: 300 }, 90, measure)
    expect(n.lines.length).toBeGreaterThan(1)
    for (const l of n.lines) expect(l.text).not.toMatch(/^[っゃゅょー]/)
    expect(n.lines.map((l) => l.text).join('')).toBe('ずっと夢を見て安心してた夏のちょっとした記録')
  })
  it('cuts a word no line can bear, and ends a name without end with “…”', () => {
    expect(setName('Donaudampfschifffahrtsgesellschaft', room, 90, measure).lines.length).toBeGreaterThan(1)
    const long = setName('x '.repeat(200), room, 90, measure)
    expect(long.lines.at(-1)!.text.endsWith('…')).toBe(true)
  })
  it('is there for no name too', () => {
    expect(setName('  ', room, 90, measure).lines).toHaveLength(1)
  })
  it('asks for the letters of its language first', () => {
    expect(nameFont('ja').indexOf('Yu Gothic UI')).toBeLessThan(nameFont('ja').indexOf('Malgun Gothic'))
    expect(nameFont('de')).toContain('Segoe UI')
  })
})

const picture = (f: (x: number, y: number) => number) => {
  const px = new Uint8ClampedArray(128 * 72 * 4)
  for (let y = 0; y < 72; y++) for (let x = 0; x < 128; x++) px.fill(f(x, y), (y * 128 + x) * 4, (y * 128 + x) * 4 + 3)
  return hang(px, 128, 72)
}
describe('a picture behind the name', () => {
  it('a dark one hangs as it is, a white one is dimmed so far that cream letters read', () => {
    expect(picture(() => 40)).toMatchObject({ dim: 1, soft: 0 })
    const white = picture(() => 255)
    expect(white.dim).toBeLessThan(0.6)
    // Cream (about 0.8 linear) over what is left of it: at least 3:1.
    expect((0.8 + 0.05) / (white.dim ** 2.2 + 0.05)).toBeGreaterThan(2.9)
  })
  it('one full of writing goes a little out of focus', () => {
    expect(picture((x, y) => ((x >> 1) + y) % 2 ? 230 : 40).soft).toBeGreaterThan(0.004)
  })
})

describe('the row of projects', () => {
  it('takes as many as fit whole, with room for “Show all” when there are more', () => {
    const wide = Array(8).fill(16 / 9)
    const one = 85 * (16 / 9)
    expect(cardsThatFit(wide.slice(0, 3), 3 * one + 2 * 16, 85, 16, 120)).toBe(3)
    expect(cardsThatFit(wide, 4 * one + 3 * 16, 85, 16, 120)).toBe(3)
    expect(cardsThatFit(wide, 0, 85, 16, 120)).toBe(1)
    expect(cardsThatFit([], 500, 85, 16, 120)).toBe(0)
  })
})
