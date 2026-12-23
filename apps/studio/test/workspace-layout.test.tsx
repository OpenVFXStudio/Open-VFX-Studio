// The editor's screen (DESIGN.md of Open-VFX-Studio-dev, §4): rail and library, viewer, inspector, the timeline full width
// below; sizes dragged and kept; the library over the viewer in a narrow window.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { Layout } from '../src/panels/Layout'
import { showProperties } from '../src/panels/showProperties'
import { useStudio } from '../src/store'
import { useViewer } from '../src/preview/viewer'
import { TIMELINE_PANELS } from '../src/workspace/panels'
import { openLibrary, rereadWorkspace, toggleTimelinePanel, useWorkspace } from '../src/workspace/state'
import { buildFixture } from './fixtures'

const wide = (w: number) => act(() => {
  window.innerWidth = w
  window.dispatchEvent(new Event('resize'))
})
beforeEach(() => {
  localStorage.clear()
  window.innerWidth = 1600
  HTMLCanvasElement.prototype.getContext = (() => null) as never
  rereadWorkspace()
  const fx = buildFixture()
  useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, selection: [], playhead: 150, lang: 'en', tab: 'media' })
})
afterEach(() => {
  cleanup()
  window.innerWidth = 1600
  localStorage.clear()
  rereadWorkspace()
  useStudio.setState({ project: null, sequences: new Map(), currentSequence: null, selection: [] })
})
const library = () => screen.queryByTestId('side-panel')
const inspector = () => screen.queryByTestId('properties-panel')
const pointer = (el: Element, type: string, at: { clientX?: number; clientY?: number }) => act(() => void el.dispatchEvent(new MouseEvent(type, { bubbles: true, button: 0, ...at })))

describe('the library', () => {
  it('opens a section from its button on the rail; the open one’s button shuts the library, and that is kept', () => {
    render(<Layout />)
    expect(library()).toBeTruthy()
    fireEvent.click(screen.getByTestId('tab-generate'))
    expect(screen.getByTestId('tab-panel-generate')).toBeTruthy()
    expect(screen.getByTestId('tab-generate').getAttribute('aria-selected')).toBe('true')
    fireEvent.click(screen.getByTestId('tab-generate'))
    expect(library()).toBeNull()
    expect(screen.getByTestId('tab-generate').getAttribute('aria-selected')).toBe('false')
    cleanup()
    rereadWorkspace()
    render(<Layout />)
    expect(library()).toBeNull()
    fireEvent.click(screen.getByTestId('tab-media'))
    expect(screen.getByTestId('tab-panel-media')).toBeTruthy()
  })

  it('has no button for History: it opens over the last section and goes back to it', () => {
    render(<Layout />)
    expect(screen.queryByTestId('tab-history')).toBeNull()
    fireEvent.click(screen.getByTestId('tab-generate'))
    act(() => openLibrary('history'))
    expect(screen.getByTestId('tab-panel-history')).toBeTruthy()
    fireEvent.click(within(library()!).getByRole('button', { name: 'Back' }))
    expect(screen.getByTestId('tab-panel-generate')).toBeTruthy()
  })

  it('under 1280 px is only its rail; a section opens over the viewer and shuts with Escape or a press on the viewer', () => {
    wide(1100)
    render(<Layout />)
    expect(library()).toBeNull()
    fireEvent.click(screen.getByTestId('tab-media'))
    expect(library()!.classList.contains('over')).toBe(true)
    fireEvent.keyDown(library()!, { key: 'Escape' })
    expect(library()).toBeNull()
    fireEvent.click(screen.getByTestId('tab-media'))
    fireEvent.pointerDown(screen.getByTestId('preview-panel'))
    expect(library()).toBeNull()
    // The wide window's own choice is not touched.
    wide(1600)
    expect(library()).toBeTruthy()
    expect(library()!.classList.contains('over')).toBe(false)
  })

  it('is as wide as it was dragged, within limits, by the pointer or the arrow keys; a double click gives the first width', () => {
    const { container } = render(<Layout />)
    const grid = container.querySelector<HTMLElement>('main.grid')!
    const sep = screen.getByRole('separator', { name: 'Resize the library' })
    expect(grid.style.getPropertyValue('--library-w')).toBe('316px')
    pointer(sep, 'pointerdown', { clientX: 400 })
    pointer(sep, 'pointermove', { clientX: 440 })
    expect(grid.style.getPropertyValue('--library-w')).toBe('356px')
    pointer(sep, 'pointerup', { clientX: 440 })
    expect(localStorage.getItem('ovs.library.width')).toBe('356')
    fireEvent.keyDown(sep, { key: 'ArrowRight' })
    expect(sep.getAttribute('aria-valuenow')).toBe('372')
    for (let i = 0; i < 20; i++) fireEvent.keyDown(sep, { key: 'ArrowRight' })
    expect(sep.getAttribute('aria-valuenow')).toBe('520')
    fireEvent.doubleClick(sep)
    expect(sep.getAttribute('aria-valuenow')).toBe('316')
  })
})

describe('the line between two panels', () => {
  it('gives the keys back to what had them once it was dragged; a press alone keeps them, for the arrow keys', () => {
    render(<Layout />)
    const sep = screen.getByRole('separator', { name: 'Resize the library' })
    const viewer = screen.getByTestId('preview')
    const drag = (to: number) => {
      pointer(sep, 'pointerdown', { clientX: 400 })
      pointer(sep, 'mousedown', { clientX: 400 })
      expect(document.activeElement).toBe(sep)
      if (to !== 400) pointer(sep, 'pointermove', { clientX: to })
      pointer(sep, 'pointerup', { clientX: to })
    }
    viewer.focus()
    drag(440)
    expect(document.activeElement).toBe(viewer)
    drag(400)
    expect(document.activeElement).toBe(sep)
  })
})

describe('the inspector', () => {
  it('shows the project with nothing selected, and the tabs that fit what is selected', () => {
    render(<Layout />)
    expect(within(inspector()!).queryAllByRole('tab')).toHaveLength(0)
    expect((within(inspector()!).getByRole('textbox', { name: 'Width in pixels' }) as HTMLInputElement).value).toBe('1920')
    act(() => useStudio.setState({ selection: ['clipB'] }))
    const tabs = within(inspector()!).getAllByRole('tab')
    expect(tabs.map((t) => t.textContent)).toEqual(['Video', 'Effects', 'Colour', 'Sound', 'Speed'])
    expect(within(inspector()!).getByTestId('prop-x-field')).toBeTruthy()
    expect(within(inspector()!).queryByTestId('prop-exposure-field')).toBeNull()
    fireEvent.click(within(inspector()!).getByRole('tab', { name: 'Colour' }))
    expect(within(inspector()!).getByTestId('prop-exposure-field')).toBeTruthy()
    expect(within(inspector()!).queryByTestId('prop-x-field')).toBeNull()
  })

  it('keeps the tab chosen; one that does not fit the item gives way while it is selected, greyed', () => {
    const st = useStudio.getState()
    // clipA's file is a sound here.
    useStudio.setState({ selection: ['clipB'], project: { ...st.project!, assets: { ...st.project!.assets, a: { ...st.project!.assets.a!, kind: 'audio', hasAudio: true } } } })
    render(<Layout />)
    fireEvent.click(within(inspector()!).getByRole('tab', { name: 'Colour' }))
    act(() => useStudio.setState({ selection: ['clipA'] }))
    const tab = (name: string) => within(inspector()!).getByRole('tab', { name })
    expect((tab('Colour') as HTMLButtonElement).disabled).toBe(true)
    expect(tab('Sound').getAttribute('aria-selected')).toBe('true')
    act(() => useStudio.setState({ selection: ['clipB'] }))
    expect(tab('Colour').getAttribute('aria-selected')).toBe('true')
    cleanup()
    rereadWorkspace()
    render(<Layout />)
    expect(tab('Colour').getAttribute('aria-selected')).toBe('true')
  })

  it('has the masks and compositing of the VFX tab under a clip’s effects', () => {
    useStudio.setState({ selection: ['clipB'] })
    render(<Layout />)
    fireEvent.click(within(inspector()!).getByRole('tab', { name: 'Effects' }))
    expect(within(inspector()!).getByRole('button', { name: 'Select subject' })).toBeTruthy()
    expect(within(inspector()!).getByRole('button', { name: /Add effect/ })).toBeTruthy()
  })

  it('opens at the section a clip’s menu asks for, from shut', () => {
    useStudio.setState({ selection: ['clipB'] })
    useWorkspace.getState().setInspectorOpen(false)
    render(<Layout />)
    expect(inspector()).toBeNull()
    act(() => showProperties('speed'))
    expect(within(inspector()!).getByRole('tab', { name: 'Speed' }).getAttribute('aria-selected')).toBe('true')
  })

  it('says when several are selected, and when the playhead is not on the one shown', () => {
    useStudio.setState({ selection: ['clipB', 'clipA'], playhead: 20 })
    render(<Layout />)
    expect(inspector()!.textContent).toContain('한 글.mp4')
    expect(inspector()!.textContent).toContain('+1')
    expect(within(inspector()!).getByText('Playhead not on it')).toBeTruthy()
  })
})

describe('the screen', () => {
  it('the timeline is the full width, under the rail, the library, the viewer and the inspector', () => {
    render(<Layout />)
    expect([...document.querySelector('main.grid')!.children].map((c) => (c as HTMLElement).dataset.testid).filter(Boolean)).toEqual(['rail', 'side-panel', 'library-split', 'preview-panel', 'inspector-split', 'properties-panel', 'timeline-split', 'timeline-panel'])
  })

  it('View shuts and opens the panels, and gives back the first sizes', () => {
    render(<Layout />)
    const choose = (name: RegExp) => {
      fireEvent.click(screen.getByRole('menuitem', { name: 'View' }))
      fireEvent.click(within(screen.getByRole('menu', { name: 'View' })).getByRole(/Reset|History/.test(String(name)) ? 'menuitem' : 'menuitemcheckbox', { name }))
    }
    choose(/^Inspector/)
    expect(inspector()).toBeNull()
    choose(/^Library/)
    expect(library()).toBeNull()
    act(() => useWorkspace.getState().setLibraryW(480))
    choose(/^Reset layout/)
    expect(library()).toBeTruthy()
    expect(inspector()).toBeTruthy()
    expect(useWorkspace.getState().libraryW).toBe(316)
    choose(/^History/)
    expect(screen.getByTestId('tab-panel-history')).toBeTruthy()
  })
})

describe('keys and panels', () => {
  const applyLocal = useStudio.getState().applyLocal
  afterEach(() => useStudio.setState({ applyLocal }))

  it('Delete in the inspector, the library or on the rail leaves the selected clip alone; S and the nudge keys, which no panel uses, work', () => {
    const edit = vi.fn(async () => undefined)
    useStudio.setState({ applyLocal: edit } as never)
    render(<Layout />)
    act(() => useStudio.setState({ selection: ['clipB'] }))
    const slider = inspector()!.querySelector<HTMLElement>('input[type=range]')!
    for (const el of [slider, within(inspector()!).getByRole('tab', { name: 'Video' }), library()!.querySelector<HTMLElement>('button')!, screen.getByTestId('tab-media')])
      for (const key of ['Delete', 'Backspace']) {
        el.focus()
        fireEvent.keyDown(el, { key })
      }
    expect(edit).not.toHaveBeenCalled()
    fireEvent.keyDown(slider, { key: 's' })
    expect(edit).toHaveBeenCalledTimes(1)
    edit.mockClear()
    // The same key where the timeline's keys work.
    fireEvent.keyDown(document.body, { key: 'Delete' })
    expect(edit).toHaveBeenCalledTimes(1)
  })

  it('every panel but the timeline and the viewer has the mark the keys go by', () => {
    render(<Layout />)
    for (const id of ['rail', 'side-panel', 'properties-panel']) expect(screen.getByTestId(id).hasAttribute('data-panel'), id).toBe(true)
    for (const id of ['timeline-panel', 'preview-panel']) expect(screen.getByTestId(id).closest('[data-panel]'), id).toBeNull()
  })

  it('a panel under the tracks and a column beside them have it, their buttons in the timeline’s bar do not', () => {
    const list = TIMELINE_PANELS as unknown[]
    const part = (id: string, place: string) => ({ id, name: () => id, icon: 'M0 0', place, component: () => <button type="button">{`in ${id}`}</button> })
    list.push(part('one', 'under'), part('two', 'end'))
    try {
      act(() => toggleTimelinePanel('one'))
      render(<Layout />)
      expect(screen.getByText('in one').closest('[data-panel]')?.getAttribute('data-panel')).toBe('one')
      expect(screen.getByText('in two').closest('[data-panel]')?.getAttribute('data-panel')).toBe('two')
      expect(screen.getByRole('button', { name: 'one' }).closest('[data-panel]')).toBeNull()
    } finally {
      cleanup()
      list.splice(-2)
    }
  })

  it('before and after, full screen and the panels’ own keys work from the inspector too', () => {
    render(<Layout />)
    act(() => useStudio.setState({ selection: ['clipB'] }))
    const slider = inspector()!.querySelector<HTMLElement>('input[type=range]')!
    fireEvent.keyDown(slider, { key: '\\' })
    expect(useViewer.getState().before).toBe(true)
    fireEvent.keyDown(slider, { key: '\\' })
    expect(useViewer.getState().before).toBe(false)
    fireEvent.keyDown(slider, { key: '1', ctrlKey: true })
    expect(library()).toBeNull()
    // Not behind a dialog.
    const dialog = document.createElement('div')
    dialog.setAttribute('aria-modal', 'true')
    document.body.append(dialog)
    fireEvent.keyDown(slider, { key: '2', ctrlKey: true })
    expect(inspector()).toBeTruthy()
    dialog.remove()
    fireEvent.keyDown(slider, { key: '2', ctrlKey: true })
    expect(inspector()).toBeNull()
  })
})

describe('the joined screen', () => {
  it('the bar over the timeline has one button for each panel under the tracks, with its key, and an open panel has one to close it', () => {
    render(<Layout />)
    for (const name of ['Keyframe graph', 'Mixer']) {
      const [button, more] = within(screen.getByTestId('timeline-toolbar')).getAllByRole('button', { name, pressed: false })
      expect(more).toBeUndefined()
      expect(button!.title).toMatch(new RegExp(`^${name} \\(.+\\)$`))
      fireEvent.click(button!)
      const panel = screen.getByRole('region', { name })
      const close = within(panel).getAllByRole('button', { name: /^Close/ })
      expect(close).toHaveLength(1)
      fireEvent.click(close[0]!)
      expect(screen.queryByRole('region', { name })).toBeNull()
    }
  })

  it('a tab does not repeat its own name as the heading of its first rows', () => {
    render(<Layout />)
    act(() => useStudio.setState({ selection: ['clipB'] }))
    for (const [tab, name] of [['Speed', 'Speed'], ['Sound', 'Sound'], ['Colour', 'Colour']] as const) {
      fireEvent.click(within(inspector()!).getByRole('tab', { name: tab }))
      expect(within(inspector()!).queryByRole('button', { name })).toBeNull()
    }
  })
})

describe('found in the real app', () => {
  it('pressing a line between panels starts nothing of the browser’s own: a tile that comes under the pointer is not dragged', () => {
    render(<Layout />)
    // Not cancelled: the browser goes on to look for something to drag where the press was, once the line has moved.
    expect(fireEvent.mouseDown(screen.getByTestId('library-split'), { button: 0 })).toBe(false)
    expect(document.activeElement).toBe(screen.getByTestId('library-split'))
  })

  it('Escape shuts the library over the viewer wherever the focus is, but first what is open over it', () => {
    window.innerWidth = 1100
    render(<Layout />)
    fireEvent.click(screen.getByTestId('tab-media'))
    expect(screen.getByTestId('side-panel')).toBeTruthy()
    const menu = document.createElement('div')
    menu.setAttribute('role', 'menu')
    document.body.append(menu)
    fireEvent.keyDown(document.body, { key: 'Escape' })
    expect(screen.queryByTestId('side-panel')).toBeTruthy()
    menu.remove()
    const seq = [...useStudio.getState().sequences.values()][0]!
    const chosen = [seq.tracks.flatMap((t) => t.items)[0]!.id]
    act(() => useStudio.setState({ selection: chosen }))
    fireEvent.keyDown(document.body, { key: 'Escape' })
    expect(screen.queryByTestId('side-panel')).toBeNull()
    expect(useStudio.getState().selection).toEqual(chosen)
    window.innerWidth = 1600
  })
})
