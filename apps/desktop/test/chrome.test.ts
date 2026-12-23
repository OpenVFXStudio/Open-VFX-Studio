import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { drawsOwnButtons, parseSavedPref, parseSavedTheme, THEME_COLORS, themeFromPage, themeSourceFor, themeText, TITLE_BAR_H, windowAction, windowChrome } from '../src/chrome.js'

describe('windowChrome', () => {
  it('Windows: a solid window with no system buttons (the studio draws its own)', () => {
    const c = windowChrome('win32', 'C:/app/assets')
    expect(c.titleBarOverlay).toBeUndefined()
    expect(c).toMatchObject({ titleBarStyle: 'hidden', autoHideMenuBar: false, backgroundColor: THEME_COLORS.dark })
    expect(c).not.toHaveProperty('backgroundMaterial')
    expect(c.icon?.replace(/\\/g, '/')).toBe('C:/app/assets/icon.ico')
  })

  it('macOS: a solid window that keeps the traffic lights; Linux: no system frame', () => {
    expect(windowChrome('darwin', '/a')).toEqual({
      titleBarStyle: 'hiddenInset',
      titleBarOverlay: { height: TITLE_BAR_H - 1 },
      autoHideMenuBar: false,
      backgroundColor: THEME_COLORS.dark,
      minWidth: 1024,
      minHeight: 640,
    })
    const linux = windowChrome('linux', '/a')
    expect(linux.frame).toBe(false)
    expect(linux.titleBarOverlay).toBeUndefined()
    expect(linux.backgroundColor).toBe(THEME_COLORS.dark)
    expect(linux.icon?.replace(/\\/g, '/')).toBe('/a/icon.png')
  })

  it('the window never gets smaller than the studio can lay out (1024 × 640), on every system', () => {
    for (const p of ['win32', 'darwin', 'linux']) expect(windowChrome(p, '/a'), p).toMatchObject({ minWidth: 1024, minHeight: 640 })
  })
})

describe('theme in the shell', () => {
  it('starts in the last theme the studio reported, so the window does not flash the other one', () => {
    expect(windowChrome('linux', '/a', 'light').backgroundColor).toBe(THEME_COLORS.light)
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

  it('the window is the colour of the studio behind its panels (--ground), so nothing flashes before the page paints', () => {
    const css = readFileSync(new URL('../../studio/src/styles.css', import.meta.url), 'utf8')
    expect([...css.matchAll(/--ground: (#[0-9a-f]{6})/g)].map((m) => m[1])).toEqual([THEME_COLORS.dark, THEME_COLORS.light])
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
    expect(parseSavedPref(themeText('light', 'system'))).toBe('system')
    // Before 0.2.0 System was written down although nobody had chosen it: the start is Dark now.
    expect(parseSavedPref('{"theme":"light","pref":"system"}')).toBeNull()
    expect(parseSavedTheme('{"theme":"light","pref":"system"}')).toBe('dark')
    expect(parseSavedTheme(themeText('light', 'system'))).toBe('light')
    expect(parseSavedPref('{"theme":"light","pref":"light"}')).toBe('light')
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
