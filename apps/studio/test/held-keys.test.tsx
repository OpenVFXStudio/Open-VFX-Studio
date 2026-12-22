// An arrow key held down on a key of the graph, a colour wheel or a curve is one edit: one undo step, whatever it repeats.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { ColourCurves } from '../src/colour/Curves'
import { ColourWheels } from '../src/colour/Wheels'
import { GraphPanel } from '../src/graph/GraphPanel'
import { pickKeys } from '../src/graph/state'
import { useStudio } from '../src/store'
import { EDIT_NAMES } from '../src/timeline/editNames'
import { clean, clip, edits, item, openProject, track } from './pressed'

const keys = (...f: number[]) => ({ keys: f.map((x) => ({ f: x, v: x })) })
beforeEach(clean)
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})
const open = () => openProject([track('V1', 'video', [clip('p', 0, { transform: { x: keys(110, 150), y: keys(120), scale: 1, rotation: 0, opacity: 1 } })])], ['p'])
/** `times` steps of a key that is held, not let go yet. */
const hold = (el: () => Element, key: string, times: number, o: object = {}) => {
  for (let i = 0; i < times; i++) fireEvent.keyDown(el(), { key, repeat: i > 0, ...o })
}
const settle = () => new Promise((r) => setTimeout(r, 10))

describe('a held arrow key', () => {
  it('moves keys of the graph in one edit, sent when it is let go', async () => {
    await open()
    render(<GraphPanel />)
    act(() => pickKeys('p', { 'transform.x': [110], 'transform.y': [120] }))
    const graph = () => screen.getByTestId('graph')
    hold(graph, 'ArrowRight', 12)
    await settle()
    expect((item('p').transform.x as { keys: { f: number }[] }).keys.map((k) => k.f)).toEqual([122, 150])
    expect(edits()).toHaveLength(0)
    fireEvent.keyUp(graph(), { key: 'ArrowRight' })
    await settle()
    expect(edits()).toHaveLength(1)
    expect(edits()[0]!.body.ops).toHaveLength(1)
    expect(edits()[0]!.body.description).toBe(EDIT_NAMES.keys)
    expect(edits()[0]!.body.ops[0]).toMatchObject({ patch: { transform: { x: { keys: [{ f: 122 }, { f: 150 }] }, y: { keys: [{ f: 132 }] } } } })
    // The next one is an edit of its own, and starts from there.
    hold(graph, 'ArrowUp', 3)
    fireEvent.keyUp(graph(), { key: 'ArrowUp' })
    await settle()
    expect(edits()).toHaveLength(2)
    expect(edits()[1]!.body.ops[0]).toMatchObject({ patch: { transform: { x: { keys: [{ f: 122, v: 113 }, { f: 150, v: 150 }] } } } })
    expect(useStudio.getState().toast).toBeNull()
  })

  it('pushes a wheel in one edit; the window losing the key ends it', async () => {
    await open()
    render(<ColourWheels />)
    const disc = () => screen.getByTestId('wheel-gain-disc')
    hold(disc, 'ArrowUp', 5, { shiftKey: true })
    await settle()
    expect(edits()).toHaveLength(0)
    fireEvent.blur(window)
    await settle()
    expect(edits()).toHaveLength(1)
    const now = item('p').color as Record<string, number>
    expect(Object.keys(now).sort()).toEqual(['gainB', 'gainG', 'gainR'])
    expect(edits()[0]!.body.ops[0]).toMatchObject({ patch: { color: now } })
  })

  it('moves a point of a curve in one edit', async () => {
    await open()
    render(<ColourCurves />)
    const point = () => screen.getByRole('slider', { name: 'Point 1 of 2' })
    hold(point, 'ArrowUp', 20)
    fireEvent.keyUp(point(), { key: 'ArrowUp' })
    await settle()
    expect(edits()).toHaveLength(1)
    expect(item('p').color!.curve![0]![1]).toBeCloseTo(0.2)
  })
})

describe('a double click on the empty curve', () => {
  it('makes one point in one edit', async () => {
    await open()
    render(<ColourCurves />)
    const graph = screen.getByTestId('curve-graph')
    vi.spyOn(graph, 'getBoundingClientRect').mockReturnValue({ left: 0, top: 0, width: 170, height: 100 } as DOMRect)
    const at = { button: 0, pointerId: 1, clientX: 85, clientY: 30 }
    fireEvent.pointerDown(graph, at)
    fireEvent.pointerUp(graph, at)
    const made = screen.getByRole('slider', { name: 'Point 2 of 3' })
    fireEvent.pointerDown(made, at)
    fireEvent.pointerUp(made, at)
    fireEvent.doubleClick(made, at)
    await settle()
    expect(edits()).toHaveLength(1)
    expect(item('p').color!.curve).toHaveLength(3)
  })
})
