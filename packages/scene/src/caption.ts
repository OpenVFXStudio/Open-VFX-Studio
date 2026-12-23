// How a caption with a look is drawn: the one drawing the studio's preview and the render's caption page
// (caption-runtime-entry.ts, crates/ovs-render/src/captions.rs) share, so both break the lines and place the words alike.
// It draws in project pixels; the preview scales the whole, the render sets the page's scale.

import { drawSpoken, spokenReach, type Spoken } from './caption-spoken'

/** The fields of `CaptionLookSchema` (@ovs/project), written out here: this package does not import that one. */
export type Look = {
  font?: string | undefined
  size?: number | undefined
  weight?: number | undefined
  color?: string | undefined
  outline?: number | undefined
  outlineColor?: string | undefined
  background?: string | undefined
  backgroundOpacity?: number | undefined
  shadow?: boolean | undefined
  place?: 'top' | 'middle' | 'bottom' | undefined
  dx?: number | undefined
  dy?: number | undefined
  width?: number | undefined
  align?: 'left' | 'center' | 'right' | undefined
  spoken?: 'none' | 'color' | 'box' | 'size' | undefined
  spokenColor?: string | undefined
  reveal?: boolean | undefined
}
type Frame = { width: number; height: number }

/** Malgun Gothic is on every Windows and draws Korean and Latin alike. */
export const CAPTION_FONT = 'Malgun Gothic'

/** What a field that is not set is; `size` and `outline` depend on the frame (`shownLook`). */
export const CAPTION_DEFAULTS = {
  font: CAPTION_FONT,
  weight: 700,
  color: '#ffffff',
  outlineColor: '#000000',
  background: '',
  backgroundOpacity: 70,
  shadow: false,
  place: 'bottom',
  dx: 0,
  dy: 0,
  width: 80,
  align: 'center',
  spoken: 'none',
  /** Its own for each way (caption-spoken.ts). */
  spokenColor: '',
  reveal: false,
} as const

/** The size words get in a frame when none is set: the same share of its shorter side. */
export const captionSize = (width: number, height: number): number => Math.round(Math.min(width, height) * 0.052)

/** How far from its place's own line the words of a fresh look stand. On a tall picture (9:16) the apps that show it lay
 *  their buttons and the title over its foot, so words at the bottom begin a fifth of the height up, not 8 %.
 *  `CaptionLook::fresh_dy` in crates/ovs-project is the same. */
export const freshDy = (place: 'top' | 'middle' | 'bottom', frame: Frame): number => (place !== 'bottom' || frame.height * 2 < frame.width * 3 ? 0 : -Math.round(frame.height * 0.12))
/** The look a new caption track gets. */
export function freshLook(frame: Frame): { dy?: number } {
  const dy = freshDy('bottom', frame)
  return dy ? { dy } : {}
}

export type ShownLook = Required<{ [K in keyof Look]: NonNullable<Look[K]> }>

/** Every field as it is drawn. */
export function shownLook(look: Look, frame: Frame): ShownLook {
  const set = Object.fromEntries(Object.entries(look).filter(([, v]) => v !== undefined)) as Look
  const size = look.size ?? captionSize(frame.width, frame.height)
  return { ...CAPTION_DEFAULTS, size, outline: Math.round(size * 0.07), ...set } as ShownLook
}

const rgba = (hex: string, percent: number): string => `rgba(${[1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)).join(', ')}, ${percent / 100})`

/**
 * Draws `text` with `look` into `root`, which becomes the band the words stand in (a child of something as large as the
 * frame, in project pixels). Drawing again replaces what was there. `spoken`: which of its words is being said, for a look
 * that shows it.
 */
export function drawCaption(root: HTMLElement, text: string, look: Look, frame: Frame, spoken?: Spoken): void {
  const doc = root.ownerDocument
  const l = shownLook(look, frame)
  const wide = Math.round((frame.width * l.width) / 100)
  const margin = Math.round(frame.height * 0.08)
  root.style.cssText = 'all: initial'
  Object.assign(root.style, {
    position: 'absolute',
    display: 'flex',
    justifyContent: { left: 'flex-start', center: 'center', right: 'flex-end' }[l.align],
    left: `${Math.round((frame.width - wide) / 2) + l.dx}px`,
    width: `${wide}px`,
    pointerEvents: 'none',
  })
  if (l.place === 'top') root.style.top = `${margin + l.dy}px`
  else if (l.place === 'bottom') root.style.bottom = `${margin - l.dy}px`
  else Object.assign(root.style, { top: `${l.dy}px`, height: `${frame.height}px`, alignItems: 'center' })

  const box = doc.createElement('div')
  box.style.display = 'block'
  if (l.background && l.backgroundOpacity > 0) {
    box.style.backgroundColor = rgba(l.background, l.backgroundOpacity)
    box.style.padding = `${Math.round(l.size * 0.18)}px ${Math.round(l.size * 0.42)}px`
    box.style.borderRadius = `${Math.round(l.size * 0.14)}px`
  }
  const words = doc.createElement('div')
  words.textContent = text
  Object.assign(words.style, {
    fontFamily: `"${l.font}", "${CAPTION_FONT}", "Segoe UI", sans-serif`,
    fontSize: `${l.size}px`,
    fontWeight: String(l.weight),
    lineHeight: '1.32',
    color: l.color,
    textAlign: l.align,
    whiteSpace: 'pre-wrap',
    wordBreak: 'keep-all',
    overflowWrap: 'anywhere',
  })
  // Two lines of about the same length read better than a full one and a single word.
  words.style.setProperty('text-wrap', 'balance')
  // The outline is drawn behind the letters, so a thick one does not eat into them: twice as wide, half of it seen.
  if (l.outline > 0) {
    words.style.setProperty('-webkit-text-stroke', `${l.outline * 2}px ${l.outlineColor}`)
    words.style.setProperty('paint-order', 'stroke fill')
    words.style.setProperty('stroke-linejoin', 'round')
  }
  if (l.shadow) words.style.textShadow = `0 ${Math.round(l.size * 0.05)}px ${Math.round(l.size * 0.16)}px rgba(0, 0, 0, 0.75)`
  box.append(words)
  root.replaceChildren(box)
  if (spoken) drawSpoken(words, spoken, l, fit)
  else fit(words)
}

/** Text that wraps is as wide as it may be, not as its longest line: the box is drawn around the lines. `around`: the room
 *  a line has beside its first and last word, in project pixels. */
function fit(words: HTMLElement, around = 0): void {
  const range = words.ownerDocument.createRange()
  range.selectNodeContents(words)
  if (typeof range.getClientRects !== 'function') return // no layout (tests)
  // On the page's scale, which the preview has on an element around this one.
  const own = words.getBoundingClientRect().width
  const scale = words.offsetWidth > 0 ? own / words.offsetWidth : 1
  const rects = [...range.getClientRects()].filter((r) => r.width > 0)
  if (rects.length === 0 || !(scale > 0)) return
  const longest = Math.max(...rects.map((r) => r.right)) - Math.min(...rects.map((r) => r.left))
  words.style.width = `${Math.ceil(longest / scale + around) + 1}px`
}

/**
 * What a drawn caption covers, its outline and shadow with it: whole even pixels of the output, which is the frame times
 * `scale` (the picture is 4:2:0, so a caption on odd pixels would change its colours' edges). Null: nothing to see.
 */
export function captionBounds(root: HTMLElement, look: Look, frame: Frame, scale = 1): { x: number; y: number; w: number; h: number } | null {
  const l = shownLook(look, frame)
  if (!root.textContent?.trim()) return null
  const r = (root.firstElementChild as HTMLElement).getBoundingClientRect()
  const around = l.outline + (l.shadow ? Math.round(l.size * 0.4) : 0) + 4 + spokenReach(root, l, 1)
  const down = (v: number) => Math.max(0, 2 * Math.floor(((v - around) * scale) / 2))
  const up = (v: number, max: number) => Math.min(Math.round(max * scale), 2 * Math.ceil(((v + around) * scale) / 2))
  const [x, y, right, bottom] = [down(r.left), down(r.top), up(r.right, frame.width), up(r.bottom, frame.height)]
  return right > x && bottom > y ? { x, y, w: right - x, h: bottom - y } : null
}

/**
 * Where the letters of a drawn caption are in the frame, in whole project pixels: what other captions at the same time keep
 * clear of (`stackShifts`, @ovs/project). The empty strip above and below the letters is left out, so two lines whose letters
 * do not touch are no overlap. Drawn at its own size, not on a scaled stage. Null: nothing to see.
 */
export function captionBox(root: HTMLElement, look: Look, frame: Frame): { x: number; y: number; w: number; h: number } | null {
  if (!root.textContent?.trim() || !root.parentElement) return null
  const l = shownLook(look, frame)
  const boxed = l.background !== '' && l.backgroundOpacity > 0
  const strip = boxed ? 0 : Math.max(0, Math.round(l.size * 0.16) - l.outline)
  const [r, page] = [(root.firstElementChild as HTMLElement).getBoundingClientRect(), root.parentElement.getBoundingClientRect()]
  const [x, y] = [Math.round(r.left - page.left), Math.round(r.top - page.top) + strip]
  const [w, h] = [Math.round(r.width), Math.round(r.height) - 2 * strip]
  return w > 0 && h > 0 ? { x, y, w, h } : null
}
