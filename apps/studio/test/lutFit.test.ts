import { lutPixels } from '@ovs/scene/grade-gl'
import { describe, expect, it } from 'vitest'
import { fit, fitAt, fitLut, lutAt, lutFilter } from '../src/colour/lutFit'

type Rgb = [number, number, number]
const clamp = (n: number) => Math.min(1, Math.max(0, n))
const luma = ([r, g, b]: Rgb) => 0.2126 * r + 0.7152 * g + 0.0722 * b
/** A LUT of `n` points a side, as the core gives it. */
const lut = (n: number, of: (c: Rgb) => number[]) => {
  const v: number[] = []
  for (let b = 0; b < n; b++) for (let g = 0; g < n; g++) for (let r = 0; r < n; r++) v.push(...of([r, g, b].map((x) => x / (n - 1)) as Rgb).map((x) => Math.round(clamp(x) * 65535)))
  return lutPixels(n, Uint16Array.from(v))
}
const film = (c: Rgb) => {
  const y = luma(c)
  // Less colour, an S curve, blue in the shadows and orange in the lights.
  return c.map((v, i) => {
    const s = clamp(y + (v - y) * 0.8)
    return s * s * (3 - 2 * s) * 0.92 + 0.04 + (i === 0 ? 0.04 * y : i === 2 ? 0.05 * (1 - y) - 0.03 * y : 0)
  })
}

describe('a LUT as SVG filters draw it', () => {
  it('reads the LUT between its points as the render does', () => {
    const l = lut(5, ([r, g, b]) => [g, b, r])
    expect(lutAt(l, [0.1, 0.62, 0.9]).map((v) => +v.toFixed(3))).toEqual([0.62, 0.9, 0.1])
    const two = lut(2, ([r, g, b]) => [r * g * b, r * g, r])
    // Of the tetrahedron from black by red and green to white.
    expect(lutAt(two, [0.8, 0.5, 0.2]).map((v) => +v.toFixed(3))).toEqual([0.2, 0.5, 0.8])
    expect(lutAt(two, [1, 1, 1])).toEqual([1, 1, 1])
  })

  it('no change stays none', () => {
    const f = fit((c) => c)
    expect(f.off).toBeLessThan(0.1)
    expect(fitAt(f, [0.3, 0.6, 0.2]).map((v) => +v.toFixed(2))).toEqual([0.3, 0.6, 0.2])
  })

  it('curves, tints and less colour come within a level or two', () => {
    const l = lut(17, film)
    const at = performance.now()
    const f = fitLut(l)
    const took = performance.now() - at
    expect(f.off).toBeLessThan(2)
    expect(took).toBeLessThan(3000)
    // The colours of a face, wood, a sky and a leaf.
    for (const c of [[0.78, 0.58, 0.49], [0.45, 0.3, 0.2], [0.45, 0.62, 0.8], [0.3, 0.42, 0.2]] as Rgb[]) {
      const [a, b] = [fitAt(f, c), lutAt(l, c)]
      a.forEach((v, i) => expect(Math.abs(v - b[i]!) * 255, `${c} ${i}`).toBeLessThan(5))
    }
    expect(fitLut(l)).toBe(f)
  })

  it('says how far off it is when single hues turn', () => {
    // Greens go to blue, reds stay.
    const f = fitLut(lut(17, ([r, g, b]) => (g > r && g > b ? [r, b, g] : [r, g, b])))
    expect(f.off).toBeGreaterThan(3)
  })

  it('is written as three filters, and a mix below full strength', () => {
    const f = fitLut(lut(9, film))
    expect(lutFilter(f, 0, 'x')).toEqual([])
    const whole = lutFilter(f, 1, 'light')
    expect(whole.map((p) => p.tag)).toEqual(['feComponentTransfer', 'feColorMatrix', 'feComponentTransfer'])
    expect(whole[0]!.at.in).toBe('light')
    expect(whole.at(-1)!.at.result).toBe('lut')
    expect(whole[1]!.at.values!.split(' ')).toHaveLength(20)
    const part = lutFilter(f, 0.25, 'light')
    expect(part.at(-1)).toMatchObject({ tag: 'feComposite', at: { in: 'light', in2: 'lut-3', k2: '0.75', k3: '0.25', result: 'lut' } })
  })
})
