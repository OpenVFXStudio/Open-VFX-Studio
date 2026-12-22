import { describe, expect, it } from 'vitest'
import { drawsOwnButtons, materialFor, parseSavedPref, parseSavedTheme, THEME_COLORS, themeFromPage, themeSourceFor, TITLE_BAR_H, windowAction, windowChrome } from '../src/chrome.js'

describe('windowChrome', () => {
  it('Windows: the desktop shows through the window, blurred (Acrylic); the system draws no buttons (the studio draws its own)', () => {
    const c = windowChrome('win32', 'C:/app/assets')
    // The system's buttons on a clear overlay vanish over Acrylic, so there is no overlay at all.
    expect(c.titleBarOverlay).toBeUndefined()
    expect(c).toMatchObject({
      titleBarStyle: 'hidden',
      autoHideMenuBar: false,
      backgroundColor: '#00000000',
      backgroundMaterial: 'acrylic',
    })
    expect(c.icon?.replace(/\\/g, '/')).toBe('C:/app/assets/icon.ico')
  })

  it('macOS: the traffic lights stay and the desktop shows through (vibrancy); Linux stays solid', () => {
    expect(windowChrome('darwin', '/a')).toEqual({
      titleBarStyle: 'hiddenInset',
      titleBarOverlay: { height: TITLE_BAR_H - 1 },
      autoHideMenuBar: false,
      backgroundColor: '#00000000',
      vibrancy: 'under-window',
      visualEffectState: 'active',
      minWidth: 1024,
      minHeight: 640,
    })
    const linux = windowChrome('linux', '/a')
    expect(linux.frame).toBe(false)
    expect(linux.titleBarOverlay).toBeUndefined()
    expect(linux.backgroundColor).toBe(THEME_COLORS.dark.background)
    expect(linux.backgroundMaterial).toBeUndefined()
    expect(linux.icon?.replace(/\\/g, '/')).toBe('/a/icon.png')
  })

  it('the window never gets smaller than the studio can lay out (1024 × 640), on every system', () => {
    for (const p of ['win32', 'darwin', 'linux']) expect(windowChrome(p, '/a'), p).toMatchObject({ minWidth: 1024, minHeight: 640 })
  })

  it('tells the page which material it sits on, so the page lets it through', () => {
    expect(materialFor('win32')).toBe('acrylic')
    expect(materialFor('darwin')).toBe('vibrancy')
    expect(materialFor('linux')).toBeNull()
  })
})

describe('theme in the shell', () => {
  it('starts in the last theme the studio reported, so the window does not flash the other one', () => {
    expect(windowChrome('linux', '/a', 'light').backgroundColor).toBe(THEME_COLORS.light.background)
  })

  it('remembers the reported theme; anything unreadable is dark', () => {
    expect(parseSavedTheme('{"theme":"light"}')).toBe('light')
    expect(parseSavedTheme('{"theme":"dark"}')).toBe('dark')
    expect(parseSavedTheme('{"theme":"pink"}')).toBe('dark')
    expect(parseSavedTheme('nope')).toBe('dark')
    expect(parseSavedTheme(null)).toBe('dark')
  })

  it('takes only dark or light from the page', () => {
    expect(themeFromPage('light')).toBe('light')
    expect(themeFromPage('dark')).toBe('dark')
    expect(themeFromPage({ evil: true })).toBeNull()
  })

  it('the light bar matches the studio light tokens (bar = --g2, symbols = --ink)', () => {
    expect(THEME_COLORS.light).toEqual({ bar: '#fbfbfb', symbol: '#1c1c1d', background: '#f3f3f3' })
    expect(THEME_COLORS.dark).toEqual({ bar: '#252526', symbol: '#ececea', background: '#1d1d1e' })
  })
})

describe('themeSource', () => {
  it('leaves the OS setting alone on System (so the page keeps seeing OS changes); a fixed choice is applied', () => {
    expect(themeSourceFor('system', 'dark')).toBe('system')
    expect(themeSourceFor('system', 'light')).toBe('system')
    expect(themeSourceFor('dark', 'dark')).toBe('dark')
    expect(themeSourceFor('light', 'light')).toBe('light')
    expect(themeSourceFor({ x: 1 }, 'light')).toBe('light')
  })
})

describe('the saved choice', () => {
  it('keeps System / Dark / Light across restarts (the page origin changes every run, so localStorage cannot)', () => {
    expect(parseSavedPref('{"theme":"light","pref":"system"}')).toBe('system')
    expect(parseSavedPref('{"theme":"dark","pref":"dark"}')).toBe('dark')
    expect(parseSavedPref('{"theme":"dark"}')).toBeNull()
    expect(parseSavedPref('junk')).toBeNull()
  })
})

describe('title bar size', () => {
  it('is as tall as the studio bar; on macOS the traffic lights stop 1 px short so the bar border shows under them', () => {
    expect(TITLE_BAR_H).toBe(38)
    expect(windowChrome('darwin', '/a').titleBarOverlay?.height).toBe(37)
  })
})

describe('window buttons', () => {
  it('the studio draws them on Windows and Linux; macOS keeps its traffic lights', () => {
    expect(drawsOwnButtons('win32')).toBe(true)
    expect(drawsOwnButtons('linux')).toBe(true)
    expect(drawsOwnButtons('darwin')).toBe(false)
  })

  it('takes only minimize, maximize-or-restore and close from the page', () => {
    expect(windowAction('minimize')).toBe('minimize')
    expect(windowAction('toggleMaximize')).toBe('toggleMaximize')
    expect(windowAction('close')).toBe('close')
    expect(windowAction('destroy')).toBeNull()
    expect(windowAction({ x: 1 })).toBeNull()
  })
})
