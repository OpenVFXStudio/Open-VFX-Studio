// One OVS at a time. Launching it again (its shortcut, or an agent opening OVS) brings the open window forward and
// opens the project the launch was given, instead of a second window on the same core.
import path from 'node:path'

/** The project folder a launch was given: the first argument that is not a flag, after the executable (packaged)
 * or after electron and the app folder (development). */
export function projectArg(argv: string[], packaged: boolean): string | null {
  return argv.slice(packaged ? 1 : 2).find((a) => !a.startsWith('-')) ?? null
}

/** The parts of the window this needs. */
export type Focusable = { isMinimized(): boolean; restore(): void; show(): void; focus(): void }

/** A second launch: bring `win` forward and open the project it named (`open`, with an absolute path). */
export function onSecondInstance(win: Focusable | null, argv: string[], packaged: boolean, open: (dir: string) => void): void {
  if (win) {
    if (win.isMinimized()) win.restore()
    win.show()
    win.focus()
  }
  const dir = projectArg(argv, packaged)
  if (dir) open(path.resolve(dir))
}

/** Where a run from the source tree keeps its settings: its own folder, so it neither reads nor writes the installed
 * app's (both are named "desktop") and takes a different single-instance lock. Null when the launch chose its own
 * `--user-data-dir`. */
export function devUserDataDir(argv: string[], appData: string): string | null {
  if (argv.some((a) => a === '--user-data-dir' || a.startsWith('--user-data-dir='))) return null
  return path.join(appData, 'desktop-dev')
}
