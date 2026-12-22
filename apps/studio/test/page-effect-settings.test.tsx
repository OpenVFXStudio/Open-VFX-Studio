// A page effect's settings under its card in the Effects list (stage 3, Task 15 of Open-VFX-Studio-dev
// plans/2026-12-18-effect-pages): built from its header (GET /api/effects): number → a keyed row (◇ keys at the
// playhead's key time), colour → the colour field, toggle → a switch, choice → a select. Every change is one setItem
// with the whole list; no core call (settings are plain values or keys on the clip).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import type { Item, Op, PageEffect } from '@ovs/project'
import { resetEffectCatalog } from '../src/effectCatalog'
import { PropertiesPanel } from '../src/panels/PropertiesPanel'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

const SETTINGS = [
  { name: 'amount', kind: 'number', min: 0, max: 1, default: 0.4, step: 0.01, label: 'Amount' },
  { name: 'tint', kind: 'color', default: '#000000', label: 'Tint' },
  { name: 'round', kind: 'toggle', default: true, label: 'Round' },
  { name: 'shape', kind: 'choice', options: ['circle', 'box'], default: 'circle' },
]
const CARD = {
  use: 'effects/비네트 효과.html',
  path: 'effects/비네트 효과.html',
  name: '비네트 효과',
  title: 'Vignette',
  about: 'Darkens the corners.',
  alpha: false,
  settings: SETTINGS,
  ko: { title: '비네트', about: '모서리를 어둡게 해요.', labels: { amount: '양', tint: '색', round: '둥글게' } },
}
const PAGE: PageEffect = { id: 'p1', effect: 'effects/비네트 효과.html', on: true, settings: {} }

let applied: Op[][] = []
let calls: { method: string; url: string }[] = []
const realApply = useStudio.getState().applyLocal

beforeEach(() => {
  applied = []
  calls = []
  resetEffectCatalog()
  const fx = buildFixture()
  // clipB: start 100, in 30 (on the timeline 100..400); playhead 150 is its key frame 80. 30 fps.
  useStudio.setState({
    project: fx.project,
    sequences: fx.sequences,
    currentSequence: fx.seqId,
    playhead: 150,
    selection: ['clipB'],
    lang: 'en',
    toast: null,
    effectVersions: {},
    agentWork: { editing: [], stopped: null },
    applyLocal: async (ops: Op[]) => {
      applied.push(ops)
    },
  })
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    calls.push({ method: init?.method ?? 'GET', url: String(url) })
    if (String(url) === '/api/effects') return new Response(JSON.stringify({ builtin: [], kept: [], project: [CARD] }), { status: 200 })
    return new Response(JSON.stringify({}), { status: String(url).startsWith('/api/noise') ? 404 : 200 })
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ applyLocal: realApply })
  resetEffectCatalog()
})

function patchItem(id: string, patch: Record<string, unknown>) {
  const st = useStudio.getState()
  const seq = st.sequences.get(st.currentSequence!)!
  const tracks = seq.tracks.map((t) => ({ ...t, items: t.items.map((i) => (i.id === id ? ({ ...i, ...patch } as Item) : i)) }))
  act(() => useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks }]]) }))
}
const lastEffects = () => (applied.at(-1)?.[0] as { patch: { effects: PageEffect[] } }).patch.effects
const field = (id: string) => screen.getByTestId(`prop-${id}-field`) as HTMLInputElement
const card = () => within(screen.getByRole('region', { name: 'Effects' })).getAllByRole('listitem')[0]!
/** The page's settings once its header is read. */
const shown = () => waitFor(() => expect(screen.getByTestId('prop-p1-amount-field')).toBeTruthy())

describe('Page effect settings', () => {
  it('shows each setting from the header, a setting the clip leaves out at its default', async () => {
    patchItem('clipB', { effects: [PAGE] })
    render(<PropertiesPanel />)
    await shown()
    expect(within(card()).getByRole('heading').textContent).toBe('Vignette')
    expect(field('p1-amount').value).toBe('0.40')
    expect((within(card()).getByLabelText('Tint') as HTMLInputElement).value).toBe('#000000')
    expect((within(card()).getByRole('switch', { name: 'Round' }) as HTMLInputElement).checked).toBe(true)
    // No label: the setting's name.
    expect((within(card()).getByRole('combobox', { name: 'shape' }) as HTMLSelectElement).value).toBe('circle')
    // Number settings take keys: their row has ◇.
    expect(screen.getByTestId('prop-p1-amount-key')).toBeTruthy()
    // A label cut short says itself in full on hover, whatever the setting's kind.
    const labels = [...card().querySelectorAll('.prop-label')].filter((l) => l.textContent)
    expect(labels.length).toBeGreaterThanOrEqual(4)
    for (const l of labels) expect(l.getAttribute('title')).toBe(l.textContent)
  })

  it('a number change writes a plain value in one edit; ◇ writes a key at the playhead\'s key time', async () => {
    patchItem('clipB', { effects: [PAGE] })
    render(<PropertiesPanel />)
    await shown()
    fireEvent.change(field('p1-amount'), { target: { value: '0.6' } })
    fireEvent.keyDown(field('p1-amount'), { key: 'Enter' })
    expect(applied).toHaveLength(1)
    expect(applied[0]).toHaveLength(1)
    expect(applied[0]![0]).toMatchObject({ op: 'setItem', item: 'clipB', expect: 1 })
    expect(lastEffects()).toEqual([{ ...PAGE, settings: { amount: 0.6 } }])
    // The core is not asked (no channels for a page).
    expect(calls.filter((c) => c.method !== 'GET')).toEqual([])
    // ◇ at key frame 80 (the playhead 150 on a clip at 100 with in 30), holding the value there.
    fireEvent.click(screen.getByTestId('prop-p1-amount-key'))
    expect(lastEffects()).toEqual([{ ...PAGE, settings: { amount: { keys: [{ f: 80, v: 0.4 }] } } }])
  })

  it('a keyed setting changes its key at the playhead', async () => {
    patchItem('clipB', { effects: [{ ...PAGE, settings: { amount: { keys: [{ f: 60, v: 0 }, { f: 80, v: 1 }] } } }] })
    render(<PropertiesPanel />)
    await shown()
    expect(field('p1-amount').value).toBe('1.00')
    fireEvent.change(field('p1-amount'), { target: { value: '0.5' } })
    fireEvent.keyDown(field('p1-amount'), { key: 'Enter' })
    expect(lastEffects()[0]!.settings.amount).toEqual({ keys: [{ f: 60, v: 0 }, { f: 80, v: 0.5 }] })
  })

  it('colour, toggle and choice each send one edit', async () => {
    patchItem('clipB', { effects: [{ ...PAGE, settings: { amount: 0.2 } }] })
    render(<PropertiesPanel />)
    await shown()
    fireEvent.change(within(card()).getByLabelText('Tint'), { target: { value: '#ff0000' } })
    expect(lastEffects()[0]!.settings).toEqual({ amount: 0.2, tint: '#ff0000' })
    fireEvent.click(within(card()).getByRole('switch', { name: 'Round' }))
    expect(lastEffects()[0]!.settings).toEqual({ amount: 0.2, round: false })
    fireEvent.change(within(card()).getByRole('combobox', { name: 'shape' }), { target: { value: 'box' } })
    expect(lastEffects()[0]!.settings).toEqual({ amount: 0.2, shape: 'box' })
    expect(applied).toHaveLength(3)
  })

  it('while an agent works, the settings wait', async () => {
    patchItem('clipB', { effects: [PAGE] })
    useStudio.setState({ agentWork: { editing: [{ actor: 'Claude', runId: 'r1', description: 'Cut', sinceSec: 1 }], stopped: null } })
    render(<PropertiesPanel />)
    await shown()
    expect(field('p1-amount').disabled).toBe(true)
    expect((within(card()).getByLabelText('Tint') as HTMLInputElement).disabled).toBe(true)
    expect((within(card()).getByRole('switch', { name: 'Round' }) as HTMLInputElement).disabled).toBe(true)
    expect((within(card()).getByRole('combobox', { name: 'shape' }) as HTMLSelectElement).disabled).toBe(true)
  })

  it('shows the Korean title and labels', async () => {
    patchItem('clipB', { effects: [PAGE] })
    useStudio.setState({ lang: 'ko' })
    render(<PropertiesPanel />)
    await shown()
    const c = within(screen.getByRole('region', { name: '효과' })).getAllByRole('listitem')[0]!
    expect(within(c).getByRole('heading').textContent).toBe('비네트')
    expect(within(c).getByRole('group', { name: '양' })).toBeTruthy()
    expect(within(c).getByRole('switch', { name: '둥글게' })).toBeTruthy()
    // A label the header has no Korean for: the English one.
    expect(within(c).getByRole('combobox', { name: 'shape' })).toBeTruthy()
  })
})
