// Who OVS is to Windows (identity.ts): only the installed app is the installed app. Electron writes a Start menu shortcut
// named after the exe at the first notification, so a copy with the installed app's name would take its shortcut over.
import { describe, expect, it } from 'vitest'
import { DEV, INSTALLED, identityOf, iconFile, leftBehind } from '../src/identity.js'

const at = (over: Partial<Parameters<typeof identityOf>[0]>) =>
  identityOf({ packaged: true, exe: 'C:\\Test\\Open VFX Studio\\Open VFX Studio.exe', exists: (f) => f === 'C:\\Test\\Open VFX Studio\\Uninstall Open VFX Studio.exe', asked: false, ...over })

describe('identityOf', () => {
  it('the installed app: its own identity, and it notifies', () => {
    expect(at({})).toEqual({ ...INSTALLED, dev: false, notifies: true })
    expect(INSTALLED.id).toBe('studio.openvfx.app')
  })
  it('an unpacked build is not the installed app, and with its name it may never notify', () => {
    expect(at({ exists: () => false })).toEqual({ ...DEV, dev: true, notifies: false })
    expect(at({ exists: () => false, asked: true }).notifies).toBe(false)
  })
  it('the dev exe notifies when asked to', () => {
    const exe = 'C:\\repo\\.cache\\electron-dev\\45\\Open VFX Studio Dev.exe'
    expect(at({ packaged: false, exe }).notifies).toBe(false)
    expect(at({ packaged: false, exe, asked: true })).toEqual({ ...DEV, dev: true, notifies: true })
    expect(at({ packaged: true, exe, exists: () => false, asked: true })).toEqual({ ...DEV, dev: true, notifies: true })
  })
  it('plain electron.exe never does: it would say Electron', () => {
    expect(at({ packaged: false, exe: 'C:\\repo\\node_modules\\electron\\dist\\electron.exe', asked: true }).notifies).toBe(false)
  })
  it('another product built from this source (the update test) is not the installed app either', () => {
    expect(at({ exe: 'C:\\x\\OVS Update Test.exe', exists: () => true })).toMatchObject({ dev: true, notifies: false })
  })
})

it('a dev run has the icon marked as dev', () => {
  expect(iconFile('win32', false)).toBe('icon.ico')
  expect(iconFile('win32', true)).toBe('icon-dev.ico')
  expect(iconFile('linux', true)).toBe('icon.png')
})

it('what a dev run’s notifications leave in Windows, to be taken back when it ends', () => {
  expect(leftBehind('C:\\Users\\me\\AppData\\Roaming')).toEqual({
    shortcut: 'C:\\Users\\me\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs\\Open VFX Studio Dev.lnk',
    keys: [
      `HKCU\\Software\\Classes\\CLSID\\${DEV.activator}`,
      'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings\\studio.openvfx.app.dev',
    ],
  })
})
