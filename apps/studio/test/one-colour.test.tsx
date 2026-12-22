// "One colour only" on the screen: its section in the Colour tab, the eyedropper, what the preview is given and what Show
// makes of it.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import type { Color, Item, Op } from '@ovs/project'
import { PICK_POINTS } from '@ovs/scene/grade-gl'
import { pickTable, type PickValues } from '@ovs/project/pick'
import { NEUTRAL, type FrameValues } from '@ovs/project/values'
import { gradeOf } from '../../../packages/scene/src/effect-host'
import { clearPatch, COLOUR_KEYS, gradeCopy, isPlain } from '../src/colour/edit'
import { showPicked, useColourLive, withPicked } from '../src/colour/live'
import { OneColour } from '../src/colour/OneColour'
import { pickedOnly } from '../src/colour/pickFilter'
import { CutTools } from '../src/cut/CutTools'
import { KeySection } from '../src/cut/KeySection'
import * as sample from '../src/cut/sample'
import { useCut } from '../src/cut/state'
import { gradeKey, gradeUniforms } from '../src/preview/GradedMedia'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

let applied: Op[][] = []
const realApply = useStudio.getState().applyLocal
const seqNow = () => useStudio.getState().sequences.get(useStudio.getState().currentSequence!)!
function put(id: string, patch: Record<string, unknown>) {
  const seq = seqNow()
  const tracks = seq.tracks.map((t) => ({ ...t, items: t.items.map((i) => (i.id === id ? ({ ...i, ...patch } as Item) : i)) }))
  act(() => useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks }]]) }))
}
const colour = () => (seqNow().tracks.flatMap((t) => t.items).find((i) => i.id === 'clipB') as { color?: Color }).color

beforeEach(() => {
  applied = []
  const fx = buildFixture()
  useStudio.setState({
    project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, playhead: 120, selection: ['clipB'], lang: 'en', agentWork: { editing: [], stopped: null },
    applyLocal: async (ops: Op[]) => {
      applied.push(ops)
      const { item, patch } = ops[0] as { item: string; patch: { color: Record<string, unknown> } }
      put(item, { color: Object.fromEntries(Object.entries({ ...colour(), ...patch.color }).filter(([, v]) => v !== null)) })
    },
  })
  useCut.setState({ tool: null, chosen: null, draft: null })
})
afterEach(() => {
  cleanup()
  act(() => showPicked(null))
  vi.restoreAllMocks()
  useStudio.setState({ applyLocal: realApply })
})
const patch = () => (applied.at(-1)![0] as unknown as { patch: { color: unknown } }).patch.color
const button = (name: string) => screen.getByRole('button', { name })

describe('the one colour of a clip', () => {
  it('is picked on the picture, with the grade’s own eyedropper', () => {
    const read = vi.spyOn(sample, 'sampleAt').mockReturnValue('#c81e1e')
    render(<><KeySection /><OneColour /><CutTools /></>)
    const [key, grade] = screen.getAllByRole('button', { name: 'Pick colour' })
    fireEvent.click(grade!)
    expect([key, grade].map((b) => b!.getAttribute('aria-pressed'))).toEqual(['false', 'true'])
    fireEvent.click(screen.getByTestId('cut-pick'))
    expect(read).toHaveBeenCalled()
    expect(patch()).toEqual({ pick: '#c81e1e' })
    expect(screen.queryByTestId('cut-pick')).toBeNull()
    // Nothing changes it yet: the section says what comes next.
    expect(screen.getByText('Now change the colour.')).toBeTruthy()
  })

  it('has range, soft edge, invert and a way back', () => {
    put('clipB', { color: { pick: '#c81e1e', saturation: -1 } })
    render(<OneColour />)
    expect(screen.queryByText('Now change the colour.')).toBeNull()
    fireEvent.click(button('Invert'))
    expect(patch()).toEqual({ pickInvert: true })
    fireEvent.click(button('Invert'))
    expect(patch()).toEqual({ pickInvert: null })
    const range = screen.getByTestId('prop-pickRange-field')
    expect((range as HTMLInputElement).value).toBe('20')
    fireEvent.change(range, { target: { value: '0' } })
    fireEvent.blur(range)
    expect(patch()).toEqual({ pickRange: 0 })
    fireEvent.click(button('Reset: One colour'))
    expect(patch()).toEqual({ pick: null, pickRange: null })
    expect(colour()).toEqual({ saturation: -1 })
  })

  it('Show lasts until it is off, another clip is chosen or the section closes', () => {
    put('clipB', { color: { pick: '#c81e1e' } })
    const { unmount } = render(<OneColour />)
    fireEvent.click(button('Show'))
    expect(useColourLive.getState().picked).toBe('clipB')
    fireEvent.click(button('Show'))
    expect(useColourLive.getState().picked).toBeNull()
    fireEvent.click(button('Show'))
    unmount()
    expect(useColourLive.getState().picked).toBeNull()
  })

  it('takes its colour from the clips under an adjustment clip', () => {
    const { tracks } = seqNow()
    const video = tracks.findIndex((t) => t.items.some((i) => i.id === 'clipB'))
    const adjustment = { id: 'adj', type: 'adjustment', start: 0, len: 400, version: 1 } as unknown as Item
    const over = { ...tracks[video]!, id: 'over', items: [adjustment] }
    act(() => useStudio.setState({ sequences: new Map([[seqNow().id, { ...seqNow(), tracks: [...tracks.slice(0, video + 1), over, ...tracks.slice(video + 1)] }]]), selection: ['adj'] }))
    const seq = seqNow()
    expect(sample.clipsBeneath({ seq, item: adjustment as never }, 120).map((c) => c.id)).toContain('clipB')
    expect(sample.clipsBeneath({ seq, item: adjustment as never }, 99_999)).toEqual([])
  })

  it('goes along when a grade is copied and away with a reset, and is no grade alone', () => {
    const c: Color = { pick: '#c81e1e', pickRange: 0, pickInvert: true, saturation: -1 }
    expect(gradeCopy(c, 0)).toEqual(c)
    expect(isPlain({ pick: '#c81e1e', pickRange: 0.4, pickInvert: true })).toBe(true)
    expect(isPlain(c)).toBe(false)
    expect(clearPatch(c, COLOUR_KEYS)).toEqual({ pick: null, pickRange: null, pickInvert: null, saturation: null })
  })
})

const PICK: PickValues = { color: '#c81e1e', range: 0.2, edge: 0.1, invert: false }
const values = (o: Partial<FrameValues>): FrameValues => ({ ...NEUTRAL, ...o })

describe('the one colour in the preview', () => {
  it('goes to the shader as its table with its numbers, one table for one colour', () => {
    const a = gradeUniforms(values({ exposure: 1, pick: PICK }))
    expect(a).toMatchObject({ uPickRange: 0.2, uPickEdge: 0.1, uPickInvert: false })
    expect(a.uPick).toHaveLength(PICK_POINTS)
    expect(a.uPick).toEqual(pickTable('#c81e1e'))
    const b = gradeUniforms(values({ exposure: 1, pick: { ...PICK, color: '#C81E1E' } }))
    expect(b.uPick).toBe(a.uPick)
    expect(gradeKey(b)).toBe(gradeKey(a))
    for (const other of [{ range: 0.3 }, { edge: 0 }, { invert: true }, { color: '#c81e1f' }]) expect(gradeKey(gradeUniforms(values({ exposure: 1, pick: { ...PICK, ...other } })))).not.toBe(gradeKey(a))
    expect(gradeOf({ ...a })).toEqual(a)
    expect(gradeOf({ ...a, uPick: new Uint8Array(5) })).toBeNull()
    expect(gradeOf({ ...a, uPickEdge: NaN })).toBeNull()
  })

  it('Show is a grade of its own: all but the picked colour dark and grey', () => {
    const v = withPicked(values({ exposure: 1, temperature: 0.4, washes: [{ color: '#ffffff', amount: 0.5 }], pick: PICK }))
    expect(v).toMatchObject({ exposure: -2, saturation: -1, temperature: 0, pick: { ...PICK, invert: true } })
    expect(v.washes).toHaveLength(1)
    const none = values({ exposure: 1 })
    expect(withPicked(none)).toBe(none)
  })

  it('an adjustment clip’s filter has no share left where the picture is further than its reach', () => {
    const alpha = (p: PickValues) => pickedOnly(p, 'light').find((x) => x.at.result === 'picked-5')!.inside![0]!.at.tableValues!.split(' ').map(Number)
    for (const edge of [0, 0.1]) {
      const a = alpha({ ...PICK, edge })
      expect([a[0], a[255]]).toEqual([0, 1])
    }
    // Everything counts at a range of 1.
    expect(new Set(alpha({ ...PICK, range: 1 }))).toEqual(new Set([1]))
  })
})
