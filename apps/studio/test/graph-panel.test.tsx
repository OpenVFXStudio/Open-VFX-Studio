// The keyframe graph on the screen (src/graph/GraphPanel.tsx; pro editor, stage 5): what the list, the bar and the
// pointer do, each edit one batch of ops. Without a timeline a frame is a pixel, and the plot is 800 x 160.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import type { Item, Key, Op } from '@ovs/project'
import { GraphPanel } from '../src/graph/GraphPanel'
import { useGraph } from '../src/graph/state'
import { useStudio } from '../src/store'
import { onCommandKey } from '../src/timeline/commands'
import { useWorkspace } from '../src/workspace/state'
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
const { applyLocal: realApply, holdLocal: realHold } = useStudio.getState()
/** Each step of a held key as it is asked for (held-keys.test.tsx has them as the one edit they become). */
const hold = (_: string, make: (all: unknown, going: boolean) => Op[]) => void applied.push(make(useStudio.getState().sequences, false))
const X = { keys: [{ f: 50, v: 0 }, { f: 90, v: 100 }] }

function put(id: string, patch: Record<string, unknown>) {
  const st = useStudio.getState()
  const seq = st.sequences.get(st.currentSequence!)!
  const tracks = seq.tracks.map((t) => ({ ...t, items: t.items.map((i) => (i.id === id ? ({ ...i, ...patch, version: i.version + 1 } as Item) : i)) }))
  useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks }]]) })
}
const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }

beforeEach(() => {
  applied = []
  const fx = buildFixture()
  // clipB: start 100, in 30, so its key time 50 is frame 120.
  useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, playhead: 140, selection: ['clipB'], lang: 'en', snapping: true, agentWork: { editing: [], stopped: null }, applyLocal: async (ops: Op[]) => void applied.push(ops), holdLocal: hold as never })
  useGraph.setState({ item: null, picked: {}, clipboard: null })
  put('clipB', { transform: { ...T, x: X, opacity: { keys: [{ f: 60, v: 0.5 }] } } })
})
afterEach(() => {
  cleanup()
  useStudio.setState({ applyLocal: realApply, holdLocal: realHold })
})

const plot = () => screen.getByTestId('graph-plot')
const key = (id: string) => document.querySelector<SVGPathElement>(`[data-key="${id}"]`)!
const patch = () => (applied.at(-1)?.[0] as unknown as { patch: { transform: Record<string, { keys: Key[] }> } }).patch.transform
const drag = (from: [number, number], to: [number, number], more: object = {}) => {
  fireEvent.pointerDown(plot(), { button: 0, pointerId: 1, clientX: from[0], clientY: from[1], ...more })
  fireEvent.pointerMove(plot(), { pointerId: 1, clientX: (from[0] + to[0]) / 2, clientY: (from[1] + to[1]) / 2, ...more })
  fireEvent.pointerMove(plot(), { pointerId: 1, clientX: to[0], clientY: to[1], ...more })
}
const release = (at: [number, number], more: object = {}) => fireEvent.pointerUp(plot(), { button: 0, pointerId: 1, clientX: at[0], clientY: at[1], ...more })

describe('the keyframe graph', () => {
  it('lists the values with keys; one clicked shows alone, once more all again, Ctrl adds', () => {
    render(<GraphPanel />)
    const rows = () => [...document.querySelectorAll<HTMLElement>('[data-line]')].map((r) => `${r.dataset.line} ${r.getAttribute('aria-pressed')}`)
    expect(rows()).toEqual(['transform.x true', 'transform.opacity true'])
    fireEvent.click(screen.getByLabelText('Show Opacity'))
    expect(rows()).toEqual(['transform.x false', 'transform.opacity true'])
    fireEvent.click(screen.getByLabelText('Show X'), { ctrlKey: true })
    expect(rows()).toEqual(['transform.x true', 'transform.opacity true'])
    fireEvent.click(screen.getByLabelText('Show X'))
    fireEvent.click(screen.getByLabelText('Show X'))
    expect(rows()).toEqual(['transform.x true', 'transform.opacity true'])
  })

  it('a key dragged is one edit, made when the pointer lets go', () => {
    render(<GraphPanel />)
    drag([160, 16], [170, 80])
    expect(applied).toHaveLength(0)
    expect(key('transform.x@100')).toBeTruthy() // drawn where it would be
    release([170, 80])
    expect(applied).toHaveLength(1)
    expect(patch().x!.keys).toEqual([{ f: 50, v: 0 }, { f: 100, v: 50 }])
    expect(applied[0]![0]).toMatchObject({ op: 'setItem', item: 'clipB', expect: 2 })
  })

  it('a key catches the playhead, not with Alt; sideways it keeps its value', () => {
    render(<GraphPanel />)
    drag([160, 16], [143, 18])
    release([143, 18])
    expect(patch().x!.keys[1]).toEqual({ f: 70, v: 100 })
    drag([160, 16], [143, 18], { altKey: true })
    release([143, 18], { altKey: true })
    expect(patch().x!.keys[1]).toEqual({ f: 73, v: 100 })
  })

  it('Escape gives a drag up', () => {
    render(<GraphPanel />)
    drag([160, 16], [170, 80])
    fireEvent.keyDown(window, { key: 'Escape' })
    release([170, 80])
    expect(applied).toHaveLength(0)
    expect(key('transform.x@90')).toBeTruthy()
  })

  it('a box picks keys, Delete takes them away; with none picked Delete never reaches the clip', () => {
    render(<GraphPanel />)
    fireEvent.click(screen.getByLabelText('Show X'))
    const root = screen.getByTestId('graph')
    fireEvent.keyDown(root, { key: 'Delete' })
    expect(applied).toHaveLength(0)
    drag([110, 150], [170, 5])
    release([170, 5])
    expect(document.querySelectorAll('.gr-key.picked')).toHaveLength(2)
    fireEvent.keyDown(root, { key: 'Delete' })
    expect(patch().x).toBe(100)
  })

  it('the arrow keys move the picked keys a frame or a step', () => {
    render(<GraphPanel />)
    fireEvent.pointerDown(plot(), { button: 0, pointerId: 1, clientX: 120, clientY: 144 })
    release([120, 144])
    fireEvent.keyDown(screen.getByTestId('graph'), { key: 'ArrowRight' })
    expect(patch().x!.keys[0]).toEqual({ f: 51, v: 0 })
    act(() => put('clipB', { transform: { ...T, x: patch().x } }))
    fireEvent.keyDown(screen.getByTestId('graph'), { key: 'ArrowUp', shiftKey: true })
    expect(patch().x!.keys[0]).toEqual({ f: 51, v: 10 })
  })

  it('a double click on the curve adds a key there without bending it; beside it, at the pointer', () => {
    render(<GraphPanel />)
    fireEvent.click(screen.getByLabelText('Show X'))
    fireEvent.doubleClick(plot(), { clientX: 140, clientY: 80 })
    expect(patch().x!.keys).toEqual([{ f: 50, v: 0 }, { f: 70, v: 50 }, { f: 90, v: 100 }])
    fireEvent.doubleClick(plot(), { clientX: 130, clientY: 16 })
    expect(patch().x!.keys).toEqual([{ f: 50, v: 0 }, { f: 60, v: 100 }, { f: 90, v: 100 }])
  })

  it('a named curve goes on the segment at the playhead, and shows as the one in use', () => {
    render(<GraphPanel />)
    fireEvent.click(screen.getByLabelText('Show X'))
    expect(screen.getByLabelText('Linear').getAttribute('aria-pressed')).toBe('true')
    fireEvent.click(screen.getByLabelText('Smooth'))
    expect(patch().x!.keys).toEqual([{ f: 50, v: 0, ease: 'bezier', out: { x: 0.42, v: 0 } }, { f: 90, v: 100, in: { x: 0.42, v: 0 } }])
    act(() => put('clipB', { transform: { ...T, x: patch().x } }))
    expect(screen.getByLabelText('Smooth').getAttribute('aria-pressed')).toBe('true')
  })

  it('a handle dragged bends the curve', () => {
    render(<GraphPanel />)
    fireEvent.pointerDown(plot(), { button: 0, pointerId: 1, clientX: 120, clientY: 144 })
    release([120, 144])
    // The straight segment's handle ends a third along it.
    const at: [number, number] = [120 + 40 / 3, 144 - 128 / 3]
    drag(at, [140, 144])
    release([140, 144])
    expect(patch().x!.keys[0]).toEqual({ f: 50, v: 0, ease: 'bezier', out: { x: 0.5, v: 0 } })
  })

  it('reads and sets the value, and says how fast it changes', () => {
    render(<GraphPanel />)
    const field = screen.getByTestId('graph-value') as HTMLInputElement
    expect(field.value).toBe('50')
    expect(screen.getByTestId('graph-speed').textContent).toBe('75px/s') // 100 px in 40 frames at 30 a second
    fireEvent.change(field, { target: { value: '12.5' } })
    fireEvent.keyDown(field, { key: 'Enter' })
    expect(patch().x!.keys).toEqual([{ f: 50, v: 0 }, { f: 70, v: 12.5 }, { f: 90, v: 100 }])
  })

  it('the first key of a value comes from the list of values', () => {
    render(<GraphPanel />)
    fireEvent.click(screen.getByText('Add value'))
    fireEvent.click(screen.getByRole('menuitem', { name: 'Rotation' }))
    expect(patch().rotation).toEqual({ keys: [{ f: 70, v: 0 }] })
  })

  it('copies keys to another clip', () => {
    render(<GraphPanel />)
    const root = screen.getByTestId('graph')
    fireEvent.keyDown(root, { key: 'a', ctrlKey: true })
    fireEvent.keyDown(root, { key: 'c', ctrlKey: true })
    act(() => useStudio.setState({ selection: ['clipA'], playhead: 200 }))
    fireEvent.keyDown(screen.getByTestId('graph'), { key: 'v', ctrlKey: true })
    expect(applied.at(-1)![0]).toMatchObject({ item: 'clipA', patch: { transform: { x: { keys: [{ f: 200, v: 0 }, { f: 240, v: 100 }] }, opacity: { keys: [{ f: 210, v: 0.5 }] } } } })
  })

  it('steps between keys, and the diamond adds and removes at the playhead', () => {
    render(<GraphPanel />)
    fireEvent.click(screen.getByLabelText('Next keyframe'))
    expect(useStudio.getState().playhead).toBe(160)
    fireEvent.click(screen.getByLabelText('Remove the keyframe at the playhead'))
    expect(patch()).toEqual({ x: { keys: [{ f: 50, v: 0 }] } })
    fireEvent.click(screen.getByLabelText('Previous keyframe'))
    expect(useStudio.getState().playhead).toBe(130)
  })

  it('opens and closes with G; says what to do with nothing chosen; stays shut out while an agent works', () => {
    onCommandKey(new KeyboardEvent('keydown', { key: 'g' }))
    expect(useWorkspace.getState().under).toBe('graph')
    onCommandKey(new KeyboardEvent('keydown', { key: 'g' }))
    expect(useWorkspace.getState().under).toBeNull()
    act(() => useStudio.setState({ selection: ['cap1'] }))
    render(<GraphPanel />)
    expect(screen.getByText('Select a clip to see its keyframes.')).toBeTruthy()
    act(() => useStudio.setState({ selection: ['clipB'], agentWork: { editing: ['a'], stopped: null } as never }))
    drag([160, 16], [170, 80])
    release([170, 80])
    expect(applied).toHaveLength(0)
  })
})
