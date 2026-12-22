// The preview's adjustment clips: the filter they put on what is beneath them, its text for the render's parity test
// (crates/ovs-render/tests/adjust_parity.rs), and their moves on the layers beneath.
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { describe, expect, it } from 'vitest'
import type { CurvePoint, GradeValues } from '@ovs/project/grade'
import { lutPixels } from '@ovs/scene/grade-gl'
import { NEUTRAL, type FrameValues } from '@ovs/project/values'
import { adjustFilter, filterMarkup, withAdjustments } from '../src/preview/adjust'
import { cutGroups } from '../src/preview/CutStage'
import type { PlayerLayer } from '../src/preview/player'

const v = (o: Partial<FrameValues> = {}): FrameValues => ({ ...NEUTRAL, ...o })
const graded = (g: Partial<GradeValues>): Partial<FrameValues> => ({ grade: { lift: [0, 0, 0], gamma: [0, 0, 0], gain: [0, 0, 0], lutStrength: 0, ...g } })
const SIXTEEN = Array.from({ length: 16 }, (_, i): CurvePoint => [i / 15, (i / 15) ** (1 + (i % 3) * 0.1)])
const LUT = (() => {
  const points: number[] = []
  const at = [...Array(17).keys()].map((n) => n / 16)
  for (const b of at) for (const g of at) for (const r of at) points.push((0.7 * r + 0.3 * b) ** 0.8, 0.9 * g * g + 0.1 * (1 - r), 0.15 + 0.6 * b + 0.2 * r * g)
  return lutPixels(17, Uint16Array.from(points, (n) => Math.round(n * 65535)))
})()
/** The value sets of crates/ovs-render/tests/color_parity.rs, by the same names, and its LUT. */
const SETS: Array<[string, Partial<FrameValues>]> = [
  ['identity', {}],
  ['exposure -3', { exposure: -3 }], ['exposure +3', { exposure: 3 }],
  ['contrast -1', { contrast: -1 }], ['contrast +1', { contrast: 1 }],
  ['saturation -1', { saturation: -1 }], ['saturation +1', { saturation: 1 }],
  ['temperature -1', { temperature: -1 }], ['temperature +1', { temperature: 1 }],
  ['vibrance -1', { vibrance: -1 }], ['vibrance +1', { vibrance: 1 }],
  ['exposure +1, contrast -0.5', { exposure: 1, contrast: -0.5 }],
  ['temperature +0.6, saturation -0.4, vibrance 0.5', { temperature: 0.6, saturation: -0.4, vibrance: 0.5 }],
  ['red wash 0.4', { washes: [{ color: '#ff0000', amount: 0.4 }] }],
  ['lift', graded({ lift: [0.5, -0.5, 1] })], ['gamma', graded({ gamma: [0.6, -0.6, -1] })], ['gain', graded({ gain: [0.4, -0.4, 1] })],
  ['three wheels', graded({ lift: [0.1, 0, -0.1], gamma: [-0.15, 0.05, 0.2], gain: [0.2, 0, -0.1] })],
  ['curves', graded({ curve: [[0, 0], [0.25, 0.12], [0.75, 0.9], [1, 1]], curveR: [[0, 0.2], [1, 0.8]], curveG: [[0.1, 0], [0.4, 0.7], [0.6, 0.7], [0.9, 1]] })],
  ['a curve of 16 points under wheels', graded({ lift: [0.05, 0.1, -0.05], gamma: [0.1, 0.1, -0.1], gain: [0.1, -0.1, 0.05], curve: SIXTEEN, curveB: SIXTEEN })],
  ['LUT', graded({ lut: 'l', lutStrength: 1 })], ['LUT at 0.35', graded({ lut: 'l', lutStrength: 0.35 })],
  ['everything', { exposure: 0.3, contrast: 0.2, saturation: 0.15, temperature: -0.2, vibrance: 0.2, washes: [{ color: '#ffcc00', amount: 0.15 }], ...graded({ lift: [0.02, 0, 0.06], gamma: [0.05, 0, -0.05], gain: [0.1, 0, -0.05], curve: [[0, 0.03], [0.5, 0.52], [1, 0.97]], lut: 'l', lutStrength: 0.7 }) }],
  ['one colour: red to grey', { saturation: -1, pick: { color: '#c81e1e', range: 0.2, edge: 0.1, invert: false } }],
  ['one colour: all but blue', { saturation: -1, exposure: -1.5, pick: { color: '#2850c8', range: 0.3, edge: 0.3, invert: true } }],
  ['one colour: a dull green to blue', { ...graded({ gain: [-0.3, -0.25, 0.5] }), pick: { color: '#26382a', range: 0.2, edge: 0.1, invert: false } }],
  ['one colour: greys, a wide edge', { temperature: 1, pick: { color: '#808080', range: 0.1, edge: 0.5, invert: false } }],
  ['one colour: no edge, under a wash', { exposure: 0.5, contrast: 0.3, vibrance: 0.4, washes: [{ color: '#ffcc00', amount: 0.15 }], ...graded({ gain: [0.4, 0, -0.4] }), pick: { color: '#30b040', range: 0.35, edge: 0, invert: false } }],
]
const FILE = join(process.cwd(), 'conformance/adjust/filters.json').replace(/apps[\\/]studio[\\/]/, '')

const layer = (type: string, o: Record<string, unknown> = {}): PlayerLayer => ({ type, itemId: type, z: 0, values: v(), bounds: { x: 0.25, y: 0.5, w: 0.5, h: 0.2 }, ...o }) as unknown as PlayerLayer

describe('an adjustment clip in the preview', () => {
  it('puts no filter on for values that change nothing', () => {
    expect(adjustFilter(v())).toEqual([])
    expect(adjustFilter(v({ washes: [{ color: '#ff0000', amount: 0 }], scale: 1.2 }))).toEqual([])
    expect(adjustFilter(v({ pick: { color: '#ff0000', range: 0.2, edge: 0.1, invert: false } }))).toEqual([])
  })
  // UPDATE_ADJUST=1 writes the file again.
  it('gives the parity test the filters it uses now', () => {
    const text = `[\n${SETS.map(([name, o]) => `  ${JSON.stringify({ name, filter: filterMarkup(adjustFilter(v(o), LUT)) })}`).join(',\n')}\n]\n`
    if (process.env.UPDATE_ADJUST) {
      mkdirSync(dirname(FILE), { recursive: true })
      writeFileSync(FILE, text)
    }
    expect(readFileSync(FILE, 'utf8').replace(/\r\n/g, '\n')).toBe(text)
  })
  it('moves everything beneath it about the middle of the frame, and nothing above', () => {
    const beneath = layer('video', { values: v({ x: 100, y: -20, scale: 0.5 }) })
    const blur = layer('blur', { strength: 10 })
    const [a, b, , d] = withAdjustments([beneath, blur, layer('adjustment', { values: v({ x: 30, y: 0, scale: 2 }) }), layer('caption')], 1000, 500)
    expect(a!.values).toMatchObject({ x: 230, y: -40, scale: 1 })
    expect((b as { strength: number }).strength).toBe(20)
    expect(b!.bounds).toEqual({ x: 0.5 - 0.5 + 0.03, y: 0.5, w: 1, h: 0.4 })
    expect(d!.values).toEqual(v())
  })
  it('moves the two sides of a transition as one picture', () => {
    const cut = (side: string) => ({ id: 'a', start: 0, end: 10, side, kind: 'push' })
    const [from, to] = [layer('video', { cut: cut('from'), values: v({ x: 100 }) }), layer('image', { cut: cut('to') })]
    const moving = (x: number, scale: number) => layer('adjustment', { values: v({ x, scale }) })
    const out = withAdjustments([from, to, moving(100, 0.5), moving(0, 2)], 1000, 500)
    expect(out[0]!.values).toEqual(from.values)
    expect(out.slice(0, 2).map((l) => l.cut!.moved)).toEqual([{ x: 0.2, y: 0, scale: 1 }, { x: 0.2, y: 0, scale: 1 }])
    expect(cutGroups(out, 5).groups).toMatchObject([{ moved: { x: 0.2, y: 0, scale: 1 } }])
  })
  it('leaves the list as it is when no adjustment moves', () => {
    const list = [layer('video'), layer('adjustment', { values: v({ exposure: 1 }) })]
    expect(withAdjustments(list, 100, 100)).toBe(list)
  })
})
