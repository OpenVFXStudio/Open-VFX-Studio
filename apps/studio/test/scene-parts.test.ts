// What a scene's page answers when the preview asks where it has something (crates/ovs-core/src/routes/scene_parts.js).
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

const source = readFileSync(resolve(__dirname, '../../../crates/ovs-core/src/routes/scene_parts.js'), 'utf8')
const ovsParts = new Function(`${source}; return ovsParts`)() as (doc: Document, W: number, H: number) => { x: number; y: number; w: number; h: number }[]

// jsdom lays nothing out: an element is where its data-at says, its text a little inside.
const box = (at: string | undefined, by = 0) => {
  const [x = 0, y = 0, w = 0, h = 0] = (at ?? '').split(' ').map(Number)
  return { left: x + by, top: y + by, right: x + w - by, bottom: y + h - by } as DOMRect
}
const rangeRects = Range.prototype.getClientRects
beforeEach(() => {
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) { return box((this as HTMLElement).dataset?.at ?? this.getAttribute('data-at') ?? '') })
  Range.prototype.getClientRects = function () { return [box((this.startContainer.parentElement as HTMLElement).dataset.at, 5)] as unknown as DOMRectList }
})
afterEach(() => {
  vi.restoreAllMocks()
  Range.prototype.getClientRects = rangeRects
  document.body.innerHTML = ''
})

it('its words, boxes and pictures, not the empty boxes around them', () => {
  document.body.innerHTML = `
    <div data-at="0 0 1920 1080">
      <h1 data-at="100 800 600 100">Hello</h1>
      <p data-at="100 900 600 50" style="background: #fff">There</p>
      <div data-at="0 0 50 50" style="background: rgba(0, 0, 0, 0)"></div>
      <img data-at="1800 1000 300 300">
      <svg data-at="0 0 1920 1080"><defs><rect data-at="0 0 9 9"/></defs><circle data-at="10 10 20 20"/></svg>
    </div>`
  expect(ovsParts(document, 1920, 1080)).toEqual([
    { x: 105, y: 805, w: 590, h: 90 },
    { x: 100, y: 900, w: 600, h: 50 },
    { x: 1800, y: 1000, w: 120, h: 80 },
    { x: 10, y: 10, w: 20, h: 20 },
  ])
})
it('nothing on an empty page; one box around very many things', () => {
  expect(ovsParts(document, 1920, 1080)).toEqual([])
  document.body.innerHTML = Array.from({ length: 300 }, (_, i) => `<img data-at="${i} 0 10 10">`).join('')
  expect(ovsParts(document, 1920, 1080)).toEqual([{ x: 0, y: 0, w: 309, h: 10 }])
})
