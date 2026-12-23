import { describe, expect, it } from 'vitest'
import { cornerOf, filmWanted, studioPlace, wholeStep } from '../src/opening/place.js'

const display = (w: number, h: number, scaleFactor = 1, x = 0, y = 0, bar = 48) => ({ bounds: { x, y, width: w, height: h }, workArea: { x, y, width: w, height: h - bar }, scaleFactor })
const whole = (v: number) => Math.abs(v - Math.round(v)) < 1e-6

describe('where the studio opens', () => {
  it('in the middle of the free part of its display', () => {
    expect(studioPlace(display(2560, 1440))).toEqual({ bounds: { x: 560, y: 246, width: 1440, height: 900 }, pixels: { x: 560, y: 246, w: 1440, h: 900 } })
  })

  it('on a second display left of the first, the pixels count from that display', () => {
    const p = studioPlace(display(3440, 1440, 1, -3440))
    expect(p.bounds).toEqual({ x: -2440, y: 246, width: 1440, height: 900 })
    expect(p.pixels).toEqual({ x: 1000, y: 246, w: 1440, h: 900 })
  })

  it.each([1.25, 1.5, 1.75, 2, 2.25])('at %d every edge is on a whole pixel', (s) => {
    for (const [w, h] of [[2560, 1440], [1920, 1080], [3840, 2160]] as const) {
      const d = display(Math.round(w / s), Math.round(h / s), s, 100)
      const { bounds: b, pixels: p } = studioPlace(d)
      for (const v of [b.x - 100, b.y, b.width, b.height]) expect(whole(v * s), `${v} at ${s}`).toBe(true)
      expect(p).toEqual({ x: (b.x - 100) * s, y: b.y * s, w: b.width * s, h: b.height * s })
    }
  })

  it('never larger than the free part: 150 % on a small screen', () => {
    const d = display(1280, 720, 1.5)
    const { bounds: b } = studioPlace(d)
    expect(b).toEqual({ x: 0, y: 0, width: 1280, height: 672 })
  })

  it('beside a taskbar on the left it stays clear of it', () => {
    const d = { bounds: { x: 0, y: 0, width: 1280, height: 720 }, workArea: { x: 61, y: 0, width: 1219, height: 720 }, scaleFactor: 1.25 }
    const { bounds: b } = studioPlace(d)
    expect(b.x).toBeGreaterThanOrEqual(61)
    expect(b.x + b.width).toBeLessThanOrEqual(1280)
  })

  it('knows the step of a scale', () => {
    expect([1, 1.25, 1.5, 1.75, 2].map(wholeStep)).toEqual([1, 4, 2, 4, 1])
  })
})

it('the film’s corners are the window’s: round on Windows 11, square before it', () => {
  expect(cornerOf('win32', '10.0.26300', 1.5)).toBe(12)
  expect(cornerOf('win32', '10.0.19045', 1)).toBe(0)
})

it('no film when it is turned off or less motion is asked for', () => {
  expect([filmWanted(null, false), filmWanted('', false), filmWanted('off', false), filmWanted(null, true)]).toEqual([true, true, false, false])
})
