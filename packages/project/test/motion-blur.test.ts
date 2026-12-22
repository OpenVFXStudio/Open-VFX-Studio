// Motion blur in transitions: what a frame's open shutter makes of the movement (`cutLook` with a frame's length).
import { describe, expect, it } from 'vitest'
import { CUT_SETTINGS, cutLook, cutSettingsIssue, trailSteps, type CutLook } from '../src/cuts.js'

type How<K extends CutLook['how']> = Extract<CutLook, { how: K }>
const look = <K extends CutLook['how']>(kind: string, settings: Record<string, number | string>, p: number, frame?: number) => cutLook(kind, settings, p, frame) as How<K>
const L = 12
const moments = Array.from({ length: L }, (_, n) => (n + 0.5) / L)

describe('motion blur in transitions', () => {
  it('is a setting of the kinds that move, off unless it is set', () => {
    const having = Object.entries(CUT_SETTINGS).filter(([, s]) => s.some((x) => x.name === 'motionBlur')).map(([k]) => k)
    expect(having).toEqual(['push', 'wipe', 'zoom', 'whip'])
    for (const kind of having) {
      for (const p of moments) {
        const was = cutLook(kind, {}, p)
        expect(cutLook(kind, {}, p, 1 / L)).toEqual(was)
        expect(cutLook(kind, { motionBlur: 0 }, p, 1 / L)).toEqual(was)
        expect(JSON.stringify(was)).not.toContain('trail')
        expect(cutLook(kind, { motionBlur: 50 }, p, 1 / L)).not.toEqual(was)
      }
    }
    expect(cutSettingsIssue('push', { motionBlur: 101 })).toContain('0 to 100')
    expect(cutSettingsIssue('dissolve', { motionBlur: 50 })).toContain('no setting')
  })

  it('blurs a push as wide as the mean of all its positions is', () => {
    const at = (p: number) => p * p * (3 - 2 * p)
    for (const p of moments.slice(3, 9)) {
      const n = 2000
      const shifts = Array.from({ length: n }, (_, i) => at(p + ((i + 0.5) / n - 0.5) / L))
      const mean = shifts.reduce((a, b) => a + b) / n
      const spread = Math.sqrt(shifts.reduce((a, b) => a + (b - mean) ** 2, 0) / n)
      expect(look<'strip'>('push', { motionBlur: 100 }, p, 1 / L).blur).toBeCloseTo(spread, 4)
      // Half as long a shutter, half as wide.
      expect(look<'strip'>('push', { motionBlur: 50 }, p, 1 / L).blur).toBeCloseTo(spread / 2, 3)
    }
  })

  it('never blurs a strip past its two pictures, and adds to a whip’s own blur', () => {
    for (const kind of ['push', 'whip'])
      for (const p of moments) {
        const l = look<'strip'>(kind, { motionBlur: 100 }, p, 1 / L)
        expect(3 * l.blur).toBeLessThanOrEqual(Math.min(l.shift, 1 - l.shift) + 1e-9)
      }
    const own = look<'strip'>('whip', { blur: 60 }, 0.45).blur
    const move = look<'strip'>('whip', { blur: 0, motionBlur: 50 }, 0.45, 1 / L).blur
    expect(look<'strip'>('whip', { blur: 60, motionBlur: 50 }, 0.45, 1 / L).blur).toBeCloseTo(Math.hypot(own, move), 9)
  })

  it('softens a wipe’s edge over the way it goes, its middle where it was', () => {
    const l = look<'wipe'>('wipe', { motionBlur: 100 }, 0.4, 0.1)
    expect(l.edge).toBeCloseTo(0.45, 12)
    expect(l.soft).toBeCloseTo(0.1, 12)
    const soft = look<'wipe'>('wipe', { softness: 40, motionBlur: 100 }, 0.4, 0.1)
    expect(soft.soft).toBeCloseTo(Math.hypot(0.4, 0.14), 12)
    expect(soft.edge - soft.soft / 2).toBeCloseTo(0.4 * 1.4 - 0.2, 12)
  })

  it('draws a zoom at its smallest size, and trails to its largest', () => {
    const at = (p: number) => 1 + 0.8 * p * p
    for (const p of moments) {
      const l = look<'mix'>('zoom', { motionBlur: 100 }, p, 1 / L)
      expect(l.from).toBeCloseTo(at(p - 0.5 / L), 12)
      expect(l.from * l.trail!.from).toBeCloseTo(at(p + 0.5 / L), 12)
      expect(l.to).toBeCloseTo(at(1 - p - 0.5 / L), 12)
      expect(l.to * l.trail!.to).toBeCloseTo(at(1 - p + 0.5 / L), 12)
      expect(Math.min(l.from, l.to)).toBeGreaterThanOrEqual(1)
      expect(Math.min(l.trail!.from, l.trail!.to)).toBeGreaterThanOrEqual(1)
    }
  })

  it('a trail is sixteen sizes, evenly spread from the first to the last', () => {
    let sizes = [1]
    for (const s of trailSteps(1.3)) sizes = [...sizes, ...sizes.map((x) => x * s)]
    sizes.sort((a, b) => a - b)
    expect(sizes).toHaveLength(16)
    expect(sizes.at(-1)).toBeCloseTo(1.3, 12)
    for (let i = 1; i < 16; i++) expect(sizes[i]! / sizes[i - 1]!).toBeCloseTo(1.3 ** (1 / 15), 12)
  })
})
