// The never-shown native menu (main.ts `buildMenu`). The studio draws its own File / Help menus and handles their
// shortcuts (Ctrl+N/O/I/E/Z, Ctrl+Shift+R for Record…); this menu only keeps the system's own shortcuts: close/quit,
// the clipboard and the developer tools. None of the browser's own: no reload (Ctrl+R would drop the studio's page under
// a render, an install or the agent's turn), no page zoom, no full screen (the user's call, 2026-12-11). The View menu
// is spelled out instead of `role: 'viewMenu'`, which brings all of those (and Force Reload on Ctrl+Shift+R).
import type { MenuItemConstructorOptions } from 'electron'

export function appMenuTemplate(platform: NodeJS.Platform): MenuItemConstructorOptions[] {
  const view: MenuItemConstructorOptions = {
    label: 'View',
    submenu: [{ role: 'toggleDevTools' }],
  }
  const template: MenuItemConstructorOptions[] = [{ role: 'fileMenu' }, { role: 'editMenu' }, view]
  if (platform === 'darwin') template.unshift({ role: 'appMenu' })
  return template
}
