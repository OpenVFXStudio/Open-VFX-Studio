// A wheel or two fingers on a touchpad: which way it goes.
import { describe, expect, it } from 'vitest'
import { wheelMove } from '../src/ui/wheel'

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
