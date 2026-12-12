import { describe, expect, it } from 'vitest'
import { normalizeBox, pathFromPoints, regionOfPoints, itemsUnder } from '../src/preview/Overlay'
import { layersAt } from '../src/preview/player'
import { buildFixture } from './fixtures'

describe('overlay geometry', () => {
  it('a box drawn from (100,50) to (300,150) on a 1000x500 preview yields {0.1,0.1,0.2,0.2}', () => {
    expect(normalizeBox({ x: 100, y: 50 }, { x: 300, y: 150 }, 1000, 500)).toEqual({ x: 0.1, y: 0.1, w: 0.2, h: 0.2 })
  })
  it('works for a drag in any direction and clamps to the frame', () => {
    expect(normalizeBox({ x: 300, y: 150 }, { x: 100, y: 50 }, 1000, 500)).toEqual({ x: 0.1, y: 0.1, w: 0.2, h: 0.2 })
    expect(normalizeBox({ x: -50, y: 0 }, { x: 2000, y: 600 }, 1000, 500)).toEqual({ x: 0, y: 0, w: 1, h: 1 })
  })
  it('turns pen points into a normalized SVG path and its bounding region', () => {
    const pts = [{ x: 100, y: 50 }, { x: 300, y: 150 }, { x: 200, y: 250 }]
    expect(pathFromPoints(pts, 1000, 500)).toBe('M0.1 0.1 L0.3 0.3 L0.2 0.5')
    expect(regionOfPoints(pts, 1000, 500)).toEqual({ x: 0.1, y: 0.1, w: 0.2, h: 0.4 })
  })
})

describe('itemsUnder', () => {
  const fx = buildFixture()
  const layers = layersAt(150, { project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId })
  it('returns all visible items when there is no region (whole frame)', () => {
    expect(itemsUnder(null, layers).sort()).toEqual(['cap1', 'clipA', 'clipB', 'scene1'])
  })
  it('returns only items whose bounds intersect the region', () => {
    // clipB sits top-right (x .6-.9, y .1-.4). A box in the bottom-left only hits full-frame items.
    expect(itemsUnder({ x: 0.05, y: 0.7, w: 0.1, h: 0.1 }, layers).sort()).toEqual(['cap1', 'clipA', 'scene1'])
    expect(itemsUnder({ x: 0.7, y: 0.15, w: 0.1, h: 0.1 }, layers).sort()).toEqual(['cap1', 'clipA', 'clipB', 'scene1'])
  })
  it('treats a zero-size region as a point', () => {
    expect(itemsUnder({ x: 0.1, y: 0.9, w: 0, h: 0 }, layers)).not.toContain('clipB')
    expect(itemsUnder({ x: 0.75, y: 0.2, w: 0, h: 0 }, layers)).toContain('clipB')
  })
})
