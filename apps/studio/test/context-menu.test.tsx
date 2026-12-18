// Where a context menu goes (ui/ContextMenu.tsx, DESIGN.md §5 context menus): from a button it opens under it, or
// above it ending 4 px over it when there is no room below, never over the button; a button in the window's right half
// gets its menu right-aligned to it; a menu taller than either side scrolls; it is measured again when what it holds
// changes while open.
import { afterEach, describe, expect, it } from 'vitest'
import { cleanup, render } from '@testing-library/react'
import { ContextMenu, placeMenu, type MenuAt, type MenuItem } from '../src/ui/ContextMenu'

const W = 1440
const H = 900
/** A button at `left..right`, `top..bottom`. */
const button = (left: number, top: number, right: number, bottom: number): MenuAt => ({ x: left, y: bottom + 4, back: null, anchor: { left, top, right, bottom } })

describe('placeMenu', () => {
  it('opens under its button, left-aligned in the left half and right-aligned in the right half', () => {
    expect(placeMenu(button(100, 100, 180, 124), 200, 300, W, H)).toEqual({ left: 100, top: 128 })
    // A right-side button (Add effect, ⋯ on an effect card): the menu ends where the button ends.
    expect(placeMenu(button(1340, 100, 1420, 124), 200, 300, W, H)).toEqual({ left: 1220, top: 128 })
  })

  it('without room below it goes above, ending 4 px over the button, never covering it', () => {
    const at = button(1340, 840, 1420, 864)
    const p = placeMenu(at, 200, 300, W, H)
    expect(p).toEqual({ left: 1220, top: 840 - 4 - 300 })
    expect(p.top + 300).toBeLessThanOrEqual(at.anchor!.top - 4)
  })

  it('taller than either side: on the side with more room, held to it (it scrolls)', () => {
    // 836 px above, 12 above-the-edge below.
    const p = placeMenu(button(1340, 840, 1420, 864), 200, 1200, W, H)
    expect(p).toEqual({ left: 1220, top: 4, maxHeight: 840 - 8 })
    const q = placeMenu(button(100, 40, 180, 64), 200, 1200, W, H)
    expect(q).toEqual({ left: 100, top: 68, maxHeight: H - 4 - 68 })
  })

  it('stays inside the window sideways', () => {
    // A wide menu from a right-side button near the left of its half would run past the left edge.
    expect(placeMenu(button(730, 100, 760, 124), 900, 100, W, H).left).toBe(4)
    expect(placeMenu(button(10, 100, 40, 124), 200, 100, 150, H).left).toBe(4)
  })

  it('at the pointer: there, or above it, or moved in', () => {
    const at: MenuAt = { x: 500, y: 200, back: null }
    expect(placeMenu(at, 200, 300, W, H)).toEqual({ left: 500, top: 200 })
    expect(placeMenu({ ...at, y: 800 }, 200, 300, W, H)).toEqual({ left: 500, top: 500 })
    expect(placeMenu({ ...at, x: 1400 }, 200, 300, W, H)).toEqual({ left: 1236, top: 200 })
    expect(placeMenu({ ...at, y: 400 }, 200, 1000, W, H)).toEqual({ left: 500, top: 4, maxHeight: H - 8 })
    // Nothing measured (no window size): at the point.
    expect(placeMenu(at, 200, 300, 0, 0)).toEqual({ left: 500, top: 200 })
  })
})

describe('ContextMenu', () => {
  const realW = window.innerWidth
  const realH = window.innerHeight
  afterEach(() => {
    cleanup()
    Object.defineProperty(window, 'innerWidth', { configurable: true, value: realW })
    Object.defineProperty(window, 'innerHeight', { configurable: true, value: realH })
    delete (HTMLElement.prototype as { scrollHeight?: number }).scrollHeight
    delete (HTMLElement.prototype as { offsetWidth?: number }).offsetWidth
  })

  it('is measured again when its items change while open, so it never runs past the window', () => {
    Object.defineProperty(window, 'innerWidth', { configurable: true, value: W })
    Object.defineProperty(window, 'innerHeight', { configurable: true, value: H })
    // 30 px a row.
    Object.defineProperty(HTMLElement.prototype, 'scrollHeight', {
      configurable: true,
      get(this: HTMLElement) {
        return this.getAttribute('role') === 'menu' ? this.querySelectorAll('[role=menuitem]').length * 30 : 0
      },
    })
    Object.defineProperty(HTMLElement.prototype, 'offsetWidth', { configurable: true, get: () => 200 })
    const items = (n: number): MenuItem[] => Array.from({ length: n }, (_, i) => ({ id: `i${i}`, label: `Item ${i}`, run: () => undefined }))
    const at = button(1340, 500, 1420, 524)
    const r = render(<ContextMenu at={at} label="Add effect" items={items(5)} onClose={() => undefined} />)
    const menu = () => document.querySelector('[role=menu]') as HTMLElement
    // 150 px fit below.
    expect(menu().style.top).toBe('528px')
    expect(menu().style.left).toBe('1220px')
    // The list is read and fills in: 15 rows (450 px) no longer fit below (372 px) but do above.
    r.rerender(<ContextMenu at={at} label="Add effect" items={items(15)} onClose={() => undefined} />)
    expect(menu().style.top).toBe(`${500 - 4 - 450}px`)
    expect(menu().style.maxHeight).toBe('')
  })
})
