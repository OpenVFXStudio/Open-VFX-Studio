// A wheel or two fingers on a touchpad: which way it goes.
import { describe, expect, it } from 'vitest'
import { wheelMove, wheelZoom } from '../src/ui/wheel'

const e = (o: Partial<WheelEvent>) => ({ deltaX: 0, deltaY: 0, shiftKey: false, ctrlKey: false, metaKey: false, ...o })

describe('a wheel moves', () => {
  it('up and down, and sideways with Shift', () => {
    expect(wheelMove(e({ deltaY: 100 }))).toEqual({ x: 0, y: 100 })
    expect(wheelMove(e({ deltaY: 100, shiftKey: true }))).toEqual({ x: 100, y: 0 })
    // macOS itself turns a wheel with Shift into a sideways one.
    expect(wheelMove(e({ deltaX: 100, shiftKey: true }))).toEqual({ x: 100, y: 0 })
  })

  it('the way two fingers mostly go: they never go quite straight', () => {
    expect(wheelMove(e({ deltaX: 3, deltaY: 40 }))).toEqual({ x: 0, y: 40 })
    expect(wheelMove(e({ deltaX: -40, deltaY: 3 }))).toEqual({ x: -40, y: 0 })
  })
})

describe('a wheel zooms', () => {
  it('with Ctrl on Windows and Linux, where a touchpad says so too', () => {
    expect(wheelZoom(e({ deltaY: 100 }), false)).toBe(null)
    expect(wheelZoom(e({ deltaY: 100, ctrlKey: true }), false)).toBe(100)
    expect(wheelZoom(e({ deltaY: 100, metaKey: true }), false)).toBe(null)
  })

  it('with ⌘ on a Mac, as its menus say', () => {
    expect(wheelZoom(e({ deltaY: 100 }), true)).toBe(null)
    expect(wheelZoom(e({ deltaY: 100, metaKey: true }), true)).toBe(100)
  })

  it('with a pinch on a Mac, which comes as Ctrl and small steps: the picture grows as the fingers part', () => {
    // Chromium sends -100 × ln(how much the fingers parted); a step of ours is e^(-0.002 × step).
    const twice = -100 * Math.log(2)
    expect(Math.exp(-0.002 * wheelZoom(e({ deltaY: twice, ctrlKey: true }), true)!)).toBeCloseTo(2)
  })
})
