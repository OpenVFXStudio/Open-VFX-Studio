// The box and the handles of the chosen thing on the preview's picture. The picture is 960 x 540 here for a frame of
// 1920 x 1080: one pixel of the screen is two of the project. clipB (1080 x 1920, at half its size) is seen from x 328
// to 632 and y -540 to 0 from the frame's middle: 644..796 and 0..270 on the screen.
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import type { Item, Op } from '@ovs/project'
import { useCut } from '../src/cut/state'
import { PropertiesPanel } from '../src/panels/PropertiesPanel'
import { knobOf, OnPicture } from '../src/preview/OnPicture'
import { noteSize, useHand, useParts, useSizes, withHand } from '../src/preview/inHand'
import { layersAt } from '../src/preview/player'
import { usePreviewPrefs } from '../src/preview/prefs'
import { useStudio } from '../src/store'
import { onCommandKey } from '../src/timeline/commands'
import { useFollow } from '../src/track/follow'
import { buildFixture } from './fixtures'

class PointerShim extends MouseEvent {
  readonly pointerId: number
  constructor(type: string, init: PointerEventInit = {}) {
    super(type, init)
    this.pointerId = init.pointerId ?? 0
  }
}
;(globalThis as { PointerEvent?: unknown }).PointerEvent ??= PointerShim

let applied: Op[][] = []
const real = { applyLocal: useStudio.getState().applyLocal, holdLocal: useStudio.getState().holdLocal, sendHeld: useStudio.getState().sendHeld }
const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }

function put(id: string, patch: Record<string, unknown>) {
  const st = useStudio.getState()
  const seq = st.sequences.get(st.currentSequence!)!
  const tracks = seq.tracks.map((t) => ({ ...t, items: t.items.map((i) => (i.id === id ? ({ ...i, ...patch } as Item) : i)) }))
  useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks }]]) })
}
const itemNow = (id: string) => useStudio.getState().sequences.get(useStudio.getState().currentSequence!)!.tracks.flatMap((t) => t.items).find((i) => i.id === id) as unknown as { transform: Record<string, unknown> }
const rect = { x: 0, y: 0, left: 0, top: 0, right: 960, bottom: 540, width: 960, height: 540, toJSON: () => ({}) }
beforeAll(() => void vi.spyOn(Element.prototype, 'getBoundingClientRect').mockReturnValue(rect))
afterAll(() => vi.restoreAllMocks())
beforeEach(() => {
  applied = []
  const fx = buildFixture()
  const take = (ops: Op[]) => {
    applied.push(ops)
    for (const op of ops as unknown as { item: string; patch: { transform: object } }[]) put(op.item, { transform: { ...itemNow(op.item).transform, ...op.patch.transform } })
  }
  useStudio.setState({
    project: { ...fx.project, width: 1920, height: 1080 }, sequences: fx.sequences, currentSequence: fx.seqId, playhead: 120, selection: ['clipB'], playing: false, snapping: false, lang: 'en', toast: null, agentWork: { editing: [], stopped: null },
    applyLocal: async (ops) => take(ops),
    holdLocal: (_id, make) => take(make(useStudio.getState().sequences, false)),
    sendHeld: async () => undefined,
  })
  useCut.setState({ tool: null, chosen: null, draft: null, inHand: false })
  useHand.setState({ drag: null, inHand: false })
  useSizes.setState({}, true)
  // The title's page has something at the lower left: 50..250 and 450..500 on the screen.
  useParts.setState({ scene1: [{ x: 100, y: 900, w: 400, h: 100 }] }, true)
  usePreviewPrefs.setState({ tool: 'select' })
})
afterEach(() => {
  cleanup()
  useStudio.setState(real)
})

/** The handles over the layers of the playhead, and where the preview would draw clipB. */
function Stage() {
  const s = useStudio()
  const drag = useHand((h) => h.drag)
  const layers = withHand(layersAt(s.playhead, s), drag, s.playhead)
  const b = layers.find((l) => l.itemId === 'clipB' && l.type === 'video')
  return (
    <div className="preview-area">
      <OnPicture layers={layers} />
      <output data-testid="drawn">{b ? [b.values.x, b.values.y, b.values.scale, b.values.rotation].join(' ') : ''}</output>
    </div>
  )
}
const drawn = () => screen.getByTestId('drawn').textContent!.split(' ').map(Number)
const on = () => screen.getByTestId('on-picture')
const at = (x: number, y: number, more: object = {}) => ({ clientX: x, clientY: y, button: 0, pointerId: 1, ...more })
const press = (el: Element, x: number, y: number) => fireEvent.pointerDown(el, at(x, y))
const go = (x: number, y: number, more: object = {}) => fireEvent.pointerMove(on(), at(x, y, more))
const drop = (x: number, y: number) => fireEvent.pointerUp(on(), at(x, y))
const patchOf = (i = 0) => (applied[i]![0] as { patch: { transform: Record<string, unknown> } }).patch.transform
const place = (name: string) => {
  const s = screen.getByTestId(`place-${name}`).style
  return [parseFloat(s.left), parseFloat(s.top)]
}

describe('choosing on the picture', () => {
  it('a press takes the front thing under the pointer; a title only where it has something', () => {
    render(<Stage />)
    press(on(), 100, 470)
    expect(useStudio.getState().selection).toEqual(['scene1'])
    drop(100, 470)
    press(on(), 720, 100)
    expect(useStudio.getState().selection).toEqual(['clipB'])
    drop(720, 100)
    press(on(), 300, 300)
    expect(useStudio.getState().selection).toEqual(['clipA'])
    drop(300, 300)
    expect(applied).toHaveLength(0)
  })
  it('a click inside the box of the chosen one takes what is in front there; a drag there moves the chosen one', () => {
    useStudio.setState({ selection: ['clipA'] })
    render(<Stage />)
    press(on(), 720, 100)
    expect(useStudio.getState().selection).toEqual(['clipA'])
    go(740, 100)
    drop(740, 100)
    expect((applied[0]![0] as { item: string }).item).toBe('clipA')
    press(on(), 720, 100)
    drop(720, 100)
    expect(useStudio.getState().selection).toEqual(['clipB'])
  })
  it('off everything, nothing is chosen; what cannot be seen is not in the way', () => {
    put('clipA', { transform: { ...T, opacity: 0 } })
    render(<Stage />)
    press(on(), 300, 300)
    expect(useStudio.getState().selection).toEqual([])
  })
  it('the other half of a cut-out: a press on the copy takes the clip it follows', () => {
    put('clipB', { linkedTo: 'clipA', transform: T })
    useStudio.setState({ selection: [] })
    render(<Stage />)
    press(on(), 480, 100)
    expect(useStudio.getState().selection).toEqual(['clipA'])
  })
})

describe('the box', () => {
  it('lies around what is seen of the clip, its crop left out, with a handle to turn it', () => {
    put('clipB', { transform: { ...T, scale: 0.5, x: 480, y: 0, cropBottom: 0.5 } })
    render(<Stage />)
    const [l, top] = place('nw')
    const [r, bottom] = place('se')
    expect(l).toBeCloseTo(((960 + 480 - 151.875) / 1920) * 100, 2)
    expect(r).toBeCloseTo(((960 + 480 + 151.875) / 1920) * 100, 2)
    expect([top, bottom]).toEqual([25, 50])
    expect(place('turn')[1]).toBeCloseTo(25 - (44 / 1080) * 100, 2)
  })
  it('a phone clip that loads upright has an upright box, whatever the project says of its size', () => {
    const st = useStudio.getState()
    const b = { ...st.project!.assets.b!, width: 1920, height: 1080 }
    useStudio.setState({ project: { ...st.project!, assets: { ...st.project!.assets, b } } })
    // In the middle: a handle at the frame's edge would be held a little inside it.
    put('clipB', { transform: { ...T, scale: 0.5 } })
    render(<Stage />)
    expect(place('ne')[0]! - place('nw')[0]!).toBeCloseTo(50, 2)
    act(() => noteSize('clipB', { w: 270, h: 480 }))
    expect(place('ne')[0]! - place('nw')[0]!).toBeCloseTo((303.75 / 1920) * 100, 2)
  })
  it('is away when nothing of the clip is in sight', () => {
    put('clipB', { transform: { ...T, scale: 0.2, x: 1500 } })
    render(<Stage />)
    expect(screen.queryByTestId('place-se')).toBeNull()
    expect(screen.queryByTestId('place-body')).toBeNull()
  })
  it('keeps its handles in sight when the clip goes past the frame', () => {
    put('clipB', { transform: { ...T, scale: 8 } })
    render(<Stage />)
    for (const c of ['nw', 'ne', 'se', 'sw', 'turn']) for (const v of place(c)) expect(v > 0 && v < 100).toBe(true)
    const view = { l: -100, t: -100, r: 100, b: 100 }
    const box = (t: number, b: number) => [{ x: -50, y: t }, { x: 50, y: t }, { x: 50, y: b }, { x: -50, y: b }]
    expect(knobOf(box(-50, 50), view, 20).y).toBe(-70)
    expect(knobOf(box(-95, 50), view, 20).y).toBe(70)
    expect(knobOf(box(-95, 95), view, 20).y).toBe(-75)
  })
  it.each<[string, () => void]>([
    ['it plays', () => useStudio.setState({ playing: true })],
    ['the playhead is off the clip', () => useStudio.setState({ playhead: 20 })],
    ['a comment is drawn', () => usePreviewPrefs.setState({ tool: 'pen' })],
    ['a mask is drawn', () => useCut.setState({ tool: { kind: 'draw', item: 'clipB', shape: 'rect' } })],
    ['a mask is chosen', () => useCut.setState({ chosen: { item: 'clipB', shape: 's' } })],
    ['something to follow is pointed at', () => useFollow.setState({ pointing: { target: { item: 'clipB' }, method: 'area' } })],
    ['a subject is picked', () => useStudio.setState({ vfxPick: { item: 'clipB', session: null, mask: null, atSec: 0 } as never })],
  ])('is away while %s', (_n, make) => {
    render(<Stage />)
    expect(screen.getByTestId('place-nw')).toBeTruthy()
    act(make)
    expect(screen.queryByTestId('place-nw')).toBeNull()
    act(() => {
      useFollow.setState({ pointing: null })
      useStudio.setState({ vfxPick: null, playing: false })
    })
  })
})

describe('dragging', () => {
  it('moves the clip with the pointer, and is one edit when it ends; the inspector goes along', () => {
    render(<><Stage /><PropertiesPanel /></>)
    const field = () => (screen.getByTestId('prop-x-field') as HTMLInputElement).value
    expect(field()).toBe('480')
    press(on(), 720, 100)
    go(730, 100)
    go(760, 90)
    expect(drawn()).toEqual([560, -290, 0.5, 0])
    expect(field()).toBe('560')
    expect(applied).toHaveLength(0)
    drop(760, 90)
    expect(applied).toHaveLength(1)
    expect(applied[0]).toEqual([{ op: 'setItem', sequence: useStudio.getState().currentSequence, item: 'clipB', patch: { transform: { x: 560, y: -290 } }, expect: 1 }])
    expect(drawn()).toEqual([560, -290, 0.5, 0])
    expect(useHand.getState().drag).toBeNull()
  })
  it('chooses and moves another one in one go', () => {
    useStudio.setState({ selection: [] })
    render(<Stage />)
    press(on(), 720, 100)
    go(720, 120)
    drop(720, 120)
    expect(useStudio.getState().selection).toEqual(['clipB'])
    expect(patchOf()).toEqual({ y: -230 })
  })
  it('Escape puts it back, and so does another frame', () => {
    render(<Stage />)
    press(on(), 720, 100)
    go(760, 100)
    fireEvent.keyDown(window, { key: 'Escape' })
    expect(drawn()[0]).toBe(480)
    go(800, 100)
    drop(800, 100)
    press(on(), 720, 100)
    go(760, 100)
    act(() => useStudio.setState({ playhead: 121 }))
    expect(drawn()[0]).toBe(480)
    drop(760, 100)
    expect(applied).toHaveLength(0)
  })
  it('catches the edge of the frame and shows it; not with Alt', () => {
    useStudio.setState({ snapping: true })
    render(<Stage />)
    press(on(), 720, 100)
    go(882, 160)
    expect(drawn()[0]).toBeCloseTo(960 - 151.875, 1)
    expect(screen.getByTestId('place-guides')).toBeTruthy()
    go(882, 160, { altKey: true })
    expect(drawn()[0]).toBe(804)
    expect(screen.queryByTestId('place-guides')).toBeNull()
  })
  it('scales by a corner and turns by its handle', () => {
    put('clipB', { transform: { ...T, scale: 0.5 } })
    render(<Stage />)
    // Its middle is the frame's, 480,270; the corner 556,405.
    press(screen.getByTestId('place-se'), 556, 405)
    go(632, 540)
    drop(632, 540)
    expect(patchOf().scale).toBeCloseTo(1, 2)
    press(screen.getByTestId('place-turn'), 480, 100)
    go(650, 270)
    drop(650, 270)
    expect(patchOf(1)).toEqual({ rotation: 90 })
  })
  it('with animation on it sets a key at the playhead', () => {
    put('clipB', { transform: { ...T, scale: 0.5, x: { keys: [{ f: 30, v: 480 }, { f: 130, v: 480 }] }, y: -270 } })
    render(<Stage />)
    press(on(), 720, 100)
    go(740, 100)
    drop(740, 100)
    // Frame 120 of the timeline is its frame 50 (it starts at 100, from 30).
    expect((patchOf().x as { keys: { f: number; v: number }[] }).keys.map((k) => [k.f, k.v])).toEqual([[30, 480], [50, 520], [130, 480]])
  })
  it('a locked track cannot be changed, and says so', () => {
    const st = useStudio.getState()
    const seq = st.sequences.get(st.currentSequence!)!
    useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks: seq.tracks.map((t) => (t.id === 't2' ? { ...t, locked: true } : t)) }]]) })
    render(<Stage />)
    expect(screen.queryByTestId('place-nw')).toBeNull()
    press(on(), 720, 100)
    go(760, 100)
    drop(760, 100)
    expect(applied).toHaveLength(0)
    expect(drawn()[0]).toBe(480)
    expect(JSON.stringify(useStudio.getState().toast)).toContain('locked')
  })
  it('nothing moves while an agent works', () => {
    useStudio.setState({ agentWork: { editing: ['a'], stopped: null } as never })
    render(<Stage />)
    expect(screen.queryByTestId('place-nw')).toBeNull()
    press(on(), 720, 100)
    go(760, 100)
    drop(760, 100)
    expect(applied).toHaveLength(0)
  })
})

describe('several at once', () => {
  // clipA is a small picture at the lower left: x -720 to -240, y 135 to 405 from the middle. The box round both goes
  // from -720 to 631.875 and from -540 to 405: its middle is at -44.0625, -67.5, which is 457.97, 236.25 on the screen.
  beforeEach(() => {
    put('clipA', { transform: { ...T, scale: 0.25, x: -480, y: 270 } })
    useStudio.setState({ selection: ['clipB', 'clipA'] })
  })
  const lock = (track: string) => {
    const st = useStudio.getState()
    const seq = st.sequences.get(st.currentSequence!)!
    useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks: seq.tracks.map((t) => (t.id === track ? { ...t, locked: true } : t)) }]]) })
  }
  const changes = (i = 0) => Object.fromEntries((applied[i] as unknown as { item: string; patch: { transform: object } }[]).map((o) => [o.item, o.patch.transform]))
  it('Ctrl or Shift on the picture chooses one more, and takes a chosen one out', () => {
    useStudio.setState({ selection: ['clipB'] })
    render(<Stage />)
    fireEvent.pointerDown(on(), at(240, 400, { ctrlKey: true }))
    expect(useStudio.getState().selection).toEqual(['clipA', 'clipB'])
    drop(240, 400)
    fireEvent.pointerDown(on(), at(240, 400, { shiftKey: true }))
    expect(useStudio.getState().selection).toEqual(['clipA', 'clipB'])
    drop(240, 400)
    expect(useStudio.getState().selection).toEqual(['clipB'])
    fireEvent.pointerDown(on(), at(300, 100, { ctrlKey: true }))
    drop(300, 100)
    expect(useStudio.getState().selection).toEqual(['clipB'])
    expect(applied).toHaveLength(0)
  })
  it('one box lies round them; it is taken between them too, and they go as one edit', () => {
    render(<><Stage /><PropertiesPanel /></>)
    expect(place('nw')[0]).toBeCloseTo(12.5, 2)
    expect(place('se')).toEqual([expect.closeTo((1591.875 / 1920) * 100, 2), 87.5])
    press(on(), 400, 200)
    go(420, 200)
    expect(drawn()[0]).toBe(520)
    // Their places differ, so the inspector shows no number for them.
    expect((screen.getByTestId('prop-x-field') as HTMLInputElement).value).toBe('')
    drop(420, 200)
    expect(applied).toHaveLength(1)
    expect(changes()).toEqual({ clipB: { x: 520 }, clipA: { x: -440 } })
  })
  it('a click in the box chooses the one that is there alone', () => {
    render(<Stage />)
    press(on(), 240, 400)
    drop(240, 400)
    expect(useStudio.getState().selection).toEqual(['clipA'])
  })
  it('a corner scales them about the middle of the box, places and all', () => {
    render(<Stage />)
    press(screen.getByTestId('place-se'), 795.9375, 472.5)
    go(626.953125, 354.375)
    drop(626.953125, 354.375)
    expect(changes()).toEqual({ clipB: { scale: 0.25, x: 217.97, y: -168.75 }, clipA: { scale: 0.125, x: -262.03, y: 101.25 } })
  })
  it('the handle turns them about it, and the box turns along until it is let go', () => {
    render(<Stage />)
    press(screen.getByTestId('place-turn'), 457.96875, 100)
    go(594.21875, 236.25)
    const [a, b] = [place('nw'), place('ne')]
    expect(a[0]).toBeCloseTo(b[0]!, 1)
    drop(594.21875, 236.25)
    // A quarter turn: what was right of the middle is under it.
    expect(changes()).toEqual({ clipB: { rotation: 90, x: 158.44, y: 456.56 }, clipA: { rotation: 90, x: -381.56, y: -503.44 } })
    expect(place('nw')[1]).toBe(place('ne')[1])
  })
  it('one on a locked track stays, the others go, and it says so', () => {
    lock('t2')
    render(<Stage />)
    expect(place('nw')[0]).toBeCloseTo(12.5, 2)
    expect(place('ne')[0]).toBeCloseTo(37.5, 2)
    press(on(), 720, 100)
    go(740, 100)
    drop(740, 100)
    expect(changes()).toEqual({ clipA: { x: -440 } })
    expect(JSON.stringify(useStudio.getState().toast)).toContain('stayed as it was')
  })
  it('all of them locked: nothing goes', () => {
    lock('t1')
    lock('t2')
    render(<Stage />)
    expect(screen.queryByTestId('place-nw')).toBeNull()
    press(on(), 240, 400)
    go(300, 400)
    drop(300, 400)
    expect(applied).toHaveLength(0)
    expect(JSON.stringify(useStudio.getState().toast)).toContain('locked')
  })
  it('only those that are seen at the playhead go', () => {
    act(() => useStudio.setState({ playhead: 60 }))
    render(<Stage />)
    press(on(), 240, 400)
    go(260, 400)
    drop(260, 400)
    expect(changes()).toEqual({ clipA: { x: -440 } })
  })
  it('Escape puts all of them back; an arrow key moves all of them', () => {
    render(<Stage />)
    press(on(), 400, 200)
    go(460, 200)
    fireEvent.keyDown(window, { key: 'Escape' })
    expect(drawn()[0]).toBe(480)
    drop(460, 200)
    expect(applied).toHaveLength(0)
    fireEvent.keyDown(window, { key: 'ArrowRight' })
    fireEvent.keyUp(window, { key: 'ArrowRight' })
    expect(applied).toHaveLength(1)
    expect(changes()).toEqual({ clipB: { x: 481 }, clipA: { x: -479 } })
  })
})

describe('the arrow keys', () => {
  const heard = vi.fn()
  beforeEach(() => {
    heard.mockClear()
    window.addEventListener('keydown', heard)
    window.addEventListener('keydown', onCommandKey)
  })
  afterEach(() => {
    window.removeEventListener('keydown', heard)
    window.removeEventListener('keydown', onCommandKey)
  })
  it('move what was pressed on the picture by a pixel, ten with Shift; elsewhere they are the playhead’s again', () => {
    render(<Stage />)
    fireEvent.keyDown(window, { key: 'ArrowRight' })
    expect([heard.mock.calls.length, applied.length]).toEqual([1, 0])
    act(() => useStudio.setState({ playhead: 120 }))
    press(on(), 720, 100)
    drop(720, 100)
    fireEvent.keyDown(window, { key: 'ArrowRight' })
    fireEvent.keyDown(window, { key: 'ArrowUp', shiftKey: true })
    fireEvent.keyUp(window, { key: 'ArrowUp' })
    expect(applied.map((_, i) => patchOf(i))).toEqual([{ x: 481 }, { y: -280 }])
    expect(heard).toHaveBeenCalledTimes(1)
    fireEvent.pointerDown(document.body, at(5, 5))
    fireEvent.keyDown(window, { key: 'ArrowRight' })
    expect(applied).toHaveLength(2)
    expect(heard).toHaveBeenCalledTimes(2)
  })
})
