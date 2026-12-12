// The desktop window can be see-through (Acrylic on Windows, vibrancy on macOS): the page marks it on <html> so its
// backgrounds let the desktop show through (DESIGN.md §1, Liquid Glass). In a browser there is none.
import { afterEach, describe, expect, it } from 'vitest'
import { applyMaterial } from '../src/desktop'

afterEach(() => {
  delete (globalThis as { ovsDesktop?: unknown }).ovsDesktop
  delete document.documentElement.dataset.material
})

describe('window material', () => {
  it('marks the page with the material the desktop window is made of', () => {
    ;(globalThis as { ovsDesktop?: unknown }).ovsDesktop = { shell: 'electron', material: 'acrylic' }
    applyMaterial()
    expect(document.documentElement.dataset.material).toBe('acrylic')
  })

  it('leaves a plain browser (or a solid window) alone', () => {
    applyMaterial()
    expect(document.documentElement.dataset.material).toBeUndefined()
    ;(globalThis as { ovsDesktop?: unknown }).ovsDesktop = { shell: 'electron', material: null }
    applyMaterial()
    expect(document.documentElement.dataset.material).toBeUndefined()
  })
})
