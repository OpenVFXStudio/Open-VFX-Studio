// Where the studio's window opens, worked out before it is there: the opening's film winds round exactly this rectangle. Pure.
export type Rect = { x: number; y: number; width: number; height: number }
export type DisplayPlace = { bounds: Rect; workArea: Rect; scaleFactor: number }

/** The studio's size where there is room for it. */
export const STUDIO_SIZE = { width: 1440, height: 900 }

/** The smallest number of the system's units (DIP) that is a whole number of pixels: 1 at 100 and 200 %, 4 at 125 %, 2 at 150 %. */
export function wholeStep(scale: number): number {
  for (let n = 1; n <= 8; n++) if (Math.abs(n * scale - Math.round(n * scale)) < 1e-6) return n
  return 1
}

/** The window in the middle of the display's free part, no larger than that, every edge on a whole pixel; and the same
 *  rectangle in the display's own pixels, from its top left. */
export function studioPlace(d: DisplayPlace, want = STUDIO_SIZE): { bounds: Rect; pixels: { x: number; y: number; w: number; h: number } } {
  const step = wholeStep(d.scaleFactor)
  const down = (v: number) => Math.floor(v / step) * step
  const up = (v: number) => Math.ceil(v / step) * step
  const left = up(d.workArea.x - d.bounds.x)
  const top = up(d.workArea.y - d.bounds.y)
  const free = { width: down(d.workArea.x - d.bounds.x + d.workArea.width) - left, height: down(d.workArea.y - d.bounds.y + d.workArea.height) - top }
  const width = Math.min(down(want.width), free.width)
  const height = Math.min(down(want.height), free.height)
  const x = left + down((free.width - width) / 2)
  const y = top + down((free.height - height) / 2)
  const px = (v: number) => Math.round(v * d.scaleFactor)
  return { bounds: { x: d.bounds.x + x, y: d.bounds.y + y, width, height }, pixels: { x: px(x), y: px(y), w: px(width), h: px(height) } }
}

/** The corners Windows 11 gives a window, in its own pixels; older ones are square. */
export const cornerOf = (platform: string, release: string, scale: number): number => {
  if (platform === 'darwin') return 10 * scale
  return platform === 'win32' && Number(release.split('.')[2] ?? 0) >= 22000 ? 8 * scale : 0
}

/** Settings › Appearance › Opening animation (kept by the studio, uiPrefs.ts). */
export const OPENING_PREF = 'ovs.openingAnimation'
export const filmWanted = (pref: string | null, lessMotion: boolean): boolean => pref !== 'off' && !lessMotion
