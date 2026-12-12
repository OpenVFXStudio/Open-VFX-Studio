import { describe, expect, it } from 'vitest'
import { horizontalRange, verticalRange } from '../src/timeline/scrollbars'

const clip = (start: number, len: number) =>
  ({ id: 'c' + start, type: 'clip', start, version: 1, asset: 'a', in: 0, out: len, volumeDb: 0, transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 } }) as never

describe('timeline scroll bars', () => {
  it('the horizontal bar reaches past the last item by half a screen, and the thumb sits at the view', () => {
    const tracks = [{ id: 't', kind: 'video', name: 'V1', items: [clip(0, 3000)] }] as never
    // 1000 px wide at 2 frames/px: 2000 frames on screen. Content ends at 3000; half a screen more: 4000 frames.
    const r = horizontalRange({ startFrame: 500, framesPerPx: 2, scrollY: 0 }, tracks, 1000)
    expect(r).toEqual({ contentPx: 2000, leftPx: 250 })
  })
  it('the horizontal bar grows with a view scrolled past the end', () => {
    const tracks = [{ id: 't', kind: 'video', name: 'V1', items: [clip(0, 100)] }] as never
    const r = horizontalRange({ startFrame: 5000, framesPerPx: 1, scrollY: 0 }, tracks, 800)
    expect(r).toEqual({ contentPx: 5800, leftPx: 5000 })
  })
  it('the vertical bar spans every track below the ruler', () => {
    // 5 tracks of 56 px = 280 px of rows; a 222 px tall canvas shows 200 px of rows under the 22 px ruler.
    const r = verticalRange({ startFrame: 0, framesPerPx: 1, scrollY: 30 }, 5, 222)
    expect(r).toEqual({ contentPx: 280, viewPx: 200, topPx: 30 })
  })
})
