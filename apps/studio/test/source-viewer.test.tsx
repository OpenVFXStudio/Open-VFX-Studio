// A file of Media in the viewer: showing it and going back, its keys, its marks, and Insert and Overwrite at the playhead.
// @vitest-environment jsdom
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Asset, ClipItem, Track } from '@ovs/project'
import { addToTimelineOps, describeAsset } from '../src/media'
import { useLibrary } from '../src/mediaLibrary'
import { MediaPanel } from '../src/panels/MediaPanel'
import * as src from '../src/source/act'
import { SourceViewer } from '../src/source/SourceViewer'
import { clearShown, useSource } from '../src/source/shown'
import { useStudio } from '../src/store'
import { command, commandFor, type CommandId } from '../src/timeline/commands'
import { trackFor } from '../src/timeline/edits'
import { clean, clip, core, edits, item, openProject, press, track } from './pressed'

const V = (items: ClipItem[], o: Partial<Track> = {}): Track => ({ ...track('V1', 'video', items), ...o })
const A1 = track('A1', 'audio', [])
const asset = (): Asset => useStudio.getState().project!.assets.a!
const marks = () => asset().marks
const seq = () => useStudio.getState().sequences.get('s')!
const row = (id: string) => seq().tracks.find((t) => t.id === id)!.items.map((i) => [i.start, i.type === 'clip' ? i.start + i.out - i.in : 0])
const run = (id: CommandId) => act(() => void command(id).run!())
const at = (f: number) => act(() => src.seekSource(f))
const by = (key: string, o: object = {}) => commandFor({ key, code: '', ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, ...o } as never)?.id

beforeEach(async () => {
  clean()
  await openProject([V([clip('p', 0), clip('q', 100)]), A1])
  useLibrary.setState({ sort: 'added', desc: false, look: 'list', inside: null, show: 'all', shut: [], chosen: [], cursor: null, anchor: null, naming: null, checked: null, relink: null })
  act(clearShown)
})
afterEach(() => {
  cleanup()
  act(clearShown)
  vi.unstubAllGlobals()
})

it('in a narrow viewer the frame steps make room for Insert and Overwrite', () => {
  act(() => void src.showSource('a'))
  render(<SourceViewer mt="t" moved={0} />)
  expect([...document.querySelectorAll('.source-transport .step')].map((e) => e.getAttribute('aria-label'))).toEqual(['Previous frame', 'Next frame'])
  const narrow = /@container viewer \(max-width: 450px\) \{([\s\S]*?)\n\}/.exec(readFileSync(join(__dirname, '../src/styles/source.css'), 'utf8').replace(/\r/g, ''))
  expect(narrow?.[1]).toMatch(/\.source-transport \.step \{\s*display: none;/)
  // viewer.css, read after it, gives .transport its columns: one class would lose, and a long time push Overwrite out.
  expect(narrow?.[1]).toMatch(/\.transport\.source-transport \{\s*grid-template-columns: minmax\(0, 1fr\)/)
  expect(document.querySelector('.source-transport .timecode')!.firstChild!.textContent).toMatch(/^[\d:.]+$/)
  expect(document.querySelector('.source-transport .timecode-frame')!.textContent).toBe(' (f0)')
})

describe('the file and the timeline take turns in the viewer', () => {
  it('a click in Media shows it; the timeline touched, played or chosen from brings that back', () => {
    render(<MediaPanel />)
    fireEvent.click(screen.getByTestId('media-item'))
    expect(useSource.getState()).toMatchObject({ asset: 'a', at: 0, rate: 0 })
    act(() => useStudio.getState().setPlayhead(5))
    expect(useSource.getState().asset).toBeNull()

    act(() => void src.showSource('a'))
    act(() => useStudio.getState().setSelection(['p']))
    expect(useSource.getState().asset).toBeNull()

    const view = render(
      <>
        <SourceViewer mt="t" moved={0} />
        <div className="timeline-wrap" data-testid="timeline" tabIndex={0} />
      </>,
    )
    act(() => void src.showSource('a'))
    expect(view.getByTestId('source-viewer').textContent).toContain('a.mp4')
    press(view.getByTestId('timeline'))
    expect(view.queryByTestId('source-viewer')).toBeNull()

    act(() => void src.showSource('a'))
    fireEvent.click(view.getByRole('button', { name: 'Timeline' }))
    expect(view.queryByTestId('source-viewer')).toBeNull()
    expect(document.activeElement).toBe(view.getByTestId('timeline'))
  })

  it('choosing several in Media shows none, a double click adds and goes back', async () => {
    render(<MediaPanel />)
    const li = screen.getByTestId('media-item')
    fireEvent.click(li, { ctrlKey: true })
    expect(useSource.getState().asset).toBeNull()
    fireEvent.click(li)
    fireEvent.doubleClick(li)
    expect(useSource.getState().asset).toBeNull()
    await waitFor(() => expect(edits()).toHaveLength(1))
  })

  it('Space in Media plays it there, Escape goes back', () => {
    render(<MediaPanel />)
    const li = screen.getByTestId('media-item')
    fireEvent.click(li)
    const list = li.closest('[role=listbox], [tabindex]')!
    fireEvent.keyDown(list, { key: ' ' })
    expect(useSource.getState().rate).toBe(1)
    fireEvent.keyDown(list, { key: ' ' })
    expect(useSource.getState().rate).toBe(0)
    fireEvent.keyDown(list, { key: 'Escape' })
    expect(useSource.getState().asset).toBeNull()
  })

  it('an agent at work or a file that is gone keeps the timeline there', () => {
    act(() => useStudio.setState({ agentWork: { editing: ['x'], stopped: null } as never }))
    expect(src.showSource('a')).toBe(false)
    act(() => useStudio.setState((s) => ({ agentWork: { editing: [], stopped: null }, project: { ...s.project!, assets: { a: { ...s.project!.assets.a!, missing: true } } } })))
    expect(src.showSource('a')).toBe(false)
  })
})

describe('its keys', () => {
  it('I, O and Alt+X are the file’s only while it shows', () => {
    expect([by('i'), by('o'), by(','), by('.')]).toEqual(['rangeIn', 'rangeOut', 'nudgeBack', 'nudgeOn'])
    act(() => void src.showSource('a'))
    expect([by('i'), by('o'), by('x', { altKey: true }), by(','), by('.')]).toEqual(['sourceIn', 'sourceOut', 'sourceClear', 'insert', 'overwrite'])
  })

  it('J K L and the arrows are its own, and stop at its ends', () => {
    act(() => void src.showSource('a'))
    const key = (k: string, shiftKey = false) => act(() => void src.sourceKey({ key: k, shiftKey }))
    key('l')
    key('l')
    expect(useSource.getState().rate).toBe(2)
    key('j')
    expect(useSource.getState().rate).toBe(-1)
    key('k')
    key('ArrowLeft')
    expect(useSource.getState()).toMatchObject({ at: 0, rate: 0 })
    key('ArrowRight', true)
    expect(useSource.getState().at).toBe(10)
    run('goEnd')
    expect(useSource.getState().at).toBe(899)
    expect(useStudio.getState().playhead).toBe(0)
  })
})

describe('marking a part', () => {
  beforeEach(() => act(() => void src.showSource('a')))

  it('In and Out are kept with the project, in seconds, one edit each; Clear takes both away', async () => {
    at(90)
    run('sourceIn')
    await waitFor(() => expect(marks()).toEqual({ in: 3, out: 30 }))
    at(240)
    run('sourceOut')
    await waitFor(() => expect(marks()).toEqual({ in: 3, out: 8 }))
    expect(edits()).toHaveLength(2)
    run('sourceClear')
    await waitFor(() => expect(marks()).toBeUndefined())
    expect(command('sourceClear').enabled(useStudio.getState())).toBe(false)
  })

  it('an end past the other one lets go of that one', async () => {
    at(90)
    run('sourceIn')
    await waitFor(() => expect(marks()).toBeDefined())
    at(30)
    run('sourceOut')
    await waitFor(() => expect(marks()).toEqual({ in: 0, out: 1 }))
    at(600)
    run('sourceIn')
    await waitFor(() => expect(marks()).toEqual({ in: 20, out: 30 }))
  })

  it('all of it is no part', () => {
    expect(src.withMark({ in: 0, out: 50 }, 'out', 100, 100)).toBeNull()
    expect(src.withMark({ in: 10, out: 50 }, 'in', 80, 100)).toEqual({ in: 49, out: 50 })
    run('sourceIn')
    expect(edits()).toHaveLength(0)
  })

  it('is shown on the file’s line and its tile, and a mark moves with the arrow keys', async () => {
    render(
      <>
        <SourceViewer mt="t" moved={0} />
        <MediaPanel />
      </>,
    )
    at(225)
    run('sourceIn')
    const part = await screen.findByTestId('source-part')
    expect([part.style.left, part.style.width]).toEqual(['25%', '75%'])
    expect(screen.getByTestId('media-part').style.left).toBe('25%')
    const grip = screen.getByRole('slider', { name: 'Mark in' })
    // Pressed without being moved, each shows its own picture: the last one of the part for the out mark.
    for (const [name, shown] of [['Mark out', marks()!.out * 30 - 1], ['Mark in', marks()!.in * 30]] as const) {
      const was = marks()
      const g = screen.getByRole('slider', { name })
      at(3)
      fireEvent.pointerDown(g, { button: 0, pointerId: 1 })
      expect(useSource.getState().at, name).toBe(Math.round(shown))
      fireEvent.pointerUp(g, { button: 0, pointerId: 1 })
      expect(marks()).toEqual(was)
    }
    fireEvent.keyDown(grip, { key: 'ArrowRight', shiftKey: true })
    fireEvent.keyUp(grip, { key: 'ArrowRight' })
    await waitFor(() => expect(Math.round(marks()!.in * 30)).toBe(235))
    expect(useSource.getState().at).toBe(235)
  })
})

describe('what of it goes on the timeline', () => {
  const marked = () => ({ ...asset(), marks: { in: 1, out: 3 } })
  it('is the marked part, from Media as well, and its length says so', () => {
    expect(addToTimelineOps(seq(), marked(), 30, { at: 500 }).at(-1)).toMatchObject({ track: 'V1', item: { start: 500, in: 30, out: 90 } })
    expect(describeAsset(marked(), 30)).toContain('0:02 / 0:30')
  })
  it('is the picture or the sound alone when the viewer says so, never neither', () => {
    act(() => void src.showSource('a'))
    act(() => src.flipSide('sound'))
    expect(addToTimelineOps(seq(), marked(), 30, { at: 500 }).at(-1)).toMatchObject({ track: 'V1', item: { audio: false } })
    act(() => src.flipSide('picture'))
    expect(useSource.getState()).toMatchObject({ picture: true, sound: false })
    act(() => src.flipSide('sound'))
    act(() => src.flipSide('picture'))
    expect(addToTimelineOps(seq(), marked(), 30, { at: 500 }).at(-1)).toMatchObject({ track: 'A1' })
  })
})

describe('Insert and Overwrite', () => {
  const show = async (playhead: number) => {
    act(() => useStudio.getState().setPlayhead(playhead))
    act(() => void src.showSource('a'))
    at(0)
    run('sourceOut') // One frame, so that the out mark can be moved.
    await waitFor(() => expect(marks()).toBeDefined())
    at(50)
    run('sourceOut')
    await waitFor(() => expect(marks()!.out).toBeCloseTo(50 / 30))
  }

  it('Insert pushes what follows on; the file stays, and the next one goes right after', async () => {
    await show(40)
    const before = edits().length
    run('insert')
    await waitFor(() => expect(row('V1')).toEqual([[0, 40], [40, 90], [90, 150], [150, 250]]))
    expect(edits()).toHaveLength(before + 1)
    expect(useSource.getState().asset).toBe('a')
    expect(useStudio.getState().playhead).toBe(90)
    expect(useStudio.getState().selection).toHaveLength(1)
    run('insert')
    await waitFor(() => expect(row('V1')).toEqual([[0, 40], [40, 90], [90, 140], [140, 200], [200, 300]]))
  })

  it('Overwrite moves nothing', async () => {
    await show(80)
    run('overwrite')
    await waitFor(() => expect(row('V1')).toEqual([[0, 80], [80, 130], [130, 200]]))
  })

  it('with the sound alone it goes on a sound track, and with none there, on a new one', async () => {
    await openProject([V([clip('p', 0)])])
    await show(40)
    act(() => src.flipSide('picture'))
    run('overwrite')
    await waitFor(() => expect(seq().tracks).toHaveLength(2))
    expect(seq().tracks[1]).toMatchObject({ kind: 'audio', items: [{ start: 40, in: 0, out: 50 }] })
    expect(item('p')).toMatchObject({ start: 0, in: 100, out: 200 })
  })

  it('cannot be pressed while the timeline is not the person’s to edit', () => {
    act(() => void src.showSource('a'))
    expect(command('insert').enabled(useStudio.getState())).toBe(true)
    act(() => useStudio.setState({ agentWork: { editing: ['x'], stopped: null } as never }))
    expect(command('insert').enabled(useStudio.getState())).toBe(false)
    expect(core.wait).toBeNull()
  })
})

describe('the track it goes on', () => {
  const of = (tracks: Track[], chosen: string[] = [], frame = 50) => trackFor({ ...seq(), tracks }, 'video', frame, chosen)?.id
  const V2 = (items: ClipItem[], o: Partial<Track> = {}): Track => ({ ...track('V2', 'video', items), ...o })
  it('is the one a clip is chosen on, else that of the clip in sight, else the first that takes something', () => {
    expect(of([V([clip('p', 0)]), V2([clip('z', 0)])], ['p'])).toBe('V1')
    expect(of([V([clip('p', 0)]), V2([clip('z', 0)])])).toBe('V2')
    expect(of([V([clip('p', 0)]), V2([])], [], 500)).toBe('V1')
    expect(of([V([], { locked: true }), V2([])])).toBe('V2')
    expect(of([V([], { locked: true })])).toBeUndefined()
  })
  it('is never a title’s', () => {
    const title = { id: 't', type: 'scene', start: 0, version: 1, src: 'scenes/t.html', duration: 100, props: {}, transform: clip('x', 0).transform } as never
    expect(of([V([clip('p', 0)]), V2([title])])).toBe('V1')
    expect(of([V([clip('p', 0)]), V2([title])], ['t'])).toBe('V1')
  })
})
