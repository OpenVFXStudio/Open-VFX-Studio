// The shape of the opening's scene (this folder is replaced as a whole, but for this file). It draws; everything about time, the
// window and the studio is the page's (src/opening/page.ts) and the shell's (src/opening/opening.ts).
export type Rect = { x: number; y: number; w: number; h: number }
export type Setup = {
  /** As large as the display in its own pixels; never resized. Clear, premultiplied. */
  canvas: HTMLCanvasElement
  /** Where the studio's window stands, in the canvas's pixels from its top left; whole numbers. */
  place: Rect
  /** Pixels to one of the page's (1, 1.25, 1.5, 2). */
  scale: number
  /** The window's round corners, in the canvas's pixels. */
  radius: number
  lang: string
  theme: 'dark' | 'light'
}
export interface Scene {
  /** Seconds from "the studio is ready" (at `tReady`) until the window's place is covered by its own first picture. Pure. */
  handAt(tReady: number): number
  /** Seconds the film goes on round the window after that. */
  readonly tail: number
  /** Does everything that costs something the first time; draws nothing that stays. */
  prepare(): void | Promise<void>
  /** What the rows' backs carry: the studio's window as it stands ready, as large as `place`; null: plain graphite. */
  back(picture: ImageBitmap | null): void
  /** t: seconds since the first picture. go: seconds since the studio is ready, -1 until then. level: 1 all of the work for
   *  blur and depth, 0 the least. From go >= handAt on `place` is exactly `back`; `through`: the studio stands beneath it, so
   *  `place` is clear but for light added on top. At go >= handAt + tail nothing is left. */
  draw(t: number, go: number, level: number, through: boolean): void
  /** Draws its dearest moment and waits until the card has done it. */
  probe(level: number): void
  dispose(): void
}
/** Null: the card cannot do it. */
export function open(setup: Setup): Scene | null
