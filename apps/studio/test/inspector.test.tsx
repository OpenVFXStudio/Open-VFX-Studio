// The inspector's head and rows (workspace/Inspector.tsx, PropertiesPanel.tsx): what is shown, whether the playhead is on it,
// and the sizes its rows are made of. Its tabs, sizes and folding: workspace-layout.test.tsx.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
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
  useStudio.setState({ project: null, sequences: new Map(), currentSequence: null, selection: [] })
})

const card = () => screen.getByTestId('properties-panel')

describe('the inspector', () => {
  it('stays in place whatever is selected: only what is in it changes', () => {
    render(<Layout />)
    const before = card()
    expect(within(before).getByText('Select a clip to change it here.')).toBeTruthy()
    act(() => useStudio.setState({ selection: ['clipB'] }))
    expect(card()).toBe(before)
    expect(within(card()).getByTestId('prop-x-field')).toBeTruthy()
    act(() => useStudio.setState({ selection: [] }))
    expect(card()).toBe(before)
  })

  it('says when the clip is there as the timeline writes it', () => {
    useStudio.setState({ selection: ['clipB'] })
    render(<Layout />)
    expect(document.querySelector('.insp-meta')!.textContent).toMatch(/\d\d:\d\d:\d\d:\d\d – \d\d:\d\d:\d\d:\d\d/)
  })

  it('with several selected it says so where only the one shown changes', () => {
    render(<Layout />)
    const said = 'Only this one changes'
    act(() => useStudio.setState({ selection: ['clipB'] }))
    fireEvent.click(within(card()).getByRole('tab', { name: 'Effects' }))
    expect(within(card()).queryByText(said)).toBeNull()
    act(() => useStudio.setState({ selection: ['clipB', 'clipA'] }))
    expect(within(card()).getByText(said)).toBeTruthy()
    // Position goes on both; a clip's fades are its own.
    fireEvent.click(within(card()).getByRole('tab', { name: 'Video' }))
    const section = (el: Element) => el.closest('section')!
    const own = within(card()).getAllByText(said).map(section)
    expect(own).not.toContain(section(within(card()).getByTestId('prop-x-field')))
    expect(own.map((s) => within(s as HTMLElement).queryByText('Fades') !== null)).toEqual([true])
    expect(within(card()).getByText('+1')).toBeTruthy()
  })

  it('the sound of a video on a sound track opens at Sound, and is called a sound', () => {
    const st = useStudio.getState()
    const seq = st.sequences.get(st.currentSequence!)!
    const tracks = seq.tracks.map((t) => (t.items.some((i) => i.id === 'clipB') ? { ...t, kind: 'audio' as const, items: t.items.filter((i) => i.id === 'clipB') } : t))
    useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks }]]), selection: ['clipB'] })
    render(<Layout />)
    const tabs = within(card()).getAllByRole('tab')
    expect(tabs.filter((t) => !(t as HTMLButtonElement).disabled).map((t) => t.textContent)).toEqual(['Sound', 'Speed'])
    expect(within(card()).getByRole('tab', { selected: true }).textContent).toBe('Sound')
    expect(card().querySelector('.insp-meta')!.textContent).toMatch(/^Audio/)
    expect(within(card()).queryByText('Steady')).toBeNull()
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

  it('its rows share one grid, an effect card’s too, and its parts use the shared looks', async () => {
    const { existsSync, readFileSync } = await import('node:fs')
    const { dirname, join } = await import('node:path')
    let dir = process.cwd()
    while (!existsSync(join(dir, 'apps/studio/src/styles.css')) && dirname(dir) !== dir) dir = dirname(dir)
    const css = readFileSync(join(dir, 'apps/studio/src/styles.css'), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')
    const rule = (sel: string) => [...css.matchAll(new RegExp(`(?:^|\\n)${sel.replace(/[.]/g, '\\.')}\\s*\\{([^}]*)\\}`, 'g'))].map((x) => x[1]).join(';')
    // DESIGN.md, reused as it is (not a look of its own): the tabs' empty state (no smaller variant), the VFX panel's
    // section headings, the compact buttons of lists, the Media list's quiet top-row buttons for the header action.
    expect(css).toMatch(/\.tab-body:has\(\.empty-state\),\s*\.props-body:has\(\.empty-state\)\s*\{/)
    expect(css).toMatch(/\.tab-body \.empty-state,\s*\.props-body \.empty-state\s*\{/)
    expect(rule('.props-body .empty-icon')).toBe('')
    expect(css).toMatch(/\.vfx-panel h3,\s*\.props-panel h3\s*\{/)
    expect(css).toMatch(/\.tab-body li button:not\(\.primary\),\s*\.fx-at button:not\(\.fx-start\),/)
    expect(css).toMatch(/\.media-head button,\s*\.props-section-head button\s*\{/)
    // An effect card's rows are on the section's grid: its inset comes off the label and key columns.
    expect(rule('.fx-item')).toMatch(/--prop-inset:\s*var\(--sp-2\)/)
    expect(rule('.prop-row')).toMatch(/grid-template-columns:\s*calc\(var\(--prop-label\) - var\(--prop-inset, 0px\)\)/)
    expect(rule('.prop-keys-none')).toMatch(/width:\s*calc\(var\(--prop-keys\) - var\(--prop-inset, 0px\)\)/)
    // A card never runs past the section: its start line wraps rather than pushing it wider.
    expect(rule('.fx-at')).toMatch(/flex-wrap:\s*wrap/)
    expect(rule('.fx-item')).toMatch(/min-width:\s*0/)
  })
})
