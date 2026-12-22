// Adjustment clips in the studio: adding one, its settings (colour and built-in looks, nothing it has no use for) and its
// keys in the graph.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import { createProject, type AdjustmentItem, type Op, type OpState, type Track } from '@ovs/project'
import { addAdjustment } from '../src/adjustment'
import { linesOf, partsOf } from '../src/graph/values'
import { t } from '../src/i18n'
import { PropertiesPanel } from '../src/panels/PropertiesPanel'
import { useStudio } from '../src/store'
import { itemKeyTimes } from '../src/timeline/draw'

const adj: AdjustmentItem = { id: 'j', type: 'adjustment', start: 100, version: 1, duration: 60, color: { exposure: { keys: [{ f: 10, v: 0 }, { f: 30, v: 1 }] } } }
let applied: Op[][] = []

beforeEach(() => {
  applied = []
  const p = createProject('T')
  const video = p.sequence.tracks.find((x) => x.kind === 'video')!
  const clip = { id: 'c', type: 'clip', asset: 'a', start: 20, in: 0, out: 100, version: 1, volumeDb: 0, transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 } }
  const above: Track = { ...video, id: 'v2', name: 'Adjustment', items: [adj] }
  const tracks = p.sequence.tracks.flatMap((x) => (x.id === video.id ? [{ ...x, items: [clip as never] }, above] : [x]))
  const state = { project: p.project, sequences: new Map([[p.sequence.id, { ...p.sequence, tracks }]]) } as OpState
  useStudio.setState({ ...state, currentSequence: p.sequence.id, selection: [], playhead: 0, applyLocal: vi.fn(async (ops: Op[]) => void applied.push(ops)) } as never)
})
afterEach(cleanup)

describe('adding an adjustment clip', () => {
  it('covers the chosen clips, on a new track when the one above is taken', () => {
    useStudio.setState({ selection: ['c'] })
    addAdjustment()
    const ops = applied[0]!
    expect(ops[0]).toMatchObject({ op: 'addTrack', kind: 'video', name: t().timeline.adjustmentTrack })
    expect(ops.at(-1)).toMatchObject({ op: 'addItem', track: (ops[0] as { id: string }).id, item: { type: 'adjustment', start: 20, duration: 100 } })
    expect(useStudio.getState().selection).toEqual([(ops.at(-1) as { item: { id: string } }).item.id])
  })
  it('lies on a free track from the frame given', () => {
    addAdjustment(300)
    expect(applied[0]).toMatchObject([{ op: 'addItem', item: { type: 'adjustment', start: 300 } }])
  })
})

describe('its settings', () => {
  it('are effects and colour only', () => {
    useStudio.setState({ selection: ['j'], playhead: 120 })
    render(<PropertiesPanel />)
    const m = t()
    expect(screen.getByText(m.properties.colour)).toBeTruthy()
    expect(screen.getByRole('button', { name: m.effects.add })).toBeTruthy()
    for (const none of [m.properties.opacity, m.properties.volume, m.properties.scale]) expect(screen.queryByText(none)).toBeNull()
  })
})

describe('its keys', () => {
  it('are in the graph and on the clip, at the frames they act on', () => {
    const lines = linesOf(adj, partsOf(adj, undefined)!, t(), () => null)
    const line = lines.find((l) => l.keyed && typeof l.keyed === 'object')!
    expect(line.at(10)).toBe(110)
    expect(lines.some((l) => l.id.startsWith('transform'))).toBe(false)
    expect(itemKeyTimes(adj)).toEqual([110, 130])
  })
})
