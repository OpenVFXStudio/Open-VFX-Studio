// On a Mac, an app opened from its disk image, or where a browser put it, runs from a place that is gone once it closes:
// the image is taken out, or macOS started a copy in a folder of its own (`AppTranslocation`, a new one each time). What
// OVS writes down about itself there (app.json, the agents' settings) would lead nowhere. So it asks to be moved to
// Applications, and does not go on from there. Pure here (no electron import) so it is testable; main.ts has the dialogs.
import { accessSync, constants } from 'node:fs'

/** An own drive lies under /Volumes too, but it can be written; the image OVS comes in cannot. */
export function readOnlyVolume(dir: string): boolean {
  try {
    accessSync(dir, constants.W_OK)
    return false
  } catch (e) {
    return (e as NodeJS.ErrnoException).code === 'EROFS'
  }
}

export function passingPlace(o: { platform: NodeJS.Platform; packaged: boolean; execPath: string; readOnly: (dir: string) => boolean }): boolean {
  if (o.platform !== 'darwin' || !o.packaged) return false
  if (o.execPath.includes('/AppTranslocation/')) return true
  const volume = /^\/Volumes\/[^/]+/.exec(o.execPath)
  return !!volume && o.readOnly(volume[0])
}

export type Conflict = 'exists' | 'existsAndRunning'
export type Mover = {
  /** Move or quit. */
  ask(): Promise<boolean>
  /** Another OVS runs: closed now, or quit. */
  closeFirst(): Promise<boolean>
  failed(): Promise<void>
  /** No other OVS runs. */
  alone(): boolean
  /** Electron's `app.moveToApplicationsFolder`: true once the moved app is on its way, false when it was held or the
   * password was not given; throws when the copy failed. */
  move(onConflict: (c: Conflict) => boolean): boolean
}

/** Whether the moved app takes over. Otherwise the person quits. */
export async function moveIn(m: Mover): Promise<boolean> {
  while (await m.ask()) {
    for (;;) {
      let running = !m.alone()
      if (!running) {
        try {
          if (m.move((c) => !(running = c === 'existsAndRunning'))) return true
        } catch {
          await m.failed()
          return false
        }
        if (!running) break
      }
      if (!(await m.closeFirst())) return false
    }
  }
  return false
}
