// The word being said, in a caption that is drawn by caption.ts: in another colour, in a box, or bigger, and with
// `reveal` the words after it not there yet. Every state of a caption has the same words in the same places, so nothing
// moves while it is spoken: only colours change, and the box and the bigger word are laid over the lines.
import type { ShownLook } from './caption'

/** What a caption looks like at one moment: its text in the words it is said in, and the one being said (-1: none yet). */
export type Spoken = { words: readonly string[]; at: number }

/** The colour the word, or its box, has when none is set. */
export const SPOKEN_COLOR = { color: '#ffe14a', box: '#ff4d2e' } as const

/** How far the box stands out around the word's letters, as a share of the size of the words. */
const BOX = { x: 0.13, y: 0.03, round: 0.16 }
/** How much bigger the word gets: this much of the size of the words, but never less or more than these shares. */
const GROW = { by: 0.3, least: 0.08, most: 0.2 }

const growth = (size: number, width: number): number => 1 + Math.min(GROW.most, Math.max(GROW.least, (size * GROW.by) / Math.max(1, width)))

/** The words of the text as pieces of one flow, the spaces around them outside, so that what is laid on a word fits its letters. */
function flow(doc: Document, words: readonly string[]): { all: HTMLElement; spans: HTMLElement[] } {
  const all = doc.createElement('div')
  const spans = words.map((w) => {
    const span = doc.createElement('span')
    span.textContent = w.trim()
    const lead = w.length - w.trimStart().length
    all.append(w.slice(0, lead), span, w.trim() ? w.slice(w.trimEnd().length) : '')
    return span
  })
  return { all, spans }
}

/**
 * Draws the words into `into`, an element with the look's own letters (font, size, outline). The outline is a layer of its
 * own under all the letters: words are drawn one after the other, and the outline of one would lie on the word before it.
 */
export function drawSpoken(into: HTMLElement, spoken: Spoken, look: ShownLook, fit: (words: HTMLElement) => void): void {
  const doc = into.ownerDocument
  const top = flow(doc, spoken.words)
  const layers = [top]
  into.style.position = 'relative'
  into.style.isolation = 'isolate'
  Object.assign(top.all.style, { position: 'relative', zIndex: '2' })
  into.replaceChildren(top.all)
  fit(top.all)
  if (look.outline > 0 || look.shadow) {
    const under = flow(doc, spoken.words)
    Object.assign(under.all.style, { position: 'absolute', left: '0', top: '0', zIndex: '1', width: top.all.style.width || '100%' })
    if (look.outline > 0) under.all.style.color = look.outlineColor
    into.prepend(under.all)
    layers.push(under)
    top.all.style.setProperty('-webkit-text-stroke', '0')
    top.all.style.textShadow = 'none'
  }
  if (look.reveal) for (const l of layers) l.spans.forEach((s, i) => i > spoken.at && (s.style.visibility = 'hidden'))
  const word = top.spans[spoken.at]
  if (!word?.textContent || look.spoken === 'none') return

  const color = look.spokenColor || (look.spoken === 'box' ? SPOKEN_COLOR.box : look.spoken === 'color' ? SPOKEN_COLOR.color : look.color)
  if (look.spoken !== 'box') word.style.color = color
  if (typeof word.getClientRects !== 'function' || look.spoken === 'color') return
  const page = into.getBoundingClientRect()
  // On the page's scale, which the preview has on an element around this one.
  const scale = into.offsetWidth > 0 ? page.width / into.offsetWidth : 1
  const rects = [...word.getClientRects()].filter((r) => r.width > 0).map((r) => ({ x: (r.left - page.left) / scale, y: (r.top - page.top) / scale, w: r.width / scale, h: r.height / scale }))
  if (!(scale > 0) || !rects.length) return
  if (look.spoken === 'box') {
    // A word over two lines has a box on each.
    for (const r of rects) {
      const box = doc.createElement('div')
      const [x, y] = [look.size * BOX.x, look.size * BOX.y]
      Object.assign(box.style, { position: 'absolute', zIndex: '0', left: `${r.x - x}px`, top: `${r.y - y}px`, width: `${r.w + 2 * x}px`, height: `${r.h + 2 * y}px`, background: color, borderRadius: `${look.size * BOX.round}px` })
      into.prepend(box)
    }
    return
  }
  // Over two lines it cannot grow about its middle: its colour alone says it.
  const [r] = rects
  if (rects.length > 1 || !r) return
  const big = doc.createElement('div')
  big.textContent = word.textContent
  Object.assign(big.style, {
    position: 'absolute', zIndex: '3', left: `${r.x + r.w / 2}px`, top: `${r.y + r.h / 2}px`, color, whiteSpace: 'pre', lineHeight: 'normal',
    transform: `translate(-50%, -50%) scale(${growth(look.size, r.w)})`,
  })
  into.append(big)
  for (const l of layers) l.spans[spoken.at]!.style.visibility = 'hidden'
}

/** How far the word being said may stand out of the lines, right and left and up and down, in project pixels. */
export function spokenReach(into: HTMLElement, look: ShownLook, scale: number): number {
  if (look.spoken === 'box') return Math.ceil(look.size * BOX.x)
  if (look.spoken !== 'size') return 0
  const widths = [...into.querySelectorAll('span')].map((s) => s.getBoundingClientRect().width / scale)
  return Math.ceil(Math.max(0, ...widths.map((w) => (Math.max(w, look.size * 1.4) * (growth(look.size, w) - 1)) / 2)))
}
