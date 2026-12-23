// The native menu (main.ts `buildMenu`). The studio draws its own File / Help menus and handles their shortcuts
// (Ctrl+N/O/I/E/Z, Ctrl+Shift+R for Record…); this menu only keeps the system's own shortcuts: close/quit, the clipboard
// and the developer tools. None of the browser's own: no reload (Ctrl+R would drop the studio's page under a render, an
// install or the agent's turn), no page zoom, no full screen (the user's call, 2026-12-11). The View menu is spelled out
// instead of `role: 'viewMenu'`, which brings all of those (and Force Reload on Ctrl+Shift+R).
// On Windows and Linux it is never shown. A Mac shows it at the top of the screen always: there it is a menu to be read, in
// the studio's language, and Edit works on the timeline as its keys do, not only on text.
import type { MenuItemConstructorOptions } from 'electron'
import type { MenuWords } from './menuWords.js'

/** A command of the menu that is the studio's first: the key that asks for it there, and what macOS calls it for text. */
export type MenuKey = { role?: 'undo' | 'redo' | 'cut' | 'copy' | 'paste' | 'delete' | 'selectAll'; key: string; code: string; meta: boolean; shift: boolean }

/** `press`: a studio's command was asked for; by its key only when the page had no use for that key. */
export function appMenuTemplate(platform: NodeJS.Platform, w: MenuWords, press: (k: MenuKey, byKeyboard: boolean) => void): MenuItemConstructorOptions[] {
  if (platform !== 'darwin') return [{ role: 'fileMenu' }, { role: 'editMenu' }, { label: 'View', submenu: [{ role: 'toggleDevTools' }] }]
  const own = (label: string, k: MenuKey, accelerator?: string): MenuItemConstructorOptions => ({
    label,
    ...(accelerator ? { accelerator } : {}),
    click: (_item, _window, e) => press(k, e.triggeredByAccelerator === true),
  })
  const letter = (role: NonNullable<MenuKey['role']>, key: string, shift = false): MenuKey => ({ role, key, code: `Key${key.toUpperCase()}`, meta: true, shift })
  return [
    {
      label: 'Open VFX Studio',
      submenu: [
        { role: 'about', label: w.about },
        { type: 'separator' },
        own(w.settings, { key: ',', code: 'Comma', meta: true, shift: false }, 'Cmd+,'),
        { type: 'separator' },
        { role: 'hide', label: w.hide },
        { role: 'hideOthers', label: w.hideOthers },
        { role: 'unhide', label: w.showAll },
        { type: 'separator' },
        { role: 'quit', label: w.quit },
      ],
    },
    {
      label: w.edit,
      submenu: [
        own(w.undo, letter('undo', 'z'), 'Cmd+Z'),
        own(w.redo, letter('redo', 'z', true), 'Shift+Cmd+Z'),
        { type: 'separator' },
        own(w.cut, letter('cut', 'x'), 'Cmd+X'),
        own(w.copy, letter('copy', 'c'), 'Cmd+C'),
        own(w.paste, letter('paste', 'v'), 'Cmd+V'),
        own(w.delete, { role: 'delete', key: 'Backspace', code: 'Backspace', meta: false, shift: false }),
        own(w.selectAll, letter('selectAll', 'a'), 'Cmd+A'),
      ],
    },
    {
      role: 'window',
      label: w.window,
      submenu: [
        { role: 'minimize', label: w.minimize },
        { role: 'zoom', label: w.zoom },
        { type: 'separator' },
        { role: 'close', label: w.close },
        { role: 'toggleDevTools', visible: false },
      ],
    },
  ]
}

/** Run in the studio's page: the key as if it had been pressed there; true when something took it. */
export const pressInPage = (k: MenuKey): string =>
  `(() => { const o = ${JSON.stringify({ key: k.key, code: k.code, metaKey: k.meta, shiftKey: k.shift, bubbles: true, cancelable: true })}; ` +
  `const at = document.activeElement ?? document.body; const taken = !at.dispatchEvent(new KeyboardEvent('keydown', o)); ` +
  `at.dispatchEvent(new KeyboardEvent('keyup', o)); return taken })()`
