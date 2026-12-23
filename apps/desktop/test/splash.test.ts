import { describe, expect, it } from 'vitest'
import { SPLASH_AFTER_MS, SPLASH_SEEN_MS, splashHold, splashMedia, splashOptions, splashPage, splashWait } from '../src/splash.js'

const MEDIA = { video: 'file:///a/loading.webm', still: 'file:///a/loading.png' }

describe('loading screen', () => {
  it('shows only the logo: no words, no backdrop', () => {
    const page = splashPage(MEDIA)
    expect(page).not.toContain('Open VFX Studio')
    expect(page).not.toMatch(/class="(name|status)"/)
    expect(page).toMatch(/html,body\{[^}]*background:transparent/)
  })

  it('plays the icon loop: the film runs and a light traces the infinity, over and over, silently', () => {
    const page = splashPage(MEDIA)
    expect(page).toMatch(/<video [^>]*src="file:\/\/\/a\/loading\.webm"/)
    for (const a of ['autoplay', 'loop', 'muted', 'playsinline']) expect(page).toMatch(new RegExp(`<video [^>]*\\b${a}\\b`))
    expect(page).toMatch(/<video [^>]*poster="file:\/\/\/a\/loading\.png"/)
  })

  it('shows no player controls on the loop and runs no script', () => {
    const page = splashPage(MEDIA)
    expect(page).toMatch(/video::-webkit-media-controls\{display:none !important\}/)
    expect(page).not.toMatch(/<script/)
    expect(page).toMatch(/default-src 'none'/)
    expect(splashOptions('/a').webPreferences.javascript).toBe(true)
  })

  it('stands still for reduced motion: the icon picture, no video', () => {
    expect(splashPage(MEDIA)).toMatch(/prefers-reduced-motion: reduce[\s\S]*video\{display:none\}[\s\S]*\.still\{display:block\}/)
  })

  it.skipIf(process.platform !== 'win32')('finds the loop beside the app, outside the asar archive once packaged', () => {
    const dev = splashMedia('C:\\repo\\apps\\desktop\\assets', false)
    expect(dev.video).toBe('file:///C:/repo/apps/desktop/assets/loading.webm')
    const packed = splashMedia('C:\\Program Files\\Open VFX Studio\\resources\\app.asar\\assets', true)
    expect(packed.video).toBe('file:///C:/Program%20Files/Open%20VFX%20Studio/resources/app.asar.unpacked/assets/loading.webm')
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
