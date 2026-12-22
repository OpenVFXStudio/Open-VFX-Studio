// Entry for dist/caption-runtime.js, the script of the render's caption page (crates/ovs-render/src/captions.rs): it
// draws one caption after another in one page, each at the project's size, and says what part of the output it covers.
import { captionBounds, drawCaption, type Look } from './caption'

const w = window as unknown as { __ovsCaption?: (text: string, look: Look, width: number, height: number, scale: number) => ReturnType<typeof captionBounds> }
w.__ovsCaption = (text, look, width, height, scale) => {
  const doc = document
  doc.body.style.cssText = `margin: 0; background: transparent; position: relative; overflow: hidden; width: ${width}px; height: ${height}px`
  const root = (doc.body.firstElementChild as HTMLElement | null) ?? doc.body.appendChild(doc.createElement('div'))
  drawCaption(root, text, look, { width, height })
  return captionBounds(root, look, { width, height }, scale)
}
