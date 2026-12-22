// The wheels, curves and LUT in the preview (pro editor, stage 4): what GradedMedia hands the shader. WebGL is mocked.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, render, waitFor } from '@testing-library/react'
import { gradeAt, gradeTable, type GradeFields } from '@ovs/project/grade'
import { NEUTRAL, type FrameValues } from '@ovs/project/values'
import { LUT_SIZE_MAX, lutPixels } from '@ovs/scene/grade-gl'
import { endDraft, showBefore, showDraft } from '../src/colour/live'
import { forgetLuts } from '../src/colour/lut'
import { GradedMedia, gradeKey, gradeUniforms } from '../src/preview/GradedMedia'
import { gradeOf, lutOf } from '../../../packages/scene/src/effect-host'

type Call = [string, ...unknown[]]
const calls: Call[] = []
const gl = new Proxy({} as Record<string | symbol, unknown>, {
  get(_t, k) {
    if (typeof k !== 'string') return undefined
    if (/^[A-Z_0-9]+$/.test(k)) return k === 'TEXTURE0' ? 100 : 0x1000
    return (...args: unknown[]) => {
      calls.push([k, ...args])
      if (k === 'getUniformLocation') return args[1]
      if (k === 'getShaderParameter' || k === 'getProgramParameter') return true
      if (k.startsWith('create')) return {}
      return k === 'getAttribLocation' ? 0 : k === 'getExtension' ? null : undefined
    }
  },
})
const last = (name: string) => calls.filter(([k, at]) => /^uniform\d/.test(k) && at === name).at(-1)?.[2]
const values = (color: GradeFields, over: Partial<FrameValues> = {}): FrameValues => ({ ...NEUTRAL, ...over, grade: gradeAt(color, 0) })
const media = <video src="/x.mp4" />

/** A LUT of 2 points a side as the core sends it: colours turned over. */
const POINTS = Uint16Array.from({ length: 24 }, (_, i) => ((i >> (3 * 0)) % 2 ? 65535 : 258))
let answer: () => Response

beforeEach(() => {
  calls.length = 0
  forgetLuts()
  answer = () => new Response(JSON.stringify({ path: 'luts/a.cube', size: 2, values: [...POINTS] }), { status: 200 })
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation((() => gl) as never)
  vi.spyOn(HTMLMediaElement.prototype, 'readyState', 'get').mockReturnValue(4)
  vi.spyOn(HTMLVideoElement.prototype, 'videoWidth', 'get').mockReturnValue(640)
  vi.spyOn(HTMLVideoElement.prototype, 'videoHeight', 'get').mockReturnValue(360)
  vi.stubGlobal('fetch', async () => answer())
})
afterEach(() => {
  act(() => {
    showBefore(null)
    endDraft()
  })
  cleanup()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('the grade in the preview', () => {
  it('wheels and curves go to the shader as their table', () => {
    const color: GradeFields = { liftR: 0.2, curve: [[0, 0], [0.5, 0.7], [1, 1]] }
    render(<GradedMedia values={values(color)}>{media}</GradedMedia>)
    expect(last('uTableOn')).toBe(1)
    const up = calls.find(([k, , , , w, h]) => k === 'texImage2D' && w === 256 && h === 1)!
    const px = up.at(-1) as Uint8Array
    const t = gradeTable(gradeAt(color, 0)!)
    expect([px[4 * 60], px[4 * 60 + 1], px[4 * 60 + 2]]).toEqual([t[60], t[256 + 60], t[512 + 60]])
    expect(last('uLutSize')).toBe(0)
  })

  it('a grade that changes nothing uses no table', () => {
    render(<GradedMedia values={values({ liftR: 0 })}>{media}</GradedMedia>)
    expect(last('uTableOn')).toBe(0)
  })

  it('the same grade gives the same key and table, another one does not', () => {
    const a = gradeUniforms(values({ gainB: 0.1 }))
    const b = gradeUniforms(values({ gainB: 0.1 }))
    expect(a.uTable).toBe(b.uTable)
    expect(gradeKey(a)).toBe(gradeKey(b))
    expect(gradeKey(gradeUniforms(values({ gainB: 0.2 })))).not.toBe(gradeKey(a))
  })

  it('a LUT is read once, then drawn with its strength', async () => {
    render(<GradedMedia values={values({ lut: 'luts/a.cube', lutStrength: 0.4 })}>{media}</GradedMedia>)
    expect(last('uLutSize')).toBe(0)
    await waitFor(() => expect(last('uLutSize')).toBe(2))
    expect(last('uLutStrength')).toBe(0.4)
    const { width, height, data } = lutPixels(2, POINTS)
    const up = calls.find(([k, , , , w, h]) => k === 'texImage2D' && w === width && h === height)!
    expect(up.at(-1)).toEqual(data)
  })

  it('a LUT that cannot be read leaves the picture without it', async () => {
    answer = () => new Response(JSON.stringify({ error: { code: 'Invalid', message: 'no' } }), { status: 400 })
    render(<GradedMedia values={values({ lut: 'luts/a.cube' }, { exposure: 0.5 })}>{media}</GradedMedia>)
    await act(async () => void (await new Promise((r) => setTimeout(r, 5))))
    expect(last('uLutSize')).toBe(0)
    expect(last('uExposure')).toBe(0.5)
  })

  it('before/after leaves the colour block out of that clip alone', () => {
    const { rerender } = render(<GradedMedia id="a" values={values({ gainR: 0.5 }, { exposure: 1 })}>{media}</GradedMedia>)
    expect(last('uTableOn')).toBe(1)
    act(() => showBefore('b'))
    rerender(<GradedMedia id="a" values={values({ gainR: 0.5 }, { exposure: 1 })}>{media}</GradedMedia>)
    expect(last('uExposure')).toBe(1)
    act(() => showBefore('a'))
    expect([last('uTableOn'), last('uExposure')]).toEqual([0, 0])
  })

  it('a control being dragged shows at once, over the clip’s own values, and goes with the drag', () => {
    render(<GradedMedia id="a" values={values({ gainR: 0.5 })}>{media}</GradedMedia>)
    const table = () => {
      const px = calls.filter(([k, , , , w, h]) => k === 'texImage2D' && w === 256 && h === 1).at(-1)!.at(-1) as Uint8Array
      return Array.from({ length: 256 }, (_, i) => px[4 * i]! + 1000 * px[4 * i + 2]!)
    }
    const of = (c: GradeFields) => {
      const t = gradeTable(gradeAt(c, 0)!)
      return Array.from({ length: 256 }, (_, i) => t[i]! + 1000 * t[512 + i]!)
    }
    act(() => showDraft('b', { liftB: 0.4 }))
    expect(table()).toEqual(of({ gainR: 0.5 }))
    act(() => showDraft('a', { liftB: 0.4 }))
    expect(table()).toEqual(of({ gainR: 0.5, liftB: 0.4 }))
    act(() => showDraft('a', { curve: [[0, 0.2], [1, 1]] }))
    expect(table()).toEqual(of({ gainR: 0.5, curve: [[0, 0.2], [1, 1]] }))
    act(() => endDraft())
    expect(table()).toEqual(of({ gainR: 0.5 }))
  })

  it('the effect host takes these uniforms, and refuses broken ones', () => {
    const u = gradeUniforms(values({ gainR: 0.5, lut: 'luts/a.cube' }))
    expect(gradeOf({ ...u })).toEqual(u)
    expect(gradeOf({ ...u, uTable: new Uint8Array(5) })).toBeNull()
    expect(gradeOf({ ...u, uLutStrength: undefined })).toBeNull()
    const l = { name: 'luts/a.cube', ...lutPixels(2, POINTS) }
    expect(lutOf({ ...l })).toEqual(l)
    expect(lutOf({ ...l, width: 8 })).toBeNull()
    expect(lutOf({ ...l, size: LUT_SIZE_MAX + 1 })).toBeNull()
  })
})
