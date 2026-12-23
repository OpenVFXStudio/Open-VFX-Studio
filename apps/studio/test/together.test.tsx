// Several clips chosen: the inspector changes all of them that have the field, in one edit. Typed: the same value on
// each. Dragged: each by the same amount, from its own value. A dash stands where they differ.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { applyOps, type Item, type Op } from '@ovs/project'
import { ColourWheels } from '../src/colour/Wheels'
import { PropertiesPanel } from '../src/panels/PropertiesPanel'
import { HUMAN, useStudio } from '../src/store'
import { chosenOf, spread } from '../src/workspace/together'
import { buildFixture } from './fixtures'

let applied: Op[][] = []
const realApply = useStudio.getState().applyLocal

beforeEach(() => {
  applied = []
  localStorage.clear()
  const fx = buildFixture()
  // clipA 0..300 (x 0), clipB 100..400 (x 480, y -270, scale 0.5, volume -6), scene1 50..250: all under 150.
  useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, playhead: 150, selection: ['clipB', 'clipA', 'scene1', 'cap1'], lang: 'en', agentWork: { editing: [], stopped: null }, applyLocal: async (ops: Op[]) => void applied.push(ops) })
})
afterEach(() => {
  cleanup()
  useStudio.setState({ applyLocal: realApply })
})
function put(id: string, patch: Record<string, unknown>, track: Record<string, unknown> = {}) {
  const st = useStudio.getState()
  const seq = st.sequences.get(st.currentSequence!)!
  const tracks = seq.tracks.map((x) => (x.items.some((i) => i.id === id) ? { ...x, ...track, items: x.items.map((i) => (i.id === id ? ({ ...i, ...patch } as Item) : i)) } : x))
  act(() => useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks }]]) }))
}
const field = (id: string) => screen.getByTestId<HTMLInputElement>(`prop-${id}-field`)
const type = (id: string, text: string) => {
  fireEvent.change(field(id), { target: { value: text } })
  fireEvent.keyDown(field(id), { key: 'Enter' })
}
const drag = (id: string, to: number) => {
  const el = screen.getByTestId(`prop-${id}-slider`)
  fireEvent.pointerDown(el)
  fireEvent.change(el, { target: { value: String(to) } })
  fireEvent.pointerUp(el)
}
const patches = () => Object.fromEntries((applied.at(-1) as unknown as { item: string; patch: Record<string, unknown> }[]).map((o) => [o.item, o.patch]))
const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }

describe('spread', () => {
  const keys = { keys: [{ f: 0, v: 1 }, { f: 20, v: 3 }] }
  it('typed: the value, on a key under the playhead, never on keys away from it', () => {
    expect(spread(1, 5, { f: 0, how: 'set' }, 2, 9)).toBe(5)
    expect(spread(1, 5, { f: 0, how: 'set' }, keys, 10)).toEqual({ keys: [{ f: 0, v: 1 }, { f: 10, v: 5 }, { f: 20, v: 3 }] })
    expect(spread(1, 5, { f: 0, how: 'set' }, keys, null)).toBe(keys)
  })
  it('dragged: by as much, a whole curve away from the playhead, inside the limits', () => {
    expect(spread(0.1, 0.3, { f: 0, how: 'by' }, 0.1, 9)).toBe(0.3)
    expect(spread(1, 2, { f: 0, how: 'by' }, keys, 20)).toEqual({ keys: [{ f: 0, v: 1 }, { f: 20, v: 4 }] })
    expect(spread(1, 2, { f: 0, how: 'by' }, keys, null)).toEqual({ keys: [{ f: 0, v: 2 }, { f: 20, v: 4 }] })
    expect(spread(0, 1, { f: 0, how: 'by' }, 0.8, 9, [0, 1])).toBe(1)
  })
  it('a key: put or taken where the lead has it after', () => {
    const put = { f: 5, how: 'key' } as const
    expect(spread(1, { keys: [{ f: 5, v: 1 }] }, put, 2, 9)).toEqual({ keys: [{ f: 9, v: 2 }] })
    expect(spread({ keys: [{ f: 5, v: 1 }] }, 1, put, { keys: [{ f: 9, v: 2 }] }, 9)).toBe(2)
    expect(spread(1, { keys: [{ f: 5, v: 1 }] }, put, 2, null)).toBe(2)
  })
})

describe('the inspector with several clips', () => {
  it('a dash where they differ, the value where they agree', () => {
    render(<PropertiesPanel tab="video" />)
    expect([field('x').value, field('x').placeholder]).toEqual(['', '–'])
    expect([field('opacity').value, field('opacity').placeholder]).toEqual(['100', ''])
    act(() => useStudio.setState({ selection: ['clipB'] }))
    expect(field('x').value).toBe('480')
  })

  it('typing sets all with a picture, in one edit', () => {
    render(<PropertiesPanel tab="video" />)
    type('x', '100')
    expect(applied).toHaveLength(1)
    expect(patches()).toEqual({ clipB: { transform: { x: 100 } }, clipA: { transform: { x: 100 } }, scene1: { transform: { x: 100 } } })
    // The core takes it.
    const st = useStudio.getState()
    expect(applyOps({ project: st.project!, sequences: st.sequences }, applied[0]!, HUMAN, new Map()).ok).toBe(true)
  })

  it('typing what the one shown has still sets the others', () => {
    render(<PropertiesPanel tab="video" />)
    type('x', '480')
    expect(patches().clipA).toEqual({ transform: { x: 480 } })
  })

  it('dragging moves all by the same amount', () => {
    render(<PropertiesPanel tab="video" />)
    drag('x', 500)
    expect(patches()).toEqual({ clipB: { transform: { x: 500 } }, clipA: { transform: { x: 20 } }, scene1: { transform: { x: 20 } } })
  })

  it('a keyed one gets its key at the playhead', () => {
    put('clipA', { transform: { ...T, x: { keys: [{ f: 0, v: 0 }, { f: 300, v: 300 }] } } })
    render(<PropertiesPanel tab="video" />)
    drag('x', 500)
    expect((patches().clipA!.transform as { x: { keys: unknown[] } }).x.keys).toContainEqual({ f: 150, v: 170 })
  })

  it('leaves a locked track alone, and a copy that follows its original', () => {
    put('clipA', {}, { locked: true })
    render(<PropertiesPanel tab="video" />)
    type('x', '100')
    expect(Object.keys(patches())).toEqual(['clipB', 'scene1'])
    put('clipA', { linkedTo: 'clipB' }, { locked: false })
    expect(chosenOf(useStudio.getState()).map((c) => c.item.id)).toEqual(['clipB', 'scene1', 'cap1'])
  })

  it('volume goes on what is heard', () => {
    render(<PropertiesPanel tab="sound" />)
    drag('volumeDb', -10)
    expect(patches()).toEqual({ clipB: { volumeDb: -10 }, clipA: { volumeDb: -4 } })
  })

  it('sound settings too; Reset takes them off all', () => {
    put('clipA', { sound: { low: 3 } })
    render(<PropertiesPanel tab="sound" />)
    expect(field('low').placeholder).toBe('–')
    type('low', '2')
    expect(patches()).toEqual({ clipB: { sound: { low: 2 } }, clipA: { sound: { low: 2 } } })
    fireEvent.click(screen.getAllByRole('button', { name: 'Reset' })[0]!)
    expect(patches()).toEqual({ clipA: { sound: { low: 0 } } })
  })

  it('speed: each keeps its direction', () => {
    put('clipA', { speed: -1, speedFrom: 300, duration: 300 })
    render(<PropertiesPanel tab="speed" />)
    type('speed', '200')
    expect([patches().clipB!.speed, patches().clipA!.speed]).toEqual([2, -2])
    const st = useStudio.getState()
    expect(applyOps({ project: st.project!, sequences: st.sequences }, applied.at(-1)!, HUMAN, new Map()).ok).toBe(true)
  })

  it('Reverse gives all the direction of the one shown', () => {
    put('clipA', { speed: -1, speedFrom: 300, duration: 300 })
    render(<PropertiesPanel tab="speed" />)
    fireEvent.click(screen.getByRole('button', { name: 'Reverse' }))
    expect(patches()).toMatchObject({ clipB: { speed: -1 } })
    expect(patches().clipA).toBeUndefined()
  })

  it('colour: one value typed, the rest of a grade untouched', () => {
    put('clipA', { color: { exposure: 1, contrast: 0.2 } })
    render(<PropertiesPanel tab="colour" />)
    expect(field('exposure').placeholder).toBe('–')
    type('exposure', '0.5')
    expect(patches()).toEqual({ clipB: { color: { exposure: 0.5 } }, clipA: { color: { exposure: 0.5 } } })
  })

  it('a wheel: a number typed on all, its reset on all', () => {
    put('clipA', { color: { liftR: 0.4, liftG: 0.1 } })
    render(<ColourWheels />)
    const red = screen.getByTestId<HTMLInputElement>('wheel-lift-R')
    expect(red.placeholder).toBe('–')
    fireEvent.change(red, { target: { value: '0.2' } })
    fireEvent.keyDown(red, { key: 'Enter' })
    expect(patches()).toEqual({ clipB: { color: { liftR: 0.2 } }, clipA: { color: { liftR: 0.2 } } })
  })
})
