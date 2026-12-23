// A caption without a look (older projects), as the export makes it: it writes one that fits with ffmpeg's `drawtext`
// (crates/ovs-render/src/compose/graph.rs), which this follows, and one wider than the picture with a look that wraps
// (crates/ovs-render/src/caption_plain.rs, the same numbers).
import { CAPTION_FONTS, drawCaption, type Look } from './caption'

type Frame = { width: number; height: number }

/** Project pixels, whatever the project's size. */
const SIZE = 56
const OUTLINE = 4
/** From one line to the next, in the font's own measure: Malgun Gothic's, on a Mac Apple SD Gothic Neo's. */
export const lineOf = (platform: string) => (platform.startsWith('Mac') ? 1.2 : 1.33)
const LINE = lineOf(navigator.platform)

/** What a wrapped one is drawn with. */
export const plainLook = (frame: Frame): Look => ({ size: SIZE, weight: 400, outline: OUTLINE, width: 90, dy: -Math.round(frame.height * 0.04) })

/** Draws it into `root`, a child of something as large as the frame in project pixels. True: it is too wide and wraps. */
export function drawPlain(root: HTMLElement, text: string, frame: Frame): boolean {
  const words = root.ownerDocument.createElement('div')
  words.textContent = text
  root.style.cssText = 'all: initial'
  Object.assign(root.style, { position: 'absolute', left: '0', bottom: '0', pointerEvents: 'none' })
  Object.assign(words.style, {
    width: 'max-content',
    fontFamily: CAPTION_FONTS,
    fontSize: `${SIZE}px`,
    fontWeight: '400',
    lineHeight: String(LINE),
    color: '#ffffff',
    textAlign: 'left',
    whiteSpace: 'pre',
  })
  words.style.setProperty('-webkit-text-stroke', `${OUTLINE * 2}px #000000`)
  words.style.setProperty('paint-order', 'stroke fill')
  words.style.setProperty('stroke-linejoin', 'round')
  root.replaceChildren(words)
  const wide = words.offsetWidth
  if (wide > frame.width) {
    drawCaption(root, text, plainLook(frame), frame)
    return true
  }
  root.style.left = `${Math.round((frame.width - wide) / 2)}px`
  root.style.bottom = `${Math.round(frame.height * 0.12) - (wide > 0 ? belowInk(words, text) : 0)}px`
  return false
}

/** `drawtext` stands the lowest letter, not the line, on its place: how much of the last line's box is under its letters. */
function belowInk(words: HTMLElement, text: string): number {
  const pen = words.ownerDocument.createElement('canvas').getContext('2d')
  if (!pen) return 0
  pen.font = `400 ${SIZE}px ${CAPTION_FONTS}`
  const m = pen.measureText(text.slice(text.lastIndexOf('\n') + 1))
  const own = m.fontBoundingBoxAscent + m.fontBoundingBoxDescent
  return Math.round((SIZE * LINE - own) / 2 + m.fontBoundingBoxDescent - m.actualBoundingBoxDescent)
}
