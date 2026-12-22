// Sliders are filled in emerald up to their value, or from the middle (DESIGN.md §1): each range input carries where its
// fill begins and ends as --from and --fill.
import { afterEach, describe, expect, it } from 'vitest'
import { fillPercent, watchRanges } from '../src/ui/rangeFill'

let stop: (() => void) | undefined
afterEach(() => {
  stop?.()
  document.body.innerHTML = ''
})

const range = (min: number, max: number, value: number) => {
  const el = document.createElement('input')
  el.type = 'range'
  el.min = String(min)
  el.max = String(max)
  el.value = String(value)
  return el
}

describe('range fill', () => {
  it('is the value as a share of the range', () => {
    expect(fillPercent(-60, 12, 0)).toBeCloseTo(83.33, 1)
    expect(fillPercent(0, 50, 0)).toBe(0)
    expect(fillPercent(-20, 20, 20)).toBe(100)
    expect(fillPercent(5, 5, 5)).toBe(0) // no range: empty, never NaN
  })

  it('marks sliders already there, follows them as they move, and picks up new ones', async () => {
    const a = range(0, 50, 25)
    document.body.append(a)
    stop = watchRanges(document.body)
    expect(a.style.getPropertyValue('--fill')).toBe('50%')
    a.value = '50'
    a.dispatchEvent(new Event('input', { bubbles: true }))
    expect(a.style.getPropertyValue('--fill')).toBe('100%')
    const b = range(-20, 20, -10)
    document.body.append(b)
    await new Promise((r) => setTimeout(r, 0))
    // One with a middle (zero between its ends) is filled from there, to either side.
    expect([b.style.getPropertyValue('--from'), b.style.getPropertyValue('--fill')]).toEqual(['25%', '50%'])
    b.value = '10'
    b.dispatchEvent(new Event('input', { bubbles: true }))
    expect([b.style.getPropertyValue('--from'), b.style.getPropertyValue('--fill')]).toEqual(['50%', '75%'])
    expect(a.style.getPropertyValue('--from')).toBe('0%')
  })
})
