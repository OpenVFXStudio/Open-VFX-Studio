// The Properties section: its own card under the side panel's tabs in the right column (DESIGN.md §4), for the
// selected item, collapsible to its header and resized from the gap above it; nothing in the editor moves when the
// selection changes.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { Layout } from '../src/panels/Layout'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

beforeEach(() => {
  localStorage.clear()
  HTMLCanvasElement.prototype.getContext = (() => null) as never
  const fx = buildFixture()
  useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, selection: [], playhead: 150, lang: 'en', tab: 'media' })
})
afterEach(() => {
  cleanup()
  vi.useRealTimers()
  useStudio.setState({ project: null, sequences: new Map(), currentSequence: null, selection: [] })
})

const card = () => screen.getByTestId('properties-panel')
const toggle = () => within(card()).getByRole('button', { name: /Properties/ })

describe('the Properties section', () => {
  it('is its own card in the right column, under the tabs, and no longer a tab', () => {
    render(<Layout />)
    const column = screen.getByTestId('side-column')
    expect([...column.children].map((c) => (c as HTMLElement).dataset.testid ?? c.getAttribute('role'))).toEqual(['side-panel', 'separator', 'properties-panel'])
    expect(screen.getAllByRole('tab').map((t) => t.dataset.testid)).toEqual(['tab-media', 'tab-generate', 'tab-vfx', 'tab-captions', 'tab-edits', 'tab-history', 'tab-jobs'])
    expect(screen.queryByTestId('tab-properties')).toBeNull()
  })

  it('stays in place whatever is selected: only what is in it changes', () => {
    render(<Layout />)
    const before = card()
    expect(within(before).getByText('Select a clip or scene to see its properties.')).toBeTruthy()
    act(() => useStudio.setState({ selection: ['clipB'] }))
    expect(card()).toBe(before)
    expect(within(card()).getByTestId('prop-x-field')).toBeTruthy()
    // The header names what is shown.
    expect(toggle().textContent).toContain('한 글.mp4')
    act(() => useStudio.setState({ selection: [] }))
    expect(card()).toBe(before)
    expect(within(card()).getByText('Select a clip or scene to see its properties.')).toBeTruthy()
  })

  it('says in its header when the playhead is off the item, instead of a line under each row', () => {
    useStudio.setState({ selection: ['clipB'], playhead: 20 })
    render(<Layout />)
    expect(within(card()).getByText('Playhead not on it')).toBeTruthy()
    act(() => useStudio.setState({ playhead: 150 }))
    expect(within(card()).queryByText('Playhead not on it')).toBeNull()
  })

  it('a reversed clip is "on" all along it (its key times run backwards)', () => {
    // clipB reversed: start 100, source 329 down to 30 over 300 frames.
    const st = useStudio.getState()
    const seq = st.sequences.get(st.currentSequence!)!
    const tracks = seq.tracks.map((t) => ({ ...t, items: t.items.map((i) => (i.id === 'clipB' ? { ...i, speed: -1, speedFrom: 330, duration: 300 } : i)) }))
    useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks }]]), selection: ['clipB'], playhead: 150 })
    render(<Layout />)
    expect(within(card()).queryByText('Playhead not on it')).toBeNull()
  })

  it('a slowed clip is off one frame before its start and at its end', () => {
    // clipB at 0.5x: timeline 100..699; frames 99 and 700 round to its end key times but are not on it.
    const st = useStudio.getState()
    const seq = st.sequences.get(st.currentSequence!)!
    const tracks = seq.tracks.map((t) => ({ ...t, items: t.items.map((i) => (i.id === 'clipB' ? { ...i, speed: 0.5, speedFrom: 30, duration: 600 } : i)) }))
    useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks }]]), selection: ['clipB'], playhead: 99 })
    render(<Layout />)
    expect(within(card()).getByText('Playhead not on it')).toBeTruthy()
    act(() => useStudio.setState({ playhead: 700 }))
    expect(within(card()).getByText('Playhead not on it')).toBeTruthy()
    act(() => useStudio.setState({ playhead: 699 }))
    expect(within(card()).queryByText('Playhead not on it')).toBeNull()
  })

  it('collapses to its header and opens again; the choice is kept', () => {
    vi.useFakeTimers()
    useStudio.setState({ selection: ['clipB'] })
    render(<Layout />)
    expect(toggle().getAttribute('aria-expanded')).toBe('true')
    fireEvent.click(toggle())
    expect(toggle().getAttribute('aria-expanded')).toBe('false')
    expect(card().classList.contains('shut')).toBe(true)
    expect(screen.getByTestId('side-column').classList.contains('props-shut')).toBe(true)
    // Its rows go once it has shrunk (they are not drawn, nor re-drawn on every frame of playback).
    act(() => void vi.advanceTimersByTime(400))
    expect(within(card()).queryByTestId('prop-x-field')).toBeNull()
    // The gap above it cannot resize a shut card.
    expect(screen.getByRole('separator', { name: 'Resize the Properties section' }).getAttribute('aria-disabled')).toBe('true')
    cleanup()
    render(<Layout />)
    expect(toggle().getAttribute('aria-expanded')).toBe('false')
    fireEvent.click(toggle())
    expect(toggle().getAttribute('aria-expanded')).toBe('true')
    expect(within(card()).getByTestId('prop-x-field')).toBeTruthy()
  })

  it('is resized from the gap above it, with the pointer or the arrow keys; the size is kept', () => {
    render(<Layout />)
    const sep = screen.getByRole('separator', { name: 'Resize the Properties section' })
    const column = screen.getByTestId('side-column')
    expect(sep.getAttribute('aria-valuenow')).toBe('50')
    fireEvent.keyDown(sep, { key: 'ArrowUp' })
    expect(sep.getAttribute('aria-valuenow')).toBe('55')
    expect(column.style.getPropertyValue('--props-share')).toBe('0.55')
    fireEvent.keyDown(sep, { key: 'ArrowDown' })
    fireEvent.keyDown(sep, { key: 'ArrowDown' })
    expect(sep.getAttribute('aria-valuenow')).toBe('45')
    // Dragged: the card's top follows the pointer (column 600 px tall at 0..600; the gap is 8 px).
    column.getBoundingClientRect = () => ({ top: 0, bottom: 600, height: 600, left: 0, right: 380, width: 380, x: 0, y: 0, toJSON: () => ({}) })
    // (jsdom has no PointerEvent: mouse events under the pointer events' names carry the position.)
    const pointer = (type: string, clientY: number) => act(() => void sep.dispatchEvent(new MouseEvent(type, { bubbles: true, button: 0, clientY })))
    pointer('pointerdown', 300)
    pointer('pointermove', 196)
    pointer('pointerup', 196)
    expect(sep.getAttribute('aria-valuenow')).toBe('68') // (600 - 196 - 4) / 592
    // Never past its limits.
    for (let i = 0; i < 10; i++) fireEvent.keyDown(sep, { key: 'ArrowUp' })
    expect(sep.getAttribute('aria-valuenow')).toBe('80')
    // A double click gives back the first size.
    fireEvent.doubleClick(sep)
    expect(sep.getAttribute('aria-valuenow')).toBe('50')
    fireEvent.keyDown(sep, { key: 'ArrowUp' })
    cleanup()
    render(<Layout />)
    // The user's own split wins over the first one.
    expect(screen.getByRole('separator', { name: 'Resize the Properties section' }).getAttribute('aria-valuenow')).toBe('55')
  })

  it('lays out as a column: the tabs card fills what the Properties card leaves, which grows and shrinks in place', async () => {
    const { existsSync, readFileSync } = await import('node:fs')
    const { dirname, join } = await import('node:path')
    let dir = process.cwd()
    while (!existsSync(join(dir, 'apps/studio/src/styles.css')) && dirname(dir) !== dir) dir = dirname(dir)
    const css = readFileSync(join(dir, 'apps/studio/src/styles.css'), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')
    const rule = (sel: string) => [...css.matchAll(new RegExp(`(?:^|\\n)${sel.replace(/[.]/g, '\\.')}\\s*\\{([^}]*)\\}`, 'g'))].map((x) => x[1]).join(';')
    expect(rule('.side-column')).toMatch(/grid-area:\s*side/)
    expect(rule('.side-column')).toMatch(/flex-direction:\s*column/)
    expect(rule('.panel.props')).toMatch(/flex:\s*0 1 calc\(var\(--props-share\) \* \(100% - 8px\)\)/)
    expect(rule('.panel.props')).toMatch(/transition:\s*flex-basis/)
    expect(rule('.panel.props.shut')).toMatch(/flex-basis:\s*var\(--props-head\)/)
    // Only its body scrolls, never the card (its header stays).
    expect(rule('.panel.props')).toMatch(/overflow:\s*clip/)
    // DESIGN.md, reused as it is (not a look of its own): the tabs' empty state (no smaller variant), the VFX panel's
    // section headings, the compact buttons of lists, the Media list's quiet top-row buttons for the header action.
    expect(css).toMatch(/\.tab-body:has\(\.empty-state\),\s*\.props-body:has\(\.empty-state\)\s*\{/)
    expect(css).toMatch(/\.tab-body \.empty-state,\s*\.props-body \.empty-state\s*\{/)
    expect(rule('.props-body .empty-icon')).toBe('')
    expect(css).toMatch(/\.vfx-panel h3,\s*\.props-panel h3\s*\{/)
    expect(css).toMatch(/\.tab-body li button:not\(\.primary\),\s*\.fx-at button:not\(\.fx-start\),/)
    expect(css).toMatch(/\.media-head button,\s*\.props-section-head button\s*\{/)
    // Folding shrinks back in the closing time (DESIGN.md §9: 120 ms), opening grows in 180 ms.
    expect(rule('.panel.props.shut')).toMatch(/transition-duration:\s*var\(--dur-fast\)/)
    // The body fills the card to its bottom edge: no room kept for the agent orb (the user moves it), no band.
    expect(rule('.props-body')).toMatch(/--scroll-end:\s*0px/)
    // The same room above the first section and below the last, on the spacing scale: 16 px, so the last row is clear of
    // the card's rounded bottom edge (the owner: it ended tight against it).
    expect(rule('.props-body')).toMatch(/--scroll-pad:\s*var\(--sp-4\)/)
    expect(rule('.panel.props')).not.toMatch(/padding-bottom/)
    // An effect card's rows are on the section's grid: its inset comes off the label and key columns.
    expect(rule('.fx-item')).toMatch(/--prop-inset:\s*var\(--sp-2\)/)
    expect(rule('.prop-row')).toMatch(/grid-template-columns:\s*calc\(var\(--prop-label\) - var\(--prop-inset, 0px\)\)/)
    expect(rule('.prop-keys-none')).toMatch(/width:\s*calc\(var\(--prop-keys\) - var\(--prop-inset, 0px\)\)/)
    // A card never runs past the section: its start line wraps rather than pushing it wider.
    expect(rule('.fx-at')).toMatch(/flex-wrap:\s*wrap/)
    expect(rule('.fx-item')).toMatch(/min-width:\s*0/)
  })
})
