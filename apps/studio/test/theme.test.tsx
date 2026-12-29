// Dark / light mode: the setting (System, Dark, Light), where it is kept, and who is told when it changes.
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup } from '@testing-library/react'
import { loadThemePref, resolveTheme, saveThemePref, startTheme } from '../src/theme'
import { useStudio } from '../src/store'

function fakeMedia(dark: boolean) {
  const listeners = new Set<(e: { matches: boolean }) => void>()
  const mql = {
    matches: dark,
    addEventListener: (_: string, l: (e: { matches: boolean }) => void) => listeners.add(l),
    removeEventListener: (_: string, l: (e: { matches: boolean }) => void) => listeners.delete(l),
  }
  return {
    matchMedia: vi.fn(() => mql),
    flip(to: boolean) {
      mql.matches = to
      for (const l of listeners) l({ matches: to })
    },
  }
}

beforeEach(() => {
  localStorage.clear()
  useStudio.setState({ theme: 'system', resolvedTheme: 'dark' })
})
afterEach(() => {
  cleanup()
  delete (window as any).ovsDesktop
  document.documentElement.removeAttribute('data-theme')
})

describe('theme setting', () => {
  it('System follows the OS; Dark and Light are fixed', () => {
    expect(resolveTheme('system', true)).toBe('dark')
    expect(resolveTheme('system', false)).toBe('light')
    expect(resolveTheme('dark', false)).toBe('dark')
    expect(resolveTheme('light', true)).toBe('light')
  })

  it('is Dark until another is chosen, then remembered; anything unknown reads as Dark', () => {
    expect(loadThemePref(localStorage)).toBe('dark')
    saveThemePref('system', localStorage)
    expect(loadThemePref(localStorage)).toBe('system')
    saveThemePref('light', localStorage)
    expect(loadThemePref(localStorage)).toBe('light')
    localStorage.setItem('ovs.theme', 'purple')
    expect(loadThemePref(localStorage)).toBe('dark')
  })

  it('in the desktop app, the choice the shell kept wins (its page origin changes every run)', () => {
    saveThemePref('dark', localStorage)
    ;(window as any).ovsDesktop = { shell: 'electron', themePref: 'light' }
    expect(loadThemePref(localStorage)).toBe('light')
    ;(window as any).ovsDesktop = { shell: 'electron', themePref: 'bogus' }
    expect(loadThemePref(localStorage)).toBe('dark')
  })

  it('marks the page, tells the desktop shell, and follows the OS while on System', () => {
    const setTheme = vi.fn()
    ;(window as any).ovsDesktop = { shell: 'electron', setTheme }
    const media = fakeMedia(true)
    const stop = startTheme(useStudio, media.matchMedia as never)
    expect(document.documentElement.dataset.theme).toBe('dark')
    // The shell also gets the choice: on System it must leave the OS setting alone, or the page would never see
    // the OS change again.
    expect(setTheme).toHaveBeenLastCalledWith('dark', 'system')
    media.flip(false)
    expect(document.documentElement.dataset.theme).toBe('light')
    expect(useStudio.getState().resolvedTheme).toBe('light')
    expect(setTheme).toHaveBeenLastCalledWith('light', 'system')
    // A fixed choice ignores the OS.
    useStudio.getState().setTheme('dark')
    expect(document.documentElement.dataset.theme).toBe('dark')
    expect(setTheme).toHaveBeenLastCalledWith('dark', 'dark')
    // Back to System while the OS is light: light again.
    useStudio.getState().setTheme('system')
    expect(setTheme).toHaveBeenLastCalledWith('light', 'system')
    useStudio.getState().setTheme('dark')
    media.flip(true)
    media.flip(false)
    expect(document.documentElement.dataset.theme).toBe('dark')
    expect(localStorage.getItem('ovs.theme')).toBe('dark')
    stop()
  })
})

// --tally-ink is the letters' colour on the orange itself; on a card it is dark on dark, and white on white.
it('the word that an agent made a model is written in an ink for cards', () => {
  const css = readFileSync(join(import.meta.dirname, '../src/styles.css'), 'utf8')
  expect(css.match(/\.store-badge\.agent \{([^}]*)\}/)?.[1]).toContain('var(--ink-2)')
})
