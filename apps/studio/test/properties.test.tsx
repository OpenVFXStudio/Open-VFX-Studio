// The Properties section (stage 1 of Open-VFX-Studio-dev specs/2026-12-17-effects-keyframes-speed-design.md): the selected
// clip's or scene's transform, colour and sound, each keyframable value with a key diamond at the playhead.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import type { Item, Op } from '@ovs/project'
import { PropertiesPanel } from '../src/panels/PropertiesPanel'
import { editKeyed, keyedRowPropsEqual, toggleKey, type KeyedRowProps } from '../src/panels/KeyedRow'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

let applied: Op[][] = []
const realApply = useStudio.getState().applyLocal

beforeEach(() => {
  applied = []
  localStorage.removeItem('ovs.properties.folded')
  const fx = buildFixture()
  // clipB: start 100, in 30; playhead 150 is its source frame 80.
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
  })
})
afterEach(() => {
  cleanup()
  useStudio.setState({ applyLocal: realApply })
})

/** Changes an item in the shown sequence, as an applied edit would. */
function patchItem(id: string, patch: Record<string, unknown>) {
  const st = useStudio.getState()
  const seq = st.sequences.get(st.currentSequence!)!
  const tracks = seq.tracks.map((t) => ({ ...t, items: t.items.map((i) => (i.id === id ? ({ ...i, ...patch } as Item) : i)) }))
  act(() => useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks }]]) }))
}
const T = { x: 480, y: -270, scale: 0.5, rotation: 0, opacity: 1 }
const field = (id: string) => screen.getByTestId(`prop-${id}-field`) as HTMLInputElement
const lastPatch = () => (applied.at(-1)?.[0] as { patch: Record<string, unknown> } | undefined)?.patch

describe('editKeyed and toggleKey', () => {
  it('a plain number stays plain; a keyed one gets or moves the key at the frame', () => {
    expect(editKeyed(5, 10, 7)).toBe(7)
    expect(editKeyed({ keys: [{ f: 0, v: 1 }] }, 10, 7)).toEqual({ keys: [{ f: 0, v: 1 }, { f: 10, v: 7 }] })
    expect(editKeyed({ keys: [{ f: 10, v: 1, ease: 'in' }] }, 10, 7)).toEqual({ keys: [{ f: 10, v: 7, ease: 'in' }] })
  })
  it('toggling adds a key holding the value there, and takes it away again', () => {
    expect(toggleKey(5, 10)).toEqual({ keys: [{ f: 10, v: 5 }] })
    expect(toggleKey({ keys: [{ f: 0, v: 0 }, { f: 20, v: 20 }] }, 10)).toEqual({ keys: [{ f: 0, v: 0 }, { f: 10, v: 10 }, { f: 20, v: 20 }] })
    expect(toggleKey({ keys: [{ f: 0, v: 0 }, { f: 10, v: 10 }] }, 10)).toEqual({ keys: [{ f: 0, v: 0 }] })
    expect(toggleKey({ keys: [{ f: 10, v: 4 }] }, 10)).toBe(4)
  })
})

describe('KeyedRow re-renders only when what it shows or does changes', () => {
  const base: KeyedRowProps = {
    id: 'x', label: 'X', keyed: 5, keyFrame: 80, range: { from: 30, to: 329 }, onItem: true, min: 0, max: 10, step: 1, held: false,
    edits: 'q1 c1 1', keyFrameNow: () => 80, onChange: () => undefined, onJump: () => undefined,
  }
  const eq = (over: Partial<KeyedRowProps>) => keyedRowPropsEqual(base, { ...base, ...over })
  it('a plain row sits out the playhead moving on the item; a keyed row does not', () => {
    expect(eq({ keyFrame: 81, range: { from: 30, to: 329 } })).toBe(true)
    expect(eq({ keyFrame: 81, keyed: { keys: [{ f: 30, v: 1 }] } })).toBe(false)
    // Off the item, the diamond turns off: that shows.
    expect(eq({ keyFrame: 400, onItem: false })).toBe(false)
  })
  it('new handlers count only when the edits token changes', () => {
    expect(eq({ onChange: () => 1, onJump: () => 1, keyFrameNow: () => 1 })).toBe(true)
    expect(eq({ edits: 'q1 c1 2' })).toBe(false)
    const { edits: _e, ...noToken } = base
    expect(keyedRowPropsEqual(noToken, { ...noToken, onChange: () => 1 })).toBe(false)
  })
  it('any shown value changing counts', () => {
    expect(eq({ keyed: 6 })).toBe(false)
    expect(eq({ held: true })).toBe(false)
    expect(eq({ label: 'Y' })).toBe(false)
    expect(eq({ range: { from: 30, to: 330 } })).toBe(false)
  })
})

describe('Properties section', () => {
  it('asks for a selection when nothing it can show is selected', () => {
    useStudio.setState({ selection: [] })
    render(<PropertiesPanel />)
    expect(screen.getByText('Select a clip to see its properties.')).toBeTruthy()
    cleanup()
    useStudio.setState({ selection: ['cap1'] })
    render(<PropertiesPanel />)
    expect(screen.getByText('Select a clip to see its properties.')).toBeTruthy()
  })

  it("shows the selected clip's values at the playhead", () => {
    patchItem('clipB', { transform: { ...T, x: { keys: [{ f: 30, v: 0 }, { f: 130, v: 100 }] } } })
    render(<PropertiesPanel />)
    expect(field('x').value).toBe('50')
    expect(field('y').value).toBe('-270')
    expect(field('scale').value).toBe('50')
    expect(field('opacity').value).toBe('100')
    expect(field('scaleX').value).toBe('100')
    fireEvent.click(within(screen.getByRole('region', { name: 'Crop' })).getByRole('button', { name: 'Crop' }))
    expect(field('cropLeft').value).toBe('0')
    expect(field('volumeDb').value).toBe('-6.0')
    // A keyed value with no key here: a hollow diamond. A key here: filled.
    expect(screen.getByTestId('prop-x-key').getAttribute('aria-pressed')).toBe('false')
    cleanup()
    useStudio.setState({ playhead: 200 })
    render(<PropertiesPanel />)
    expect(field('x').value).toBe('100')
    expect(screen.getByTestId('prop-x-key').getAttribute('aria-pressed')).toBe('true')
  })

  it('the diamond adds a key at the playhead and removes it again', () => {
    render(<PropertiesPanel />)
    fireEvent.click(screen.getByTestId('prop-x-key'))
    expect(applied).toEqual([[{ op: 'setItem', sequence: useStudio.getState().currentSequence, item: 'clipB', patch: { transform: { x: { keys: [{ f: 80, v: 480 }] } } }, expect: 1 }]])
    patchItem('clipB', { transform: { ...T, x: { keys: [{ f: 80, v: 480 }] } }, version: 2 })
    fireEvent.click(screen.getByTestId('prop-x-key'))
    expect(applied.at(-1)).toEqual([{ op: 'setItem', sequence: useStudio.getState().currentSequence, item: 'clipB', patch: { transform: { x: 480 } }, expect: 2 }])
  })

  it('a plain row that sat out playback frames still keys at the playhead', () => {
    render(<PropertiesPanel />)
    act(() => useStudio.setState({ playhead: 160 }))
    fireEvent.click(screen.getByTestId('prop-x-key'))
    expect(lastPatch()).toEqual({ transform: { x: { keys: [{ f: 90, v: 480 }] } } })
  })

  it('changing a keyed value at the playhead moves that key', () => {
    patchItem('clipB', { transform: { ...T, x: { keys: [{ f: 80, v: 10 }, { f: 130, v: 100 }] } } })
    render(<PropertiesPanel />)
    fireEvent.change(field('x'), { target: { value: '25' } })
    fireEvent.keyDown(field('x'), { key: 'Enter' })
    expect(lastPatch()).toEqual({ transform: { x: { keys: [{ f: 80, v: 25 }, { f: 130, v: 100 }] } } })
    // With no key here, the change adds one.
    patchItem('clipB', { transform: { ...T, x: { keys: [{ f: 30, v: 0 }, { f: 130, v: 100 }] } } })
    fireEvent.change(field('x'), { target: { value: '7' } })
    fireEvent.blur(field('x'))
    expect(lastPatch()).toEqual({ transform: { x: { keys: [{ f: 30, v: 0 }, { f: 80, v: 7 }, { f: 130, v: 100 }] } } })
  })

  it('changing a plain value sends a plain number', () => {
    render(<PropertiesPanel />)
    fireEvent.change(field('x'), { target: { value: '100' } })
    fireEvent.keyDown(field('x'), { key: 'Enter' })
    expect(lastPatch()).toEqual({ transform: { x: 100 } })
    // A slider edits on release, in its own units (Scale in %).
    const scale = screen.getByTestId('prop-scale-slider') as HTMLInputElement
    fireEvent.change(scale, { target: { value: '75' } })
    expect(field('scale').value).toBe('75')
    expect(applied).toHaveLength(1)
    fireEvent.pointerUp(scale)
    expect(lastPatch()).toEqual({ transform: { scale: 0.75 } })
    // Colour and sound go to their own places.
    fireEvent.change(field('exposure'), { target: { value: '0.5' } })
    fireEvent.keyDown(field('exposure'), { key: 'Enter' })
    expect(lastPatch()).toEqual({ color: { exposure: 0.5 } })
    fireEvent.change(field('volumeDb'), { target: { value: '-3' } })
    fireEvent.keyDown(field('volumeDb'), { key: 'Enter' })
    expect(lastPatch()).toEqual({ volumeDb: -3 })
  })

  it('a typed value past the slider is kept; touching the slider without moving it changes nothing', () => {
    patchItem('clipB', { transform: { ...T, x: 2500 } })
    render(<PropertiesPanel />)
    expect(field('x').value).toBe('2500')
    const slider = screen.getByTestId('prop-x-slider')
    fireEvent.pointerUp(slider)
    fireEvent.keyUp(slider, { key: 'Tab' })
    expect(applied).toEqual([])
  })

  it('Escape goes back; the number keeps to its range', () => {
    render(<PropertiesPanel />)
    fireEvent.change(field('opacity'), { target: { value: '40' } })
    fireEvent.keyDown(field('opacity'), { key: 'Escape' })
    expect(field('opacity').value).toBe('100')
    fireEvent.blur(field('opacity'))
    expect(applied).toEqual([])
    fireEvent.change(field('opacity'), { target: { value: '250' } })
    fireEvent.keyDown(field('opacity'), { key: 'Enter' })
    expect(applied).toEqual([]) // 250 % is held to 100 %, which it already is
    fireEvent.change(field('opacity'), { target: { value: '-5' } })
    fireEvent.keyDown(field('opacity'), { key: 'Enter' })
    expect(lastPatch()).toEqual({ transform: { opacity: 0 } })
  })

  it('arrows jump to the previous and next key', () => {
    render(<PropertiesPanel />)
    expect((screen.getByTestId('prop-x-prev') as HTMLButtonElement).disabled).toBe(true)
    expect((screen.getByTestId('prop-x-next') as HTMLButtonElement).disabled).toBe(true)
    cleanup()
    // Keys at source frames 40 and 120 are timeline frames 110 and 190.
    patchItem('clipB', { transform: { ...T, x: { keys: [{ f: 40, v: 0 }, { f: 120, v: 10 }] } } })
    render(<PropertiesPanel />)
    fireEvent.click(screen.getByTestId('prop-x-prev'))
    expect(useStudio.getState().playhead).toBe(110)
    expect((screen.getByTestId('prop-x-prev') as HTMLButtonElement).disabled).toBe(true)
    fireEvent.click(screen.getByTestId('prop-x-next'))
    expect(useStudio.getState().playhead).toBe(190)
    expect((screen.getByTestId('prop-x-next') as HTMLButtonElement).disabled).toBe(true)
  })

  it('on a reversed clip the arrows go by the timeline: previous is the key later in source time', () => {
    // clipB reversed: source f is timeline frame 429 - f; the playhead (150) is on source 279.
    patchItem('clipB', { speed: -1, speedFrom: 330, duration: 300, transform: { ...T, x: { keys: [{ f: 40, v: 0 }, { f: 300, v: 10 }] } } })
    render(<PropertiesPanel />)
    fireEvent.click(screen.getByTestId('prop-x-prev'))
    expect(useStudio.getState().playhead).toBe(129)
    expect((screen.getByTestId('prop-x-prev') as HTMLButtonElement).disabled).toBe(true)
    fireEvent.click(screen.getByTestId('prop-x-next'))
    expect(useStudio.getState().playhead).toBe(389)
    expect((screen.getByTestId('prop-x-next') as HTMLButtonElement).disabled).toBe(true)
  })

  it('on a fast clip the arrows skip keys that fall on the frame the playhead is on', () => {
    // clipB at 4x: timeline 100..174 shows source 30, 34, …; keys 40 and 41 are both first reached at frame 103 (42).
    patchItem('clipB', { speed: 4, speedFrom: 30, duration: 75, transform: { ...T, x: { keys: [{ f: 34, v: 0 }, { f: 40, v: 1 }, { f: 41, v: 2 }, { f: 50, v: 3 }] } } })
    useStudio.setState({ playhead: 103 })
    render(<PropertiesPanel />)
    fireEvent.click(screen.getByTestId('prop-x-prev'))
    expect(useStudio.getState().playhead).toBe(101)
    fireEvent.click(screen.getByTestId('prop-x-next'))
    expect(useStudio.getState().playhead).toBe(103)
    fireEvent.click(screen.getByTestId('prop-x-next'))
    expect(useStudio.getState().playhead).toBe(105)
  })

  it('a reversed clip keeps its keyed rows open all along it', () => {
    // clipB reversed: start 100, source 329 down to 30; source f is timeline frame 429 - f.
    patchItem('clipB', { speed: -1, speedFrom: 330, duration: 300, transform: { ...T, x: { keys: [{ f: 40, v: 0 }, { f: 300, v: 10 }] } } })
    render(<PropertiesPanel />)
    expect(field('x').disabled).toBe(false)
    expect((screen.getByTestId('prop-x-key') as HTMLButtonElement).disabled).toBe(false)
  })

  it('a slowed clip is off just before its start and at its end, though those frames round to its end key times', () => {
    // clipB at 0.5x: timeline 100..699 shows source 30..329; frame 99 reads key time 30, frame 700 key time 330.
    patchItem('clipB', { speed: 0.5, speedFrom: 30, duration: 600, transform: { ...T, x: { keys: [{ f: 40, v: 0 }, { f: 120, v: 10 }] } } })
    for (const [playhead, off] of [[99, true], [100, false], [699, false], [700, true]] as const) {
      useStudio.setState({ playhead })
      render(<PropertiesPanel />)
      expect(field('x').disabled).toBe(off)
      expect((screen.getByTestId('prop-x-key') as HTMLButtonElement).disabled).toBe(off)
      expect((screen.getByTestId('prop-y-key') as HTMLButtonElement).disabled).toBe(off)
      cleanup()
    }
  })

  it('a keyed value waits for the playhead to be on the clip; a plain one does not', () => {
    patchItem('clipB', { transform: { ...T, x: { keys: [{ f: 40, v: 0 }, { f: 120, v: 10 }] } } })
    useStudio.setState({ playhead: 20 })
    render(<PropertiesPanel />)
    expect(field('x').disabled).toBe(true)
    expect((screen.getByTestId('prop-x-key') as HTMLButtonElement).disabled).toBe(true)
    expect(field('x').value).toBe('0')
    // Tied to its controls for screen readers; not a line under the row, so rows never grow while the playhead runs
    // off the clip (the section's header says it once).
    const hint = screen.getByText('Move the playhead onto it to change it.')
    expect(field('x').getAttribute('aria-describedby')).toBe(hint.id)
    expect(hint.classList.contains('sr-only')).toBe(true)
    expect(field('y').getAttribute('aria-describedby')).toBeNull()
    expect(field('y').disabled).toBe(false)
    expect((screen.getByTestId('prop-y-key') as HTMLButtonElement).disabled).toBe(true)
    // The next key is still a jump away.
    fireEvent.click(screen.getByTestId('prop-x-next'))
    expect(useStudio.getState().playhead).toBe(110)
  })

  it('every row keeps the room of a unit, so all number fields line up, with or without one', () => {
    render(<PropertiesPanel />)
    // Every value's row (a toggle on the grid, like Reverse, has no field).
    const rows = [...document.querySelectorAll('.prop-row[role=group]')]
    expect(rows.length).toBeGreaterThan(10)
    for (const r of rows) expect(r.querySelectorAll('.prop-number > .prop-unit').length).toBe(1)
    expect(within(screen.getByRole('group', { name: 'Exposure' })).queryByText('%')).toBeNull()
  })

  it('colour rows only for clips with a picture; sound only for clips with sound', () => {
    render(<PropertiesPanel />)
    expect(screen.getByRole('region', { name: 'Colour' })).toBeTruthy()
    expect(screen.getByRole('region', { name: 'Sound' })).toBeTruthy()
    cleanup()
    useStudio.setState({ selection: ['scene1'] })
    render(<PropertiesPanel />)
    expect(screen.getByRole('region', { name: 'Position and size' })).toBeTruthy()
    expect(screen.queryByRole('region', { name: 'Colour' })).toBeNull()
    expect(screen.queryByRole('region', { name: 'Sound' })).toBeNull()
    cleanup()
    // A sound-only clip: sound, nothing about a picture.
    const st = useStudio.getState()
    useStudio.setState({ project: { ...st.project!, assets: { ...st.project!.assets, b: { ...st.project!.assets.b!, kind: 'audio' } } }, selection: ['clipB'] })
    render(<PropertiesPanel />)
    expect(screen.getByRole('region', { name: 'Sound' })).toBeTruthy()
    expect(screen.queryByRole('region', { name: 'Colour' })).toBeNull()
    expect(screen.queryByRole('region', { name: 'Position and size' })).toBeNull()
    cleanup()
    // A silent video: no sound row.
    useStudio.setState({ project: { ...st.project!, assets: { ...st.project!.assets, b: { ...st.project!.assets.b!, hasAudio: false } } } })
    render(<PropertiesPanel />)
    expect(screen.queryByRole('region', { name: 'Sound' })).toBeNull()
  })

  it('the sound of a video on a sound track has sound and speed, nothing about a picture', () => {
    const st = useStudio.getState()
    const seq = st.sequences.get(st.currentSequence!)!
    const tracks = seq.tracks.map((t) => (t.items.some((i) => i.id === 'clipB') ? { ...t, kind: 'audio' as const, items: t.items.filter((i) => i.id === 'clipB') } : t))
    useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks }]]), selection: ['clipB'] })
    render(<PropertiesPanel />)
    expect(screen.getByRole('region', { name: 'Sound' })).toBeTruthy()
    for (const name of ['Position and size', 'Crop', 'Blend', 'Colour', 'Effects']) expect(screen.queryByRole('region', { name }), name).toBeNull()
  })

  it('a label cut short says itself in full on hover', () => {
    render(<PropertiesPanel />)
    const labels = [...document.querySelectorAll('.prop-label')].filter((l) => l.textContent)
    expect(labels.length).toBeGreaterThan(10)
    for (const l of labels) expect(l.getAttribute('title')).toBe(l.textContent)
  })

  it('Effects come right after Position and size; Crop, Flip and Blend start folded', () => {
    render(<PropertiesPanel />)
    const order = [...document.querySelectorAll('.props-panel > section')].map((s) => s.getAttribute('aria-label'))
    expect(order).toEqual(['Position and size', 'Effects', 'Speed', 'Colour', 'Crop', 'Flip', 'Blend', 'Sound', 'Noise', 'Tone', 'Voice', 'Quieter under speech', 'Beat'])
    const head = (name: string) => within(screen.getByRole('region', { name })).getByRole('button', { name })
    for (const name of ['Crop', 'Flip', 'Blend']) expect(head(name).getAttribute('aria-expanded')).toBe('false')
    for (const name of ['Position and size', 'Speed', 'Colour', 'Sound']) expect(head(name).getAttribute('aria-expanded')).toBe('true')
    expect(screen.queryByTestId('prop-cropLeft-field')).toBeNull()
    expect(within(screen.getByRole('region', { name: 'Flip' })).queryByRole('button', { name: 'Horizontal' })).toBeNull()
  })

  it('a heading folds and opens its section, and the choice is kept for the next clip and after a restart', () => {
    render(<PropertiesPanel />)
    const head = (name: string) => within(screen.getByRole('region', { name })).getByRole('button', { name })
    fireEvent.click(head('Crop'))
    expect(screen.getByTestId('prop-cropLeft-field')).toBeTruthy()
    fireEvent.click(head('Position and size'))
    expect(screen.queryByTestId('prop-x-field')).toBeNull()
    expect(head('Position and size').getAttribute('aria-expanded')).toBe('false')
    cleanup()
    render(<PropertiesPanel />)
    expect(screen.getByTestId('prop-cropLeft-field')).toBeTruthy()
    expect(screen.queryByTestId('prop-x-field')).toBeNull()
    expect(JSON.parse(localStorage.getItem('ovs.properties.folded')!)).toEqual({ crop: false, position: true })
  })

  it('flip and blend', () => {
    render(<PropertiesPanel />)
    for (const name of ['Flip', 'Blend']) fireEvent.click(within(screen.getByRole('region', { name })).getByRole('button', { name }))
    const flip = screen.getByRole('region', { name: 'Flip' })
    fireEvent.click(within(flip).getByRole('button', { name: 'Horizontal' }))
    expect(lastPatch()).toEqual({ transform: { flipX: true } })
    fireEvent.click(screen.getByRole('radio', { name: 'Screen' }))
    expect(lastPatch()).toEqual({ transform: { blend: 'screen' } })
    patchItem('clipB', { transform: { ...T, flipX: true, blend: 'screen' } })
    expect(within(flip).getByRole('button', { name: 'Horizontal' }).getAttribute('aria-pressed')).toBe('true')
    fireEvent.click(within(flip).getByRole('button', { name: 'Horizontal' }))
    expect(lastPatch()).toEqual({ transform: { flipX: false } })
  })

  it('while an agent works, edits wait', () => {
    useStudio.setState({ agentWork: { editing: [{ actor: 'Claude', runId: 'r1', description: 'Cut', sinceSec: 1 }], stopped: null } })
    render(<PropertiesPanel />)
    expect(field('x').disabled).toBe(true)
    expect((screen.getByTestId('prop-x-slider') as HTMLInputElement).disabled).toBe(true)
    expect((screen.getByTestId('prop-x-key') as HTMLButtonElement).disabled).toBe(true)
    // Folding only changes what shows: it stays open to the user while the agent works.
    for (const name of ['Flip', 'Blend']) fireEvent.click(within(screen.getByRole('region', { name })).getByRole('button', { name }))
    const flip = screen.getByRole('region', { name: 'Flip' })
    const head = within(flip).getByRole('button', { name: 'Flip' })
    expect((head as HTMLButtonElement).disabled).toBe(false)
    for (const b of within(flip).getAllByRole('button')) if (b !== head) expect((b as HTMLButtonElement).disabled).toBe(true)
    // The scopes' and curves' tabs only change what shows too.
    for (const r of within(screen.getByRole('region', { name: 'Blend' })).getAllByRole('radio')) expect((r as HTMLInputElement).disabled).toBe(true)
  })

  it('an agent starting mid-drag drops the half-made change', () => {
    render(<PropertiesPanel />)
    const slider = screen.getByTestId('prop-scale-slider')
    fireEvent.change(slider, { target: { value: '75' } })
    expect(field('scale').value).toBe('75')
    act(() => useStudio.setState({ agentWork: { editing: [{ actor: 'Claude', runId: 'r1', description: 'Cut', sinceSec: 1 }], stopped: null } }))
    expect(field('scale').value).toBe('50')
    act(() => useStudio.setState({ agentWork: { editing: [], stopped: null } }))
    fireEvent.pointerUp(slider)
    expect(applied).toEqual([])
  })

  it('a value typed during playback lands on the frame where editing began', () => {
    patchItem('clipB', { transform: { ...T, x: { keys: [{ f: 30, v: 0 }, { f: 130, v: 100 }] } } })
    render(<PropertiesPanel />)
    fireEvent.change(field('x'), { target: { value: '7' } })
    // Playback runs on, then off the clip (it ends at 400).
    act(() => useStudio.setState({ playhead: 420 }))
    expect(field('x').disabled).toBe(false)
    fireEvent.keyDown(field('x'), { key: 'Enter' })
    expect(lastPatch()).toEqual({ transform: { x: { keys: [{ f: 30, v: 0 }, { f: 80, v: 7 }, { f: 130, v: 100 }] } } })
    // The edit is over: the row follows the playhead again, off the clip.
    expect(field('x').disabled).toBe(true)
    expect(screen.getAllByText('Move the playhead onto it to change it.').length).toBeGreaterThan(0)
  })

  it('a scene that starts into itself keys in scene frames', () => {
    // scene1: start 50, in 10. Playhead 150 is scene frame 110; scene frame 20 is timeline frame 60.
    patchItem('scene1', { in: 10, transform: { x: { keys: [{ f: 20, v: 0 }, { f: 210, v: 190 }] }, y: 0, scale: 1, rotation: 0, opacity: 1 } })
    useStudio.setState({ selection: ['scene1'] })
    render(<PropertiesPanel />)
    expect(field('x').value).toBe('90')
    fireEvent.click(screen.getByTestId('prop-x-key'))
    expect(lastPatch()).toEqual({ transform: { x: { keys: [{ f: 20, v: 0 }, { f: 110, v: 90 }, { f: 210, v: 190 }] } } })
    fireEvent.click(screen.getByTestId('prop-x-prev'))
    expect(useStudio.getState().playhead).toBe(60)
  })

  it('shows in Korean', () => {
    useStudio.setState({ lang: 'ko' })
    render(<PropertiesPanel />)
    expect(screen.getByRole('region', { name: '위치와 크기' })).toBeTruthy()
    expect(screen.getByRole('region', { name: '색' })).toBeTruthy()
    expect(screen.getByRole('region', { name: '소리' })).toBeTruthy()
  })
})

it('a clip on a locked track shows its values, and takes no edit', () => {
  render(<PropertiesPanel />)
  expect(field('scale').disabled).toBe(false)
  const st = useStudio.getState()
  const seq = st.sequences.get(st.currentSequence!)!
  act(() => useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks: seq.tracks.map((t) => ({ ...t, locked: true })) }]]) }))
  expect(field('scale').disabled).toBe(true)
})
