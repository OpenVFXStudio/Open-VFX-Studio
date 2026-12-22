// The Colour tab (pro editor, stage 4): its arithmetic, its scopes and what its controls send.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import type { ClipItem, Color, Item, Op } from '@ovs/project'
import { ColourCurves } from '../src/colour/Curves'
import { ColourLut } from '../src/colour/LutSection'
import { Scopes } from '../src/colour/Scopes'
import { ColourWheels } from '../src/colour/Wheels'
import { addPoint, clearPatch, gradeCopy, isPlain, movePoint, pasteOps, puckOf, replaceColour, storedCurve, STRAIGHT, valuesOf, wheelPatch } from '../src/colour/edit'
import { GradeBar, useCopiedGrade } from '../src/colour/GradeBar'
import { endDraft, showBefore, useColourLive } from '../src/colour/live'
import { forgetLuts } from '../src/colour/lut'
import { chromaOf, drawScope, SCOPE_H, SCOPE_W, vectorPoint, type Pixels } from '../src/colour/scope'
import { dragKeys } from '../src/graph/onClip'
import { linesNow } from '../src/graph/state'
import { changeOps } from '../src/graph/values'
import { itemKeyTimes } from '../src/timeline/draw'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

if (!('PointerEvent' in globalThis)) {
  class PointerEventShim extends MouseEvent {
    pointerId: number
    constructor(type: string, init: PointerEventInit = {}) {
      super(type, init)
      this.pointerId = init.pointerId ?? 0
    }
  }
  ;(globalThis as { PointerEvent?: unknown }).PointerEvent = PointerEventShim
}

const ColourTop = () => (
  <>
    <Scopes />
    <GradeBar />
  </>
)
const ColourMore = () => (
  <>
    <ColourWheels />
    <ColourCurves />
    <ColourLut />
  </>
)

let applied: Op[][] = []
const { applyLocal: realApply, holdLocal: realHold } = useStudio.getState()
/** Each step of a held key as it is asked for (held-keys.test.tsx has them as the one edit they become). */
const hold = (_: string, make: (all: unknown, going: boolean) => Op[]) => void applied.push(make(useStudio.getState().sequences, false))
/** What the core answers, by the start of the path. */
let answers: Record<string, unknown> = {}
let asked: { path: string; body: unknown }[] = []

beforeEach(() => {
  applied = []
  asked = []
  answers = { '/api/luts/points': { path: 'luts/a.cube', size: 2, values: Array(24).fill(0) }, '/api/luts': { luts: [] } }
  forgetLuts()
  const fx = buildFixture()
  useStudio.setState({
    project: fx.project,
    sequences: fx.sequences,
    currentSequence: fx.seqId,
    playhead: 150,
    selection: ['clipB'],
    lang: 'en',
    agentWork: { editing: [], stopped: null },
    applyLocal: async (ops: Op[]) => {
      applied.push(ops)
    },
    holdLocal: hold as never,
  })
  vi.stubGlobal('fetch', async (path: string, init?: { body?: string }) => {
    asked.push({ path, body: init?.body ? JSON.parse(init.body) : undefined })
    const key = Object.keys(answers).find((k) => path.startsWith(k))
    return key ? new Response(JSON.stringify(answers[key]), { status: 200 }) : new Response('{}', { status: 404 })
  })
})
afterEach(() => {
  cleanup()
  act(() => {
    endDraft()
    showBefore(null)
    useCopiedGrade.setState({ color: null })
  })
  useStudio.setState({ applyLocal: realApply, holdLocal: realHold })
  vi.unstubAllGlobals()
  delete (globalThis as { ovsDesktop?: unknown }).ovsDesktop
})

const seqNow = () => useStudio.getState().sequences.get(useStudio.getState().currentSequence!)!
function patchItem(id: string, patch: Record<string, unknown>) {
  const seq = seqNow()
  const tracks = seq.tracks.map((t) => ({ ...t, items: t.items.map((i) => (i.id === id ? ({ ...i, ...patch } as Item) : i)) }))
  act(() => useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks }]]) }))
}
const lastColor = () => (applied.at(-1)?.[0] as { patch: { color: Color } } | undefined)?.patch.color

describe('a wheel', () => {
  it('the puck and its three numbers are two ways to say the same', () => {
    for (const v of [[0.1, -0.2, 0.05], [0, 0, 0], [-0.3, 0.05, 0.1]] satisfies [number, number, number][]) {
      const p = puckOf(v)
      valuesOf(p.x, p.y, p.level).forEach((n, i) => expect(n).toBeCloseTo(v[i]!, 2))
    }
  })
  it('toward red raises red and lowers the others alike, and the level stays', () => {
    const a = (103 * Math.PI) / 180
    const [r, g, b] = valuesOf(Math.cos(a), Math.sin(a), 0.1)
    expect(r).toBeCloseTo(0.6)
    expect(g).toBeCloseTo(-0.15)
    expect(b).toBeCloseTo(-0.15)
    expect(puckOf([r, g, b]).level).toBeCloseTo(0.1)
  })
  it('never goes past the rim or a value past its end', () => {
    expect(Math.hypot(puckOf(valuesOf(3, 0, 0)).x, puckOf(valuesOf(3, 0, 0)).y)).toBeCloseTo(1, 2)
    for (const n of valuesOf(1, 1, 0.9)) expect(Math.abs(n)).toBeLessThanOrEqual(1)
  })
  it('a change is a key on a keyed value, a plain number else, and nothing for a zero', () => {
    const c: Color = { liftR: { keys: [{ f: 0, v: 0.1 }] }, liftG: 0.2 }
    expect(wheelPatch(c, { liftR: 0.3, liftG: 0, liftB: 0.1 }, 5)).toEqual({ liftR: { keys: [{ f: 0, v: 0.1 }, { f: 5, v: 0.3 }] }, liftG: null, liftB: 0.1 })
    expect(wheelPatch(c, { liftG: 0.2, liftB: 0 }, 5)).toEqual({})
  })
})

describe('a curve', () => {
  it('points stay in order, inside, and never on one another', () => {
    const p = addPoint(STRAIGHT, 0.5, 0.7)!
    expect(p).toEqual({ points: [[0, 0], [0.5, 0.7], [1, 1]], at: 1 })
    expect(addPoint(p.points, 0.505, 0.2)).toBeNull()
    expect(movePoint(p.points, 1, 2, -1)[1]).toEqual([0.99, 0])
    expect(movePoint(p.points, 0, 0.8, 0.1)[0]).toEqual([0.49, 0.1])
  })
  it('a straight one is no curve', () => {
    expect(storedCurve([[0, 0], [1, 1]])).toBeNull()
    expect(storedCurve([[0, 0.1], [1, 1]])).toEqual([[0, 0.1], [1, 1]])
  })
})

describe('a whole grade', () => {
  const c: Color = { exposure: { keys: [{ f: 0, v: 0 }, { f: 10, v: 1 }] }, contrast: 0, gainR: 0.2, curve: [[0, 0], [0.4, 0.6], [1, 1]], lut: 'luts/a.cube', lutStrength: 0.5 }
  it('is copied as it is at the playhead, without its keys', () => {
    expect(gradeCopy(c, 5)).toEqual({ exposure: 0.5, gainR: 0.2, curve: c.curve, lut: 'luts/a.cube', lutStrength: 0.5 })
  })
  it('takes the place of all of another', () => {
    expect(replaceColour({ saturation: 0.3, gainR: 0.1 }, { gainR: 0.2 })).toEqual({ gainR: 0.2, saturation: null })
    expect(clearPatch(c, ['gainR', 'gainG', 'lut'])).toEqual({ gainR: null, lut: null })
    expect([isPlain(undefined), isPlain({ exposure: 0 }), isPlain(c), isPlain({ lutStrength: 0.5 })]).toEqual([true, true, false, true])
  })
  it('goes to every selected clip with a picture on a track that is not locked', () => {
    const seq = seqNow()
    const clips = seq.tracks.filter((t) => t.kind === 'video').flatMap((t) => t.items.filter((i): i is ClipItem => i.type === 'clip'))
    const ids = seq.tracks.flatMap((t) => t.items.map((i) => i.id))
    expect(pasteOps(seq, ids, { gainR: 0.2 }, () => true).map((o) => (o as { item: string }).item)).toEqual(clips.map((x) => x.id))
    const locked = { ...seq, tracks: seq.tracks.map((t) => ({ ...t, locked: true as const })) }
    expect(pasteOps(locked, ids, { gainR: 0.2 }, () => true)).toEqual([])
  })
  it('every key it has on the clip can be taken: a drag moves the wheels and the LUT\'s strength with the others', () => {
    const keys = (v: number) => ({ keys: [{ f: 80, v }] })
    const item: ClipItem = { ...(seqNow().tracks.flatMap((t) => t.items).find((i) => i.id === 'clipB') as ClipItem), color: { exposure: keys(1), liftR: keys(0.1), gammaG: keys(0.2), gainB: keys(0.3), lut: 'luts/a.cube', lutStrength: keys(0.5) } }
    const [t] = itemKeyTimes(item)
    useStudio.setState({ lang: 'en' })
    const s = useStudio.getState()
    const found = { seq: seqNow(), item, asset: s.project!.assets[item.asset], locked: false }
    const { plan, times } = dragKeys(found, { item: item.id, t: t! }, { startFrame: 0, framesPerPx: 1, scrollY: 0 }, 0, 10, null)
    expect(times).toEqual([t! + 10])
    expect([...plan.changes.keys()].sort()).toEqual(['color.exposure', 'color.gainB', 'color.gammaG', 'color.liftR', 'color.lutStrength'])
    const [op] = changeOps(found.seq, item, plan.changes) as unknown as [{ patch: { color: Record<string, unknown> } }]
    expect(op.patch.color.gainB).toEqual({ keys: [{ f: 90, v: 0.3 }] })
    const names = linesNow(found).filter((l) => l.id.startsWith('color.g') || l.id === 'color.lutStrength').map((l) => l.label)
    expect(names.slice(-2)).toEqual(['Gain blue', 'LUT: Strength'])
    // Without a LUT its strength is nothing.
    expect(linesNow({ ...found, item: { ...item, color: {} } }).some((l) => l.id === 'color.lutStrength')).toBe(false)
  })
  it('its curves and LUT are no keys on the timeline', () => {
    expect(itemKeyTimes({ ...(seqNow().tracks.flatMap((t) => t.items).find((i) => i.id === 'clipB') as ClipItem), color: { curve: [[0, 0], [1, 0.5]], lut: 'luts/a.cube', gainR: { keys: [{ f: 80, v: 1 }] } } })).toEqual([150])
  })
})

describe('the scopes', () => {
  const flat = (w: number, h: number, of: (x: number, y: number) => number[]): Pixels => {
    const data = new Uint8Array(w * h * 4)
    for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) data.set([...of(x, y), 255], (y * w + x) * 4)
    return { width: w, height: h, data }
  }
  /** The rows lit in column `x`. */
  const rows = (px: Uint8ClampedArray, x: number) => Array.from({ length: SCOPE_H }, (_, y) => y).filter((y) => px[(y * SCOPE_W + x) * 4 + 3]! > 0)
  it('waveform: a ramp from black to white climbs from the bottom left to the top right', () => {
    const px = drawScope('waveform', flat(64, 8, (x) => [x * 4, x * 4, x * 4]))
    expect(rows(px, 0)).toEqual([SCOPE_H - 1])
    expect(rows(px, SCOPE_W - 1)[0]).toBeLessThan(5)
    expect(rows(px, SCOPE_W / 2)[0]).toBeCloseTo(SCOPE_H / 2, -1)
  })
  it('parade: each channel in its third', () => {
    const px = drawScope('parade', flat(9, 9, () => [255, 128, 0]))
    expect([rows(px, 60), rows(px, 190), rows(px, 320)]).toEqual([[0], [Math.round((1 - 128 / 255) * (SCOPE_H - 1))], [SCOPE_H - 1]])
  })
  it('vectorscope: grey in the middle, red up and a little left, blue at the right', () => {
    expect(vectorPoint(90, 90, 90).x).toBeCloseTo(SCOPE_W / 2)
    expect(vectorPoint(90, 90, 90).y).toBeCloseTo(SCOPE_H / 2)
    const c = chromaOf(255, 0, 0)
    expect((Math.atan2(c.v, c.u) * 180) / Math.PI).toBeCloseTo(103, 0)
    expect(vectorPoint(0, 0, 255).x).toBeGreaterThan(SCOPE_W / 2 + 80)
    for (const p of [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0], [0, 255, 255], [255, 0, 255]] as const) {
      const at = vectorPoint(p[0], p[1], p[2])
      expect(at.y).toBeGreaterThanOrEqual(0)
      expect(at.y).toBeLessThan(SCOPE_H - 0.5)
    }
  })
  it('histogram: only the levels the picture has', () => {
    const px = drawScope('histogram', flat(8, 8, () => [128, 128, 128]))
    expect(rows(px, Math.round((128.4 / 256) * SCOPE_W)).length).toBeGreaterThan(SCOPE_H / 2)
    expect(rows(px, 20)).toEqual([])
  })
})

describe('the controls', () => {
  const number = (w: string, ch: string) => screen.getByTestId(`wheel-${w}-${ch}`) as HTMLInputElement
  it('a typed number is one edit of that channel', () => {
    render(<ColourMore />)
    fireEvent.change(number('gain', 'R'), { target: { value: '0.25' } })
    expect(applied).toEqual([])
    fireEvent.keyDown(number('gain', 'R'), { key: 'Enter' })
    fireEvent.blur(number('gain', 'R'))
    expect(applied).toHaveLength(1)
    expect(applied[0]![0]).toMatchObject({ op: 'setItem', item: 'clipB', patch: { color: { gainR: 0.25 } } })
  })

  it('dragging the puck shows at once and is one edit when let go', () => {
    render(<ColourMore />)
    const disc = screen.getByTestId('wheel-lift-disc')
    vi.spyOn(disc, 'getBoundingClientRect').mockReturnValue({ width: 100, height: 100, left: 0, top: 0 } as DOMRect)
    fireEvent.pointerDown(disc, { button: 0, clientX: 50, clientY: 50, pointerId: 1 })
    fireEvent.pointerMove(disc, { clientX: 60, clientY: 50, pointerId: 1 })
    fireEvent.pointerMove(disc, { clientX: 70, clientY: 50, pointerId: 1 })
    expect(applied).toEqual([])
    const [r, g, b] = valuesOf(0.4, 0, 0)
    expect(useColourLive.getState().draft).toEqual({ item: 'clipB', values: { liftR: r, liftG: g, liftB: b } })
    fireEvent.pointerUp(disc, { pointerId: 1 })
    expect(applied).toHaveLength(1)
    expect(lastColor()).toEqual({ liftR: r, liftG: g, liftB: b })
    expect(useColourLive.getState().draft).toBeNull()
  })

  it('Escape lets a drag go without an edit; an agent starting does too', () => {
    render(<ColourMore />)
    const disc = screen.getByTestId('wheel-lift-disc')
    const start = () => {
      fireEvent.pointerDown(disc, { button: 0, clientX: 0, clientY: 0, pointerId: 1 })
      fireEvent.pointerMove(disc, { clientX: 5, clientY: 0, pointerId: 1 })
      expect(useColourLive.getState().draft).not.toBeNull()
    }
    start()
    fireEvent.keyDown(disc, { key: 'Escape' })
    expect(useColourLive.getState().draft).toBeNull()
    fireEvent.pointerUp(disc, { pointerId: 1 })
    start()
    act(() => useStudio.setState({ agentWork: { editing: [{ actor: 'Claude', runId: 'r1', description: 'Cut', sinceSec: 1 }], stopped: null } }))
    expect(useColourLive.getState().draft).toBeNull()
    fireEvent.pointerUp(disc, { pointerId: 1 })
    expect(applied).toEqual([])
  })

  it('the level moves all three channels and keeps the tint', () => {
    patchItem('clipB', { color: { gammaR: 0.2, gammaG: -0.1, gammaB: -0.1 } })
    render(<ColourMore />)
    const level = screen.getByTestId('wheel-gamma-level')
    fireEvent.change(level, { target: { value: '0.1' } })
    fireEvent.pointerUp(level)
    expect(lastColor()).toEqual({ gammaR: 0.3, gammaG: null, gammaB: null })
  })

  it('the diamond keys the whole wheel and takes the keys away again', () => {
    patchItem('clipB', { color: { gainR: 0.2 } })
    render(<ColourMore />)
    fireEvent.click(screen.getByTestId('wheel-gain-key'))
    expect(lastColor()).toEqual({ gainR: { keys: [{ f: 80, v: 0.2 }] }, gainG: { keys: [{ f: 80, v: 0 }] }, gainB: { keys: [{ f: 80, v: 0 }] } })
    patchItem('clipB', { color: lastColor() })
    expect(screen.getByTestId('wheel-gain-key').getAttribute('aria-pressed')).toBe('true')
    fireEvent.click(screen.getByTestId('wheel-gain-key'))
    expect(lastColor()).toEqual({ gainR: 0.2, gainG: null, gainB: null })
  })

  it('a press on the graph makes a point and moves it until let go; Delete takes it away', () => {
    render(<ColourMore />)
    const graph = screen.getByTestId('curve-graph')
    vi.spyOn(graph, 'getBoundingClientRect').mockReturnValue({ width: 200, height: 100, left: 0, top: 0 } as DOMRect)
    fireEvent.pointerDown(graph, { button: 0, clientX: 100, clientY: 50, pointerId: 1 })
    fireEvent.pointerMove(graph, { clientX: 100, clientY: 30, pointerId: 1 })
    expect(useColourLive.getState().draft?.values).toEqual({ curve: [[0, 0], [0.5, 0.7], [1, 1]] })
    fireEvent.pointerUp(graph, { clientX: 100, clientY: 30, pointerId: 1 })
    expect(applied).toHaveLength(1)
    expect(lastColor()).toEqual({ curve: [[0, 0], [0.5, 0.7], [1, 1]] })
    patchItem('clipB', { color: { curve: [[0, 0], [0.5, 0.7], [1, 1]] } })
    fireEvent.keyDown(screen.getByRole('slider', { name: 'Point 2 of 3' }), { key: 'Delete' })
    expect(lastColor()).toEqual({ curve: null })
  })

  it('each channel has its own curve, from the keyboard too', () => {
    render(<ColourMore />)
    fireEvent.click(screen.getByRole('radio', { name: 'Red curve' }))
    fireEvent.click(screen.getByRole('button', { name: 'Add a point' }))
    expect(lastColor()).toEqual({ curveR: [[0, 0], [0.5, 0.5], [1, 1]] })
    fireEvent.keyDown(screen.getByRole('slider', { name: 'Point 1 of 2' }), { key: 'ArrowUp', shiftKey: true })
    expect(lastColor()).toEqual({ curveR: [[0, 0.1], [1, 1]] })
  })

  it('a LUT is chosen from the project’s, with a strength; none takes both away', async () => {
    answers['/api/luts'] = { luts: [{ path: 'luts/a.cube', title: 'A', size: 2 }, { path: 'luts/broken.cube', error: 'no' }] }
    render(<ColourMore />)
    const choice = screen.getByTestId('lut-choice') as HTMLSelectElement
    await waitFor(() => expect([...choice.options].map((o) => o.text)).toEqual(['No LUT', 'a']))
    expect(screen.queryByTestId('prop-lutStrength-field')).toBeNull()
    fireEvent.change(choice, { target: { value: 'luts/a.cube' } })
    expect(lastColor()).toEqual({ lut: 'luts/a.cube' })
    patchItem('clipB', { color: { lut: 'luts/a.cube', lutStrength: 0.4 } })
    expect((screen.getByTestId('prop-lutStrength-field') as HTMLInputElement).value).toBe('40')
    fireEvent.change(choice, { target: { value: '' } })
    expect(lastColor()).toEqual({ lut: null, lutStrength: null })
  })

  it('a file that is not a LUT says so and the clip keeps its colour', async () => {
    ;(globalThis as { ovsDesktop?: unknown }).ovsDesktop = { pick: async () => ['C:/룩/a.cube'] }
    vi.stubGlobal('fetch', async (_p: string, init?: { method?: string }) => (init?.method === 'POST' ? new Response(JSON.stringify({ error: { code: 'Invalid', message: 'no LUT_3D_SIZE line' } }), { status: 400 }) : new Response('{"luts":[]}')))
    render(<ColourMore />)
    fireEvent.click(screen.getByRole('button', { name: 'Add' }))
    expect((await screen.findByRole('alert')).textContent).toMatch(/not added/)
    expect(applied).toEqual([])
  })

  it('copies a grade and puts it on the selected clips; reset takes all of it away', () => {
    patchItem('clipB', { color: { exposure: 0.5, liftB: 0.1 } })
    render(<ColourTop />)
    const press = (name: string) => fireEvent.click(screen.getByRole('button', { name }))
    expect((screen.getByRole('button', { name: 'Paste' }) as HTMLButtonElement).disabled).toBe(true)
    press('Copy')
    press('Paste')
    // Nothing to change on the clip it came from but the same values.
    expect(lastColor()).toEqual({ exposure: 0.5, liftB: 0.1 })
    press('Reset')
    expect(lastColor()).toEqual({ exposure: null, liftB: null })
  })

  it('before/after is the preview’s alone and ends with the selection', () => {
    patchItem('clipB', { color: { exposure: 0.5 } })
    render(<ColourTop />)
    fireEvent.click(screen.getByRole('button', { name: 'Before' }))
    expect(useColourLive.getState().before).toBe('clipB')
    act(() => useStudio.setState({ selection: [] }))
    expect(useColourLive.getState().before).toBeNull()
    expect(applied).toEqual([])
  })

  it('match asks the core for the wheels and applies them', async () => {
    answers['/api/colour/match'] = { color: { liftR: 0.1, liftG: null, gainB: -0.2 } }
    render(<ColourTop />)
    fireEvent.click(screen.getByRole('button', { name: 'Match' }))
    fireEvent.click(screen.getAllByRole('menuitem')[0]!)
    await waitFor(() => expect(applied).toHaveLength(1))
    expect(asked.find((a) => a.path === '/api/colour/match')!.body).toMatchObject({ item: 'clipB', at: 150 })
    expect(lastColor()).toEqual({ liftR: 0.1, gainB: -0.2 })
  })

  it('shows nothing without a clip that has a picture', () => {
    act(() => useStudio.setState({ selection: [] }))
    const { container } = render(<ColourMore />)
    expect(container.textContent).toBe('')
  })
})
