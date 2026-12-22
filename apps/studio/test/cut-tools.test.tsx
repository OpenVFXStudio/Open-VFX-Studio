// Cutting a clip out on the screen: the Chroma key and Masks sections, and the tools on the preview's picture. The
// overlay is 960 x 540 here for a frame of 1920 x 1080: one pixel of the screen is two of the project.
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import type { Item, Op, Shape } from '@ovs/project'
import { CutTools } from '../src/cut/CutTools'
import { KeySection } from '../src/cut/KeySection'
import { ShapesSection } from '../src/cut/ShapesSection'
import * as sample from '../src/cut/sample'
import { useCut } from '../src/cut/state'
import { changeOps, linesOf, partsOf } from '../src/graph/values'
import { t } from '../src/i18n'
import { agentBusy, useStudio } from '../src/store'
import { COMMANDS, onCommandKey } from '../src/timeline/commands'
import { itemKeyTimes } from '../src/timeline/draw'
import { buildFixture } from './fixtures'

// jsdom has no PointerEvent: a mouse event with a pointer id stands in for it.
class PointerShim extends MouseEvent {
  readonly pointerId: number
  constructor(type: string, init: PointerEventInit = {}) {
    super(type, init)
    this.pointerId = init.pointerId ?? 0
  }
}
;(globalThis as { PointerEvent?: unknown }).PointerEvent ??= PointerShim

let applied: Op[][] = []
const realApply = useStudio.getState().applyLocal
const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }

function put(id: string, patch: Record<string, unknown>) {
  const st = useStudio.getState()
  const seq = st.sequences.get(st.currentSequence!)!
  const tracks = seq.tracks.map((t) => ({ ...t, items: t.items.map((i) => (i.id === id ? ({ ...i, ...patch } as Item) : i)) }))
  useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks }]]) })
}
const rect = { x: 0, y: 0, left: 0, top: 0, right: 960, bottom: 540, width: 960, height: 540, toJSON: () => ({}) }
beforeAll(() => void vi.spyOn(Element.prototype, 'getBoundingClientRect').mockReturnValue(rect))
afterAll(() => vi.restoreAllMocks())
beforeEach(() => {
  applied = []
  const fx = buildFixture()
  // clipB: start 100, in 30, so frame 120 is its key time 50. An edit goes in at once, as it does in the app.
  useStudio.setState({
    project: { ...fx.project, width: 1920, height: 1080 }, sequences: fx.sequences, currentSequence: fx.seqId, playhead: 120, selection: ['clipB'], lang: 'en', agentWork: { editing: [], stopped: null },
    applyLocal: async (ops: Op[]) => {
      applied.push(ops)
      const p = (ops[0] as { patch: Record<string, unknown> }).patch
      put('clipB', Object.fromEntries(Object.entries(p).map(([k, v]) => [k, v ?? undefined])))
    },
  })
  useCut.setState({ tool: null, chosen: null, draft: null, inHand: false })
  put('clipB', { transform: T })
})
afterEach(() => {
  cleanup()
  useStudio.setState({ applyLocal: realApply })
})

/** The timeline's own keys, heard as in the app: how often they would have deleted the clip, or undone an edit. */
function withTimeline() {
  let [clips, undos] = [0, 0]
  const del = vi.spyOn(COMMANDS.find((c) => c.id === 'delete')!, 'run').mockImplementation(() => void clips++)
  const undo = vi.spyOn(COMMANDS.find((c) => c.id === 'undo')!, 'run').mockImplementation(() => void undos++)
  window.addEventListener('keydown', onCommandKey)
  undoKeys = () => {
    window.removeEventListener('keydown', onCommandKey)
    del.mockRestore()
    undo.mockRestore()
  }
  return { clips: () => clips, undos: () => undos }
}
let undoKeys = () => {}
afterEach(() => undoKeys())

const patch = () => (applied.at(-1)![0] as unknown as { patch: { chroma?: unknown; shapes?: Shape[] | null } }).patch
/** A place of the frame in project pixels from its middle, as the pointer has it. */
const at = (x: number, y: number) => ({ button: 0, pointerId: 1, clientX: 480 + x / 2, clientY: 270 + y / 2 })
const go = (el: Element, over: Element, from: [number, number], to: [number, number], more: object = {}) => {
  fireEvent.pointerDown(el, at(...from))
  fireEvent.pointerMove(over, { ...at(...to), ...more })
  fireEvent.pointerUp(over, { ...at(...to), ...more })
}
const RECT: Shape = { id: 'a', kind: 'rect', x: 0, y: 0, w: 400, h: 200 }
const PEN: Shape = { id: 'p', kind: 'pen', x: 0, y: 0, w: 200, h: 200, points: [{ x: -0.5, y: -0.5 }, { x: 0.5, y: -0.5 }, { x: 0.5, y: 0.5 }, { x: -0.5, y: 0.5 }] }

describe('the Chroma key section', () => {
  it('starts from a screen colour and changes one number at a time', () => {
    render(<KeySection />)
    fireEvent.click(screen.getByRole('button', { name: 'Green' }))
    expect(patch()).toEqual({ chroma: { color: '#00b140', range: 0.4, edge: 0.2, spill: 0.5 } })
    const range = screen.getAllByLabelText('Range').find((e) => (e as HTMLInputElement).type !== 'range' && e.tagName === 'INPUT')!
    fireEvent.change(range, { target: { value: '55' } })
    fireEvent.blur(range)
    expect(patch()).toEqual({ chroma: { color: '#00b140', range: 0.55, edge: 0.2, spill: 0.5 } })
    fireEvent.click(screen.getByRole('button', { name: 'Remove' }))
    expect(patch()).toEqual({ chroma: null })
  })
  it('takes the colour clicked on the picture, once; a click off it takes none', () => {
    const colour = vi.spyOn(sample, 'sampleAt').mockReturnValue(null)
    render(<><KeySection /><CutTools /></>)
    fireEvent.click(screen.getByRole('button', { name: 'Pick colour' }))
    fireEvent.click(screen.getByTestId('cut-pick'), at(900, 0))
    expect(applied).toHaveLength(0)
    colour.mockReturnValue('#12c43a')
    fireEvent.click(screen.getByTestId('cut-pick'), at(100, 50))
    expect(Object.values(colour.mock.lastCall![2]).map(Math.round)).toEqual([100, 50])
    expect(patch()).toMatchObject({ chroma: { color: '#12c43a' } })
    expect(screen.queryByTestId('cut-pick')).toBeNull()
  })
  it('Escape puts the picker down without an edit', () => {
    render(<><KeySection /><CutTools /></>)
    fireEvent.click(screen.getByRole('button', { name: 'Pick colour' }))
    fireEvent.keyDown(window, { key: 'Escape' })
    expect(screen.queryByTestId('cut-pick')).toBeNull()
    expect(applied).toHaveLength(0)
  })
})

describe('drawing a mask', () => {
  const draw = (kind: string) => {
    render(<><ShapesSection /><CutTools /></>)
    fireEvent.click(screen.getByRole('button', { name: kind }))
    return screen.getByTestId('cut-draw')
  }
  it('a drag is one shape, chosen with its handles on', () => {
    const el = draw('Ellipse')
    go(el, el, [-100, -50], [300, 150])
    expect(applied).toHaveLength(1)
    expect(patch().shapes).toMatchObject([{ kind: 'ellipse', x: 100, y: 50, w: 400, h: 200 }])
    expect(screen.queryByTestId('cut-draw')).toBeNull()
    expect(screen.getByTestId('cut-shape')).toBeTruthy()
    expect(screen.getByRole('button', { name: '1. Ellipse' }).getAttribute('aria-pressed')).toBe('true')
  })
  it('Shift keeps the sides equal, and a click alone puts one of half the frame there', () => {
    let el = draw('Rectangle')
    go(el, el, [0, 0], [300, 100], { shiftKey: true })
    expect(patch().shapes).toMatchObject([{ w: 300, h: 300 }])
    fireEvent.click(screen.getByRole('button', { name: 'Rectangle' }))
    el = screen.getByTestId('cut-draw')
    go(el, el, [10, 20], [10, 20])
    expect(patch().shapes![1]).toMatchObject({ x: 10, y: 20, w: 960, h: 540 })
  })
  it("lies on the clip's own picture, whatever its transform", () => {
    put('clipB', { transform: { ...T, x: 100, scale: 0.5 } })
    const el = draw('Rectangle')
    go(el, el, [100, 0], [200, 50])
    expect(patch().shapes).toMatchObject([{ x: 100, y: 50, w: 200, h: 100 }])
  })
  it('the pen: clicks are corners, a drag a curve, the first point closes it', () => {
    const el = draw('Pen')
    go(el, el, [0, 0], [0, 0])
    go(el, el, [200, 0], [260, 0])
    go(el, el, [200, 200], [200, 200])
    expect(applied).toHaveLength(0)
    fireEvent.pointerDown(el, at(4, 4))
    const s = patch().shapes![0]!
    expect(s).toMatchObject({ kind: 'pen', x: 100, y: 100, w: 200, h: 200 })
    expect(s.points).toEqual([{ x: -0.5, y: -0.5 }, { x: 0.5, y: -0.5, in: { x: -0.3, y: 0 }, out: { x: 0.3, y: 0 } }, { x: 0.5, y: 0.5 }])
  })
  it('the pen: Backspace takes the last point back, Enter closes from three on', () => {
    const el = draw('Pen')
    for (const p of [[0, 0], [200, 0], [500, 500]] as [number, number][]) go(el, el, p, p)
    fireEvent.keyDown(window, { key: 'Backspace' })
    fireEvent.keyDown(window, { key: 'Enter' })
    expect(applied).toHaveLength(0)
    go(el, el, [200, 200], [200, 200])
    fireEvent.keyDown(window, { key: 'Enter' })
    expect(patch().shapes![0]!.points).toHaveLength(3)
  })
  it('Delete and Ctrl+Z take back what is being drawn, never the clip or the last edit', () => {
    const { clips, undos } = withTimeline()
    const el = draw('Pen')
    fireEvent.keyDown(document.body, { key: 'Delete' })
    expect(clips()).toBe(0)
    for (const p of [[0, 0], [200, 0], [200, 200], [0, 200], [0, 100]] as [number, number][]) go(el, el, p, p)
    fireEvent.keyDown(document.body, { key: 'Delete' })
    fireEvent.keyDown(document.body, { key: 'z', ctrlKey: true })
    expect([clips(), undos()]).toEqual([0, 0])
    fireEvent.keyDown(document.body, { key: 'Enter' })
    expect(patch().shapes![0]!.points).toHaveLength(3)
    // Nothing is being drawn now: undo is the project's.
    fireEvent.keyDown(document.body, { key: 'z', ctrlKey: true })
    expect(undos()).toBe(1)
  })
  it('a box half dragged goes with them, too', () => {
    const { clips, undos } = withTimeline()
    const el = draw('Rectangle')
    fireEvent.pointerDown(el, at(0, 0))
    fireEvent.pointerMove(el, at(100, 100))
    fireEvent.keyDown(document.body, { key: 'z', ctrlKey: true })
    fireEvent.pointerUp(el, at(200, 200))
    expect([clips(), undos(), applied.length]).toEqual([0, 0, 0])
  })
  it('a key typed in a field is the field\'s', () => {
    const el = draw('Pen')
    render(<input aria-label="f" />)
    for (const p of [[0, 0], [200, 0], [200, 200]] as [number, number][]) go(el, el, p, p)
    expect(fireEvent.keyDown(screen.getByLabelText('f'), { key: 'Backspace' })).toBe(true)
    fireEvent.keyDown(document.body, { key: 'Enter' })
    expect(patch().shapes![0]!.points).toHaveLength(3)
  })
})

describe('the chosen shape on the picture', () => {
  const show = (shapes: Shape[]) => {
    put('clipB', { shapes })
    render(<><ShapesSection /><CutTools /></>)
    return screen.getByTestId('cut-shape')
  }
  it('is moved as one edit, the picture following before it', () => {
    const el = show([RECT])
    fireEvent.pointerDown(screen.getByTestId('cut-body'), at(0, 0))
    fireEvent.pointerMove(el, at(30, 40))
    expect(useCut.getState().draft?.shapes[0]!.x).toBeCloseTo(30)
    expect(applied).toHaveLength(0)
    fireEvent.pointerUp(el, at(50, 60))
    expect(applied).toHaveLength(1)
    expect(patch().shapes).toEqual([{ ...RECT, x: 50, y: 60 }])
    expect(useCut.getState().draft).toBeNull()
  })
  it('a click without a drag changes nothing', () => {
    const el = show([RECT])
    go(screen.getByTestId('cut-body'), el, [0, 0], [2, 2])
    expect(applied).toHaveLength(0)
  })
  it('a keyed one gets a key at the playhead on what changed', () => {
    const el = show([{ ...RECT, x: { keys: [{ f: 30, v: 0 }] } }])
    go(screen.getByTestId('cut-se'), el, [200, 100], [300, 100])
    expect(patch().shapes).toEqual([{ ...RECT, x: { keys: [{ f: 30, v: 0 }, { f: 50, v: 50 }] }, w: 500 }])
  })
  it('is turned by the knob, in steps of 15 degrees with Shift', () => {
    const el = show([RECT])
    go(screen.getByTestId('cut-turn'), el, [0, -150], [150, -10], { shiftKey: true })
    expect(patch().shapes).toMatchObject([{ rotation: 90 }])
  })
  it('a point is moved, bent and taken away', () => {
    const el = show([PEN])
    go(screen.getByTestId('cut-point-1'), el, [100, -100], [140, -100])
    expect(patch().shapes![0]!.points![1]).toEqual({ x: 0.7, y: -0.5 })
    fireEvent.doubleClick(screen.getByTestId('cut-point-1'))
    expect(patch().shapes![0]!.points![1]).toMatchObject({ in: {}, out: {} })
    expect(screen.getByTestId('cut-arm-in')).toBeTruthy()
    go(screen.getByTestId('cut-arm-out'), el, [140, -60], [140, 0])
    const p = patch().shapes![0]!.points![1]!
    expect(p.out!.y).toBeGreaterThan(0.4)
    expect(p.in).toEqual({ x: 0 - p.out!.x, y: 0 - p.out!.y })
    fireEvent.keyDown(window, { key: 'Delete' })
    expect(patch().shapes![0]!.points).toHaveLength(3)
    // Three are the least: the key is held, not passed on to the clip.
    fireEvent.pointerDown(screen.getByTestId('cut-point-0'), at(-100, -100))
    const n = applied.length
    fireEvent.keyDown(window, { key: 'Delete' })
    expect(applied).toHaveLength(n)
  })
  it('Delete takes the shape that was worked on, and the clip once another place is pressed', () => {
    const { clips } = withTimeline()
    const el = show([RECT, { ...RECT, id: 'b' }])
    // Chosen with its clip, not touched yet: the key is the clip's.
    fireEvent.keyDown(document.body, { key: 'Delete' })
    expect(clips()).toBe(1)
    go(screen.getByTestId('cut-body'), el, [0, 0], [30, 30])
    fireEvent.keyDown(document.body, { key: 'Delete' })
    expect([clips(), patch().shapes!.map((s) => s.id)]).toEqual([1, ['b']])
    fireEvent.pointerDown(document.body)
    fireEvent.keyDown(document.body, { key: 'Delete' })
    expect(clips()).toBe(2)
  })
  it('a shape just drawn goes with Delete, too', () => {
    const { clips } = withTimeline()
    render(<><ShapesSection /><CutTools /></>)
    fireEvent.click(screen.getByRole('button', { name: 'Rectangle' }))
    const el = screen.getByTestId('cut-draw')
    go(el, el, [0, 0], [300, 100])
    fireEvent.keyDown(document.body, { key: 'Delete' })
    expect([clips(), patch().shapes]).toEqual([0, null])
  })
  it('while an agent works Delete says it cannot, and leaves the clip alone', () => {
    const { clips } = withTimeline()
    show([RECT])
    fireEvent.pointerDown(screen.getByTestId('cut-body'), at(0, 0))
    act(() => useStudio.setState({ toast: null, agentWork: { editing: [{ kind: 'agent', name: 'a' }], stopped: null } as never }))
    fireEvent.keyDown(document.body, { key: 'Delete' })
    expect([clips(), applied.length, useStudio.getState().toast]).toEqual([0, 0, expect.stringMatching(/^Your edit was not applied\./)])
  })
  it('is there only while the playhead is on the clip and its section is open', () => {
    show([RECT])
    act(() => useStudio.setState({ playhead: 5 }))
    expect(screen.queryByTestId('cut-shape')).toBeNull()
    act(() => useStudio.setState({ playhead: 120 }))
    expect(screen.getByTestId('cut-shape')).toBeTruthy()
    cleanup()
    render(<CutTools />)
    expect(screen.queryByTestId('cut-shape')).toBeNull()
  })
  it('stays as it is while the agent edits', () => {
    const el = show([RECT])
    act(() => useStudio.setState({ agentWork: { editing: [{ kind: 'agent', name: 'a' }], stopped: null } as never }))
    expect(agentBusy(useStudio.getState())).toBe(true)
    go(screen.getByTestId('cut-body'), el, [0, 0], [50, 50])
    expect(applied).toHaveLength(0)
  })
})

describe('the Masks section', () => {
  it('inverts, keys and deletes a shape', () => {
    put('clipB', { shapes: [RECT, { ...PEN }] })
    render(<ShapesSection />)
    fireEvent.click(screen.getByRole('button', { name: 'Invert 1. Rectangle' }))
    expect(patch().shapes![0]).toEqual({ ...RECT, invert: true })
    fireEvent.click(screen.getByRole('button', { name: 'Invert 1. Rectangle' }))
    expect(patch().shapes![0]).toEqual(RECT)
    fireEvent.click(screen.getByRole('button', { name: 'Keyframe' }))
    expect(patch().shapes![0]).toMatchObject({ x: { keys: [{ f: 50, v: 0 }] }, w: { keys: [{ f: 50, v: 400 }] } })
    fireEvent.click(screen.getByRole('button', { name: 'Delete 2. Pen' }))
    expect(patch().shapes).toHaveLength(1)
    fireEvent.click(screen.getByRole('button', { name: 'Delete 1. Rectangle' }))
    expect(patch().shapes).toBeNull()
  })
})

it("a shape's numbers are lines of the graph, and its keys are on the clip", () => {
  const item = { ...(useStudio.getState().sequences.get(useStudio.getState().currentSequence!)!.tracks.flatMap((x) => x.items).find((i) => i.id === 'clipB')!), shapes: [RECT, { ...PEN, x: { keys: [{ f: 40, v: 0 }, { f: 60, v: 5 }] } }] } as Extract<Item, { type: 'clip' }>
  const asset = useStudio.getState().project!.assets[item.asset]
  const line = linesOf(item, partsOf(item, asset)!, t(), () => null).find((l) => l.id === 'shape.p.x')!
  expect(line.label).toBe('2. Pen: X')
  const seq = useStudio.getState().sequences.get(useStudio.getState().currentSequence!)!
  const ops = changeOps(seq, item, new Map([['shape.p.x', 7], ['shape.a.w', 10]])) as unknown as { patch: { shapes: Shape[] } }[]
  expect(ops).toHaveLength(1)
  expect(ops[0]!.patch.shapes).toEqual([{ ...RECT, w: 10 }, { ...PEN, x: 7 }])
  expect(itemKeyTimes(item)).toEqual([110, 130])
})
