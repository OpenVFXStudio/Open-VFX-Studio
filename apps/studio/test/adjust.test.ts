// The preview's adjustment clips: the filter they put on what is beneath them, its text for the render's parity test
// (crates/ovs-render/tests/adjust_parity.rs), and their moves on the layers beneath.
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { NEUTRAL, type FrameValues } from '@ovs/project/values'
import { adjustFilter, filterMarkup, withAdjustments } from '../src/preview/adjust'
import type { PlayerLayer } from '../src/preview/player'

const v = (o: Partial<FrameValues> = {}): FrameValues => ({ ...NEUTRAL, ...o })
/** The value sets of crates/ovs-render/tests/color_parity.rs, by the same names. */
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
]
const FILE = join(process.cwd(), 'conformance/adjust/filters.json').replace(/apps[\\/]studio[\\/]/, '')

const layer = (type: string, o: Record<string, unknown> = {}): PlayerLayer => ({ type, itemId: type, z: 0, values: v(), bounds: { x: 0.25, y: 0.5, w: 0.5, h: 0.2 }, ...o }) as unknown as PlayerLayer

describe('an adjustment clip in the preview', () => {
  it('puts no filter on for values that change nothing', () => {
    expect(adjustFilter(v())).toEqual([])
    expect(adjustFilter(v({ washes: [{ color: '#ff0000', amount: 0 }], scale: 1.2 }))).toEqual([])
  })
  // UPDATE_ADJUST=1 writes the file again.
  it('gives the parity test the filters it uses now', () => {
    const text = `[\n${SETS.map(([name, o]) => `  ${JSON.stringify({ name, filter: filterMarkup(adjustFilter(v(o))) })}`).join(',\n')}\n]\n`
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
  it('leaves the list as it is when no adjustment moves', () => {
    const list = [layer('video'), layer('adjustment', { values: v({ exposure: 1 }) })]
    expect(withAdjustments(list, 100, 100)).toBe(list)
  })
})
