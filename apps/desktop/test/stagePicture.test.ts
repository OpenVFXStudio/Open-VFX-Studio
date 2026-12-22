import { describe, expect, it } from 'vitest'
import { stageRect, toRgba } from '../src/stagePicture.js'

describe('stageRect', () => {
  it('keeps to whole pixels inside what was asked and inside the window', () => {
    expect(stageRect({ x: 10.4, y: 20, width: 100, height: 50.2 }, 800, 600)).toEqual({ x: 11, y: 20, width: 99, height: 50 })
    expect(stageRect({ x: -5, y: 580, width: 900, height: 100 }, 800, 600)).toEqual({ x: 0, y: 580, width: 800, height: 20 })
  })
  it('refuses anything that is not a rectangle of the window', () => {
    for (const bad of [null, 'x', {}, { x: 0, y: 0, width: NaN, height: 5 }, { x: 0, y: 0, width: 4, height: 100 }, { x: 900, y: 0, width: 50, height: 50 }]) expect(stageRect(bad, 800, 600)).toBeNull()
  })
})

it('toRgba turns the shell’s byte order round', () => {
  expect([...toRgba(Uint8Array.of(1, 2, 3, 0, 4, 5, 6, 9))]).toEqual([3, 2, 1, 255, 6, 5, 4, 255])
})
