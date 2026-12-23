import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { SPLASH_AFTER_MS, SPLASH_SEEN_MS, splashHold, splashMedia, splashOptions, splashPage, splashWait } from '../src/splash.js'

const MEDIA = { moving: 'file:///a/loading.webp', still: 'file:///a/loading.png' }

describe('loading screen', () => {
  it('shows only the logo: no words, no backdrop', () => {
    const page = splashPage(MEDIA)
    expect(page).not.toContain('Open VFX Studio')
    expect(page).not.toMatch(/class="(name|status)"/)
    expect(page).toMatch(/html,body\{[^}]*background:transparent/)
  })

  it('plays the icon loop: the film runs and a light traces the infinity, over and over, silently', () => {
    const page = splashPage(MEDIA)
    expect(page).toMatch(/<img class="moving" src="file:\/\/\/a\/loading\.webp"/)
    // The file goes round by itself, for ever, in four seconds.
    const b = readFileSync(new URL('../assets/loading.webp', import.meta.url))
    const at = b.indexOf('ANIM')
    expect(b.readUInt16LE(at + 12)).toBe(0)
    let ms = 0
    for (let i = b.indexOf('ANMF'); i > 0; i = b.indexOf('ANMF', i + 4)) ms += b.readUIntLE(i + 20, 3)
    expect(Math.abs(ms - 4000)).toBeLessThan(60)
  })

  it('runs no script', () => {
    const page = splashPage(MEDIA)
    expect(page).not.toMatch(/<script/)
    expect(page).toMatch(/default-src 'none'/)
    expect(splashOptions('/a').webPreferences.javascript).toBe(false)
  })

  it('stands still for reduced motion: the icon picture', () => {
    expect(splashPage(MEDIA)).toMatch(/prefers-reduced-motion: reduce[\s\S]*\.moving\{display:none\}[\s\S]*\.still\{display:block\}/)
  })

  it.skipIf(process.platform !== 'win32')('finds the loop beside the app, outside the asar archive once packaged', () => {
    const dev = splashMedia('C:\\repo\\apps\\desktop\\assets', false)
    expect(dev.moving).toBe('file:///C:/repo/apps/desktop/assets/loading.webp')
    const packed = splashMedia('C:\\Program Files\\Open VFX Studio\\resources\\app.asar\\assets', true)
    expect(packed.moving).toBe('file:///C:/Program%20Files/Open%20VFX%20Studio/resources/app.asar.unpacked/assets/loading.webp')
    expect(packed.still).toMatch(/app\.asar\.unpacked\/assets\/loading\.png$/)
  })

  it('comes only when the start takes a while: just before the studio it would only flash', () => {
    expect(splashWait(1000, 1380)).toBe(SPLASH_AFTER_MS - 380) // its picture is ready early: it waits
    expect(splashWait(1000, 3000)).toBe(0) // a slow PC took long to paint it: at once
  })

  it('once seen, stays long enough to read as the logo; not seen, it holds nothing up', () => {
    expect(splashHold(1000, 1100)).toBe(SPLASH_SEEN_MS - 100)
    expect(splashHold(1000, 2500)).toBe(0) // the core took longer: hand over at once
    expect(splashHold(null, 2500)).toBe(0) // it never came
  })

  it('waits unseen, its rise held back until it is shown', () => {
    expect(splashOptions('/a').show).toBe(false)
    expect(splashPage(MEDIA)).toMatch(/\.logo\{[^}]*animation:rise [^;]*;animation-play-state:paused/)
  })

  it('is a small transparent frameless window, so only the logo floats on the desktop', () => {
    const o = splashOptions('/a')
    expect(o).toMatchObject({ width: 220, height: 220, frame: false, transparent: true, backgroundColor: '#00000000', hasShadow: false, resizable: false })
    expect(o.icon?.replace(/\\/g, '/')).toMatch(/^\/a\/icon\./)
  })
})
