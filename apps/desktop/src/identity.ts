// Who OVS is to Windows: the AppUserModelID (the taskbar, notifications) and the COM class Windows calls when a
// notification is clicked. Only the installed app has the installed app's: at the first notification Electron writes
// `<product name of the exe>.lnk` to the Start menu, so another copy with its name would take its shortcut over, and
// plain electron.exe would call us "Electron". Pure here; alerts.ts applies it.
import path from 'node:path'

export type Identity = { id: string; activator: string }
/** The id is electron-builder.yml's appId, which the installer puts on the shortcut. The class must never change: the
 *  shortcuts of installed apps carry it. */
export const INSTALLED: Identity = { id: 'studio.openvfx.app', activator: '{6B0B8D0C-6C0F-4C0B-9A55-0D8E7C1B52A1}' }
/** Runs from the source and unpacked builds. */
export const DEV: Identity = { id: 'studio.openvfx.app.dev', activator: '{6B0B8D0C-6C0F-4C0B-9A55-0D8E7C1B52DE}' }
const NAME = 'Open VFX Studio'
/** The exe of a run from the source (devElectron.mjs makes it). */
const DEV_NAME = 'Open VFX Studio Dev'

/** Electron says "packaged" of any exe that is not called electron.exe, so also of a run from the source with our own.
 *  `defaultApp`: Electron sets it when it was given an app's folder to run; a packaged app never has it. */
export const packagedApp = (says: boolean, defaultApp: boolean | undefined): boolean => says && !defaultApp

export type Who = Identity & { dev: boolean; notifies: boolean }

export function identityOf(o: { packaged: boolean; exe: string; exists: (file: string) => boolean; /** OVS_DEV_NOTIFICATIONS=1 */ asked: boolean }): Who {
  const name = path.win32.basename(o.exe, '.exe')
  // The installer puts the uninstaller beside the exe; an unpacked build has none.
  if (o.packaged && name === NAME && o.exists(path.win32.join(path.win32.dirname(o.exe), `Uninstall ${NAME}.exe`))) return { ...INSTALLED, dev: false, notifies: true }
  return { ...DEV, dev: true, notifies: o.asked && name === DEV_NAME }
}

/** The windows' icon, in assets/: a dev run's is marked, as the installed OVS may be open beside it. */
export const iconFile = (platform: string, dev: boolean): string => (platform !== 'win32' ? 'icon.png' : dev ? 'icon-dev.ico' : 'icon.ico')

/** What a dev run's notifications leave in Windows (Electron writes the first two, Windows the last). */
export const leftBehind = (appData: string): { shortcut: string; keys: string[] } => ({
  shortcut: path.win32.join(appData, 'Microsoft', 'Windows', 'Start Menu', 'Programs', `${DEV_NAME}.lnk`),
  keys: [`HKCU\\Software\\Classes\\CLSID\\${DEV.activator}`, `HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings\\${DEV.id}`],
})
