// Cutting a clip out (chroma key, drawn masks) as plain functions, and what the preview passes on for the render's
// parity tests (crates/ovs-render/tests/cut_parity.rs).
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { ItemSchema, type Chroma, type Shape } from '@ovs/project'
import { CHROMA_DEFAULTS, keyNumbers } from '@ovs/project/chroma'
import { shapesAt, type ShapeAt } from '@ovs/project/values'
import { mean } from '../src/cut/sample'
import { changed, fromBox, hasKeyAt, intoBox, newPen, newShape, onFrame, onPicture, resized, toggleLie } from '../src/cut/shapes'
import { maskMarkup } from '../src/preview/shapes'

const KEYS: Array<[string, Chroma]> = [
  ['a new key on green', { color: '#1ec832', ...CHROMA_DEFAULTS }],
  ['green, no soft edge, no spill', { color: '#1ec832', range: 0.35, edge: 0, spill: 0 }],
  ['green, wide and soft, all of the spill', { color: '#18a029', range: 0.5, edge: 0.6, spill: 1 }],
  ['a new key on blue', { color: '#193cd2', ...CHROMA_DEFAULTS }],
  ['blue, all of the spill', { color: '#193cd2', range: 0.3, edge: 0.3, spill: 1 }],
  ['a key neither green nor blue', { color: '#e0ac8c', range: 0.15, edge: 0.1, spill: 1 }],
]
const pen = [{ x: -0.5, y: 0.5, out: { x: 0.1, y: -0.6 } }, { x: 0, y: -0.5, in: { x: -0.3, y: 0 }, out: { x: 0.3, y: 0 } }, { x: 0.5, y: 0.5 }, { x: 0, y: 0.2 }]
const box = { x: 0, y: 0, w: 600, h: 400 }
const SHAPES: Array<[string, Shape[]]> = [
  ['a rectangle off the middle', [{ id: 'a', kind: 'rect', ...box, x: 100.4, y: -50.7 }]],
  ['a turned rectangle', [{ id: 'a', kind: 'rect', ...box, rotation: 30 }]],
  ['an ellipse', [{ id: 'a', kind: 'ellipse', ...box }]],
  ['a pen shape with curves', [{ id: 'a', kind: 'pen', ...box, rotation: -20, points: pen }]],
  ['a soft ellipse', [{ id: 'a', kind: 'ellipse', ...box, feather: 60 }]],
  ['a soft turned rectangle over the edge', [{ id: 'a', kind: 'rect', ...box, x: -500, y: 300, rotation: 45, feather: 25 }]],
  ['one taken away', [{ id: 'a', kind: 'ellipse', ...box, invert: true, feather: 20 }]],
  ['two kept, overlapping, one taken away', [{ id: 'a', kind: 'rect', ...box, x: -200, feather: 40 }, { id: 'c', kind: 'pen', ...box, y: 60, invert: true, points: pen }, { id: 'b', kind: 'ellipse', ...box, x: 200, feather: 40 }]],
]

/** The file holds what is used now. UPDATE_CUT=1 writes it again. */
function holds(name: string, rows: unknown[]) {
  const file = join(process.cwd(), 'conformance/cut', name).replace(/apps[\\/]studio[\\/]/, '')
  const text = `[\n${rows.map((r) => `  ${JSON.stringify(r)}`).join(',\n')}\n]\n`
  if (process.env.UPDATE_CUT) {
    mkdirSync(dirname(file), { recursive: true })
    writeFileSync(file, text)
  }
  expect(readFileSync(file, 'utf8').replace(/\r\n/g, '\n')).toBe(text)
}

describe('what the parity tests are given', () => {
  it("is the key's numbers as the shader takes them", () => holds('keys.json', KEYS.map(([name, chroma]) => ({ name, chroma, numbers: keyNumbers(chroma) }))))
  it("is the mask's markup", () => holds('shapes.json', SHAPES.map(([name, shapes]) => ({ name, w: 1280, h: 1280, shapes, markup: maskMarkup('m', shapesAt(shapes, 0), 1280, 1280) }))))
})

const near = (a: { x: number; y: number }, b: { x: number; y: number }) => {
  expect(a.x).toBeCloseTo(b.x, 6)
  expect(a.y).toBeCloseTo(b.y, 6)
}
const place = { x: 40, y: -30, scale: 1.5, scaleX: 2, scaleY: 0.5, rotation: 25, anchorX: 100, anchorY: -60 }
const at = (o: Partial<ShapeAt> = {}): ShapeAt => ({ id: 'a', kind: 'rect', rotation: 0, feather: 0, invert: false, ...box, ...o })

describe('a shape on the frame', () => {
  it("goes where the item's transform puts it, and back", () => {
    near(onPicture(place, onFrame(place, { x: 12, y: 34 }))!, { x: 12, y: 34 })
    // The anchor stays where it is but for the move.
    near(onFrame(place, { x: 100, y: -60 }), { x: 140, y: -90 })
    expect(onPicture({ ...place, scale: 0 }, { x: 0, y: 0 })).toBeNull()
  })
  it('is taken by a corner with the one across from it staying', () => {
    const s = at({ rotation: 30, x: 20, y: 10 })
    const across = fromBox(s, { x: -300, y: -200 })
    const n = { ...s, ...resized(s, 'se', fromBox(s, { x: 400, y: 100 })) }
    expect([n.w, n.h].map(Math.round)).toEqual([700, 300])
    near(fromBox(n, { x: -n.w / 2, y: -n.h / 2 }), across)
    const even = { ...s, ...resized(s, 'nw', fromBox(s, { x: -600, y: -200 }), true) }
    expect(even.w / even.h).toBeCloseTo(1.5)
    near(fromBox(even, { x: even.w / 2, y: even.h / 2 }), fromBox(s, { x: 300, y: 200 }))
  })
  it('never gets thinner than can be taken hold of', () => {
    expect(resized(at(), 'se', { x: -900, y: -900 })).toMatchObject({ w: 4, h: 4 })
  })
  it('its own box and back', () => near(intoBox(at({ rotation: 70, x: 5 }), fromBox(at({ rotation: 70, x: 5 }), { x: 3, y: 4 })), { x: 3, y: 4 }))
})

describe('a new shape', () => {
  const clip = (shapes: Shape[]) => ({ id: 'c', type: 'clip', start: 0, version: 1, asset: 'a', in: 0, out: 10, transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }, volumeDb: 0, shapes })
  it('is one the project takes, whichever way it was dragged', () => {
    const s = newShape('ellipse', { x: 50, y: 80 }, { x: -50, y: 20 })
    expect(s).toMatchObject({ x: 0, y: 50, w: 100, h: 60 })
    expect(ItemSchema.safeParse(clip([s])).success).toBe(true)
  })
  it('of the pen has its box around its points, and its handles in shares of it', () => {
    const s = newPen([{ x: 0, y: 0, out: { x: 50, y: 0 }, in: { x: -50, y: 0 } }, { x: 200, y: 0 }, { x: 200, y: 100 }])
    expect(s).toMatchObject({ x: 100, y: 50, w: 200, h: 100 })
    expect(s.points![0]).toEqual({ x: -0.5, y: -0.5, out: { x: 0.25, y: 0 }, in: { x: -0.25, y: 0 } })
    expect(ItemSchema.safeParse(clip([s])).success).toBe(true)
  })
})

describe('keys on a shape', () => {
  const s: Shape = { id: 'a', kind: 'rect', ...box }
  it('go on its place, size and turn together, and off again', () => {
    const k = toggleLie(s, 7)
    expect(hasKeyAt(k, 7)).toBe(true)
    expect(k.w).toEqual({ keys: [{ f: 7, v: 600 }] })
    expect(k.feather).toBeUndefined()
    expect(toggleLie(k, 7)).toMatchObject({ ...box, rotation: 0 })
  })
  it('a change on the picture at another time keeps all of its keyed place, size and turn there', () => {
    const k = changed(toggleLie(s, 0), 20, { x: 33.333 })
    expect(k.x).toEqual({ keys: [{ f: 0, v: 0 }, { f: 20, v: 33.33 }] })
    // Its size too: a later resize must not reach back through this moment.
    expect(k.w).toEqual({ keys: [{ f: 0, v: 600 }, { f: 20, v: 600 }] })
    expect(changed(k, 40, { w: 900 }).x).toEqual({ keys: [{ f: 0, v: 0 }, { f: 20, v: 33.33 }, { f: 40, v: 33.33 }] })
    expect(changed(k, 30, {})).toEqual(k)
    // What has no keys gets none.
    expect(changed({ ...s, x: { keys: [{ f: 0, v: 0 }] } }, 20, { x: 5 }).w).toBe(600)
    expect(changed(s, 20, { w: -5 }).w).toBe(0)
  })
})

it('a picked colour is the mean of what is there', () => {
  expect(mean([0, 200, 0, 255, 10, 100, 20, 255, 255, 255, 255, 0])).toBe('#05960a')
  expect(mean([1, 2, 3, 0])).toBeNull()
})
