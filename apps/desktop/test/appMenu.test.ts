// The hidden native menu keeps the system's shortcuts (close, quit, clipboard, the developer tools) and none of the
// browser's own (reload, zoom, full screen); Ctrl+Shift+R is the studio's (Record…).
import { describe, expect, it } from 'vitest'
import type { MenuItemConstructorOptions } from 'electron'
import { appMenuTemplate } from '../src/appMenu.js'

const items = (t: MenuItemConstructorOptions[]): MenuItemConstructorOptions[] =>
  t.flatMap((i) => [i, ...(Array.isArray(i.submenu) ? items(i.submenu as MenuItemConstructorOptions[]) : [])])

describe('the native menu', () => {
  for (const platform of ['win32', 'darwin', 'linux'] as const) {
    it(`has no Force Reload, so Ctrl+Shift+R reaches the studio (${platform})`, () => {
      const all = items(appMenuTemplate(platform))
      const roles = all.map((i) => i.role)
      expect(roles).not.toContain('viewMenu')
      expect(roles).not.toContain('forceReload')
      expect(all.filter((i) => typeof i.accelerator === 'string' && /shift/i.test(i.accelerator) && /\+R$/i.test(i.accelerator))).toEqual([])
      expect(roles).toEqual(expect.arrayContaining(['fileMenu', 'editMenu', 'toggleDevTools']))
    })

    it(`takes none of the browser's own keys that would reload, zoom or change the window under a render (${platform})`, () => {
      const roles = items(appMenuTemplate(platform)).map((i) => i.role)
      // Ctrl+R / F5 reload the studio (a render, an install or the agent's turn would lose its page), Ctrl+= / Ctrl+- /
      // Ctrl+0 zoom it, F11 is full screen: the user's call, 2026-12-11.
      for (const r of ['reload', 'forceReload', 'resetZoom', 'zoomIn', 'zoomOut', 'togglefullscreen']) expect(roles).not.toContain(r)
    })
  }

  it('is the menu the shell installs', async () => {
    const { readFileSync } = await import('node:fs')
    const { fileURLToPath } = await import('node:url')
    const main = readFileSync(fileURLToPath(new URL('../src/main.ts', import.meta.url)), 'utf8')
    expect(main).toContain('Menu.buildFromTemplate(appMenuTemplate(process.platform))')
    expect(main).not.toContain("role: 'viewMenu'")
  })

  it('keeps the app menu on macOS only', () => {
    expect(appMenuTemplate('darwin')[0]!.role).toBe('appMenu')
    expect(appMenuTemplate('win32').map((i) => i.role)).not.toContain('appMenu')
  })
})
