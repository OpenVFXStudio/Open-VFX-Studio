// The hidden native menu keeps the system's shortcuts (close, quit, clipboard, the developer tools) and none of the
// browser's own (reload, zoom, full screen); Ctrl+Shift+R is the studio's (Record…).
import { describe, expect, it } from 'vitest'
import type { MenuItemConstructorOptions } from 'electron'
import { appMenuTemplate, pressInPage, type MenuKey } from '../src/appMenu.js'
import { LANGS } from '../src/words/index.js'
import { menuWords } from '../src/menuWords.js'

const template = (platform: NodeJS.Platform, press: (k: MenuKey, byKeyboard: boolean) => void = () => {}) => appMenuTemplate(platform, menuWords('en'), press)
const items = (t: MenuItemConstructorOptions[]): MenuItemConstructorOptions[] =>
  t.flatMap((i) => [i, ...(Array.isArray(i.submenu) ? items(i.submenu as MenuItemConstructorOptions[]) : [])])

describe('the native menu', () => {
  for (const platform of ['win32', 'darwin', 'linux'] as const) {
    it(`has no Force Reload, so Ctrl+Shift+R reaches the studio (${platform})`, () => {
      const all = items(template(platform))
      const roles = all.map((i) => i.role)
      expect(roles).not.toContain('viewMenu')
      expect(roles).not.toContain('forceReload')
      expect(all.filter((i) => typeof i.accelerator === 'string' && /shift/i.test(i.accelerator) && /\+R$/i.test(i.accelerator))).toEqual([])
      expect(roles).toEqual(expect.arrayContaining(platform === 'darwin' ? ['quit', 'close', 'toggleDevTools'] : ['fileMenu', 'editMenu', 'toggleDevTools']))
    })

    it(`takes none of the browser's own keys that would reload, zoom or change the window under a render (${platform})`, () => {
      const roles = items(template(platform)).map((i) => i.role)
      // Ctrl+R / F5 reload the studio (a render, an install or the agent's turn would lose its page), Ctrl+= / Ctrl+- /
      // Ctrl+0 zoom it, F11 is full screen: the user's call, 2026-12-11.
      for (const r of ['reload', 'forceReload', 'resetZoom', 'zoomIn', 'zoomOut', 'togglefullscreen']) expect(roles).not.toContain(r)
    })
  }

  it('is the menu the shell installs', async () => {
    const { readFileSync } = await import('node:fs')
    const { fileURLToPath } = await import('node:url')
    const main = readFileSync(fileURLToPath(new URL('../src/main.ts', import.meta.url)), 'utf8')
    expect(main).toContain('Menu.buildFromTemplate(appMenuTemplate(process.platform, ')
    expect(main).not.toContain("role: 'viewMenu'")
  })

  it('keeps the app menu on macOS only', () => {
    expect(items([template('darwin')[0]!]).map((i) => i.role)).toEqual(expect.arrayContaining(['about', 'hide', 'quit']))
    expect(items(template('win32')).map((i) => i.role)).not.toContain('about')
  })
})

// A Mac shows its menu bar always, so there it is read: in the studio's language, and what it offers works.
describe('the menu bar of a Mac', () => {
  const seen = (t: MenuItemConstructorOptions[]) => items(t).filter((i) => i.visible !== false && i.type !== 'separator')

  it('speaks the studio’s language, in every item', () => {
    for (const l of LANGS) {
      const words = ['Open VFX Studio', ...(Object.values(menuWords(l)) as string[])]
      for (const i of seen(appMenuTemplate('darwin', menuWords(l), () => {}))) expect(words, `${l}: ${i.role ?? i.label}`).toContain(i.label)
    }
    expect(template('darwin').map((i) => i.label)).toEqual(['Open VFX Studio', 'Edit', 'Window'])
  })

  it('has the keys everybody knows there, and hides the developer tools', () => {
    const all = items(template('darwin'))
    const roles = all.map((i) => i.role)
    expect(roles).toEqual(expect.arrayContaining(['minimize', 'zoom', 'close', 'hide', 'hideOthers']))
    expect(all.find((i) => i.role === 'toggleDevTools')!.visible).toBe(false)
  })

  it('asks the studio for what is the studio’s: undo in the menu undoes the last edit, not only typing', () => {
    const asked: [string, boolean][] = []
    const t = template('darwin', (k, byKeyboard) => asked.push([k.role ?? k.key, byKeyboard]))
    const click = (label: string, triggeredByAccelerator: boolean) => (items(t).find((i) => i.label === label)!.click as unknown as (a: unknown, b: unknown, e: unknown) => void)(null, null, { triggeredByAccelerator })
    click('Undo', false)
    click('Undo', true)
    click('Settings…', false)
    expect(asked).toEqual([['undo', false], ['undo', true], [',', false]])
  })

  it('presses the key where the keyboard is, and says whether anything took it', () => {
    const seen: string[] = []
    const page = (takes: boolean) => ({ activeElement: { dispatchEvent: (e: { type: string; key: string; metaKey: boolean; shiftKey: boolean }) => (seen.push(`${e.type} ${e.metaKey}${e.shiftKey}${e.key}`), !(takes && e.type === 'keydown')) }, body: null })
    class Key {
      constructor(readonly type: string, o: object) {
        Object.assign(this, o)
      }
    }
    const run = (takes: boolean) => new Function('document', 'KeyboardEvent', `return ${pressInPage({ role: 'redo', key: 'z', code: 'KeyZ', meta: true, shift: true })}`)(page(takes), Key) as boolean
    expect([run(true), run(false)]).toEqual([true, false])
    expect(seen.slice(0, 2)).toEqual(['keydown truetruez', 'keyup truetruez'])
  })
})
