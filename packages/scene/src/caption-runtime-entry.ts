// Entry for dist/caption-runtime.js, the script of the render's caption page (crates/ovs-render/src/captions.rs): it
// draws one caption after another in one page, each at the project's size, and says what part of the output it covers.
import { captionBounds, captionBox, drawCaption, type Look } from './caption'
import { drawPlain } from './caption-plain'

type Drawn = NonNullable<ReturnType<typeof captionBounds>> & { box: ReturnType<typeof captionBox> }
type Page = {
  __ovsCaption?: (text: string, look: Look | null, width: number, height: number, scale: number, words?: string[], at?: number) => Drawn | null
  __ovsCaptionSheet?: (text: string, look: Look, width: number, height: number, scale: number, words: string[], part: Drawn, from: number, to: number) => void
}
const w = window as unknown as Page
const bodyOf = (width: number, height: number) => `margin: 0; background: transparent; position: relative; overflow: hidden; width: ${width}px; height: ${height}px`

/** One caption in the frame; with `words`, as it is while word `at` is said. Without a look: as the preview shows it, which
 *  the render's tests hold beside its own. */
w.__ovsCaption = (text, look, width, height, scale, words, at = -1) => {
  const doc = document
  doc.body.style.cssText = bodyOf(width, height)
  const root = (doc.body.firstElementChild as HTMLElement | null) ?? doc.body.appendChild(doc.createElement('div'))
  while (root.nextSibling) root.nextSibling.remove()
  if (!look) {
    drawPlain(root, text, { width, height })
    return null
  }
  drawCaption(root, text, look, { width, height }, words && { words, at })
  const covers = captionBounds(root, look, { width, height }, scale)
  return covers && { ...covers, box: captionBox(root, look, { width, height }) }
}

/**
 * The states `from` to `to` (exclusive; -1 is before the first word) of one caption, each the `part` of the frame it covers
 * (output pixels, what `__ovsCaption` answered), one under the other from the top left corner of the page.
 */
w.__ovsCaptionSheet = (text, look, width, height, scale, words, part, from, to) => {
  const doc = document
  const px = (v: number) => `${v / scale}px`
  doc.body.style.cssText = bodyOf(part.w / scale, (part.h * (to - from)) / scale)
  // The page draws one caption at a time in its first element: that one stays, empty.
  doc.body.replaceChildren(doc.createElement('div'))
  for (let at = from; at < to; at++) {
    const cell = doc.body.appendChild(doc.createElement('div'))
    cell.style.cssText = `position: absolute; overflow: hidden; left: 0; top: ${px((at - from) * part.h)}; width: ${px(part.w)}; height: ${px(part.h)}`
    const frame = cell.appendChild(doc.createElement('div'))
    frame.style.cssText = `position: absolute; left: ${px(-part.x)}; top: ${px(-part.y)}; width: ${width}px; height: ${height}px`
    drawCaption(frame.appendChild(doc.createElement('div')), text, look, { width, height }, { words, at })
  }
}
