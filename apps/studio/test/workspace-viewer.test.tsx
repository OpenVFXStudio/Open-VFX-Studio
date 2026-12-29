// The viewer (preview/viewer.ts, preview/ViewerHead.tsx): zoom and pan, safe areas, before and after, full screen. All of
// it is how the picture is looked at: nothing goes into the project.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { Preview } from '../src/preview/Preview'
import { clampPan, fitZoom, plainLooks, useViewer, zoomTo } from '../src/preview/viewer'
import { useStudio } from '../src/store'
import { command, onCommandKey } from '../src/timeline/commands'
import { buildFixture } from './fixtures'

// jsdom has no PointerEvent: without one, pointer events lose their button and coordinates.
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

const area = { w: 800, h: 450 }
const W = 1920
const H = 1080

describe('zoom and pan', () => {
  it('fit is the whole picture in the space there is', () => {
    expect(fitZoom(area, W, H)).toBeCloseTo(800 / 1920)
    expect(fitZoom({ w: 800, h: 200 }, W, H)).toBeCloseTo(200 / 1080)
  })
  it('the point under the pointer stays where it is while the picture grows', () => {
    // 100 px right of the middle, from 50 % to 100 %: the picture's point there is 200 px from its middle now.
    const pan = zoomTo({ zoom: 0.5, pan: { x: 0, y: 0 } }, 1, { x: 100, y: 0 }, area, W, H).pan
    expect(pan.x).toBe(-100)
    expect(pan.y).toBeCloseTo(0)
  })
  it('it is never dragged past its own edge, nor out of the middle when all of it shows', () => {
    expect(clampPan({ x: 5000, y: -5000 }, 1, area, W, H)).toEqual({ x: 560, y: -315 })
    expect(clampPan({ x: 50, y: 50 }, 0.25, area, W, H)).toEqual({ x: 0, y: 0 })
  })
})

describe('before and after', () => {
  it('leaves out effects and colour, nothing else, and gives the same sequences while they are the same', () => {
    const f = buildFixture()
    const seqs = f.sequences
    const seq = [...seqs.values()][0]!
    const clip = seq.tracks.flatMap((t) => t.items).find((i) => i.type === 'clip')!
    const looked = { ...clip, color: { exposure: 1 }, effects: [{ id: 'e1', type: 'preset', effect: 'flash' }], mask: { asset: 'm', invert: false, feather: 0, grow: 0 } }
    const map = new Map([[seq.id, { ...seq, tracks: seq.tracks.map((t) => ({ ...t, items: t.items.map((i) => (i.id === clip.id ? looked : i)) })) }]]) as never as Parameters<typeof plainLooks>[0]
    const plain = plainLooks(map)
    const now = plain.get(seq.id)!.tracks.flatMap((t) => t.items).find((i) => i.id === clip.id)! as unknown as Record<string, unknown>
    expect(now.color).toBeUndefined()
    expect(now.effects).toBeUndefined()
    expect(now.mask).toEqual(looked.mask)
    expect(now.start).toBe(clip.start)
    expect(plainLooks(map)).toBe(plain)
  })
})

describe('the viewer', () => {
  beforeEach(async () => {
    localStorage.clear()
    const fixture = buildFixture()
    useStudio.setState({ project: fixture.project, sequences: fixture.sequences, currentSequence: fixture.seqId, playhead: 150, range: null } as never)
    useViewer.setState({ safe: false, before: false, zoom: null, pan: { x: 0, y: 0 }, full: false })
    vi.stubGlobal('fetch', async () => new Response('{}', { status: 200 }))
  })
  afterEach(() => {
    cleanup()
    vi.unstubAllGlobals()
  })
  const head = () => screen.getByTestId('viewer-head')
  const press = (key: string, more = {}) => act(() => void onCommandKey(new KeyboardEvent('keydown', { key, code: key === '\\' ? 'Backslash' : '', cancelable: true, ...more })))

  it('its head has the comment tools, then safe areas, before and after, the zoom and full screen', () => {
    render(<Preview />)
    expect(within(head()).getByRole('toolbar', { name: 'Comment tools' })).toBeTruthy()
    expect(within(head()).getByRole('button', { name: 'Safe areas' }).getAttribute('aria-pressed')).toBe('false')
    expect(within(head()).getByRole('button', { name: 'Before and after' })).toBeTruthy()
    expect((within(head()).getByRole('combobox', { name: 'Zoom' }) as HTMLSelectElement).value).toBe('fit')
    expect(within(head()).getByRole('button', { name: 'Full screen' })).toBeTruthy()
  })

  it('safe areas are drawn over the picture, out of the way of the pointer, and are kept', () => {
    render(<Preview />)
    expect(screen.queryByTestId('safe-areas')).toBeNull()
    fireEvent.click(within(head()).getByRole('button', { name: 'Safe areas' }))
    expect(screen.getByTestId('preview-stage').contains(screen.getByTestId('safe-areas'))).toBe(true)
    expect(localStorage.getItem('ovs.viewer.safeAreas')).toBe('on')
  })

  it('before says so on the picture while it is on; its key is \\', () => {
    render(<Preview />)
    press('\\')
    expect(useViewer.getState().before).toBe(true)
    expect(screen.getByText('Without effects and colour')).toBeTruthy()
    press('\\')
    expect(screen.queryByText('Without effects and colour')).toBeNull()
  })

  it('a zoom is chosen in the head; Fit goes back to the middle', () => {
    render(<Preview />)
    fireEvent.change(within(head()).getByRole('combobox', { name: 'Zoom' }), { target: { value: '2' } })
    expect(screen.getByTestId('preview-stage').style.width).toBe(`${useStudio.getState().project!.width * 2}px`)
    act(() => useViewer.setState({ pan: { x: 40, y: 0 } }))
    fireEvent.change(within(head()).getByRole('combobox', { name: 'Zoom' }), { target: { value: 'fit' } })
    expect(useViewer.getState().zoom).toBeNull()
    expect(useViewer.getState().pan).toEqual({ x: 0, y: 0 })
  })

  it('F fills the screen with the picture and its transport; Escape comes back', () => {
    render(<Preview />)
    press('f')
    expect(screen.getByTestId('preview').className).toContain('full')
    expect(screen.getByRole('group', { name: 'Playback' })).toBeTruthy()
    fireEvent.keyDown(window, { key: 'Escape' })
    expect(useViewer.getState().full).toBe(false)
  })

  it('in full screen the whole video is a line: a press goes there, a drag looks through it', () => {
    render(<Preview />)
    expect(screen.queryByTestId('full-line'), 'the timeline is in sight').toBeNull()
    press('f')
    const line = screen.getByRole('slider', { name: 'Place in the video' })
    vi.spyOn(line, 'getBoundingClientRect').mockReturnValue({ left: 100, width: 1000 } as DOMRect)
    const last = Number(line.getAttribute('aria-valuemax'))
    const at = () => useStudio.getState().playhead
    fireEvent.pointerDown(line, { button: 0, clientX: 600 })
    expect(at()).toBe(Math.floor((last + 1) / 2))
    fireEvent.pointerMove(line, { clientX: 100 })
    expect(at()).toBe(0)
    fireEvent.pointerMove(line, { clientX: 5000 })
    expect(at()).toBe(last)
    expect(within(line).getByText(screen.getByTestId('timecode').textContent!), 'the time under the pointer').toBeTruthy()
    fireEvent.pointerUp(line)
    fireEvent.pointerMove(line, { clientX: 100 })
    expect(at(), 'let go').toBe(last)
    fireEvent.keyDown(line, { key: 'ArrowLeft' })
    expect(at()).toBe(last - 1)
  })

  it('what played goes on once the line is let go', () => {
    render(<Preview />)
    press('f')
    const line = screen.getByTestId('full-line')
    vi.spyOn(line, 'getBoundingClientRect').mockReturnValue({ left: 0, width: 1000 } as DOMRect)
    const playing = () => useStudio.getState().playing
    fireEvent.click(screen.getByTestId('btn-play'))
    fireEvent.pointerDown(line, { button: 0, clientX: 200 })
    expect(playing()).toBe(false)
    fireEvent.pointerUp(line)
    expect(playing()).toBe(true)
    fireEvent.click(screen.getByTestId('btn-play'))
    fireEvent.pointerDown(line, { button: 0, clientX: 300 })
    fireEvent.pointerUp(line)
    expect(playing()).toBe(false)
  })

  it('full screen has a button out of it', () => {
    render(<Preview />)
    press('f')
    const out = screen.getByRole('button', { name: 'Leave full screen' })
    expect(out.title).toBe('Leave full screen (F)')
    fireEvent.click(out)
    expect(useViewer.getState().full).toBe(false)
  })

  it('the transport goes to cuts and sets the range too, around Play', () => {
    render(<Preview />)
    const group = screen.getByRole('group', { name: 'Playback' })
    expect([...group.querySelectorAll('button')].map((b) => b.getAttribute('aria-label'))).toEqual(['Set in point', 'Previous cut', 'Previous frame', 'Play', 'Next frame', 'Next cut', 'Set out point', 'Loop the whole video'])
    fireEvent.click(within(group).getByRole('button', { name: 'Set in point' }))
    expect(useStudio.getState().range?.in).toBe(150)
    expect(command('fullScreen').group).toBe('view')
  })
})
