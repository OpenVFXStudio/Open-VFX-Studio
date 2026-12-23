// The Effects section of the Properties section (stage 1 of Open-VFX-Studio-dev
// specs/2026-12-17-effects-keyframes-speed-design.md): the built-in presets in one list, their settings as controls,
// and Add effect. Channels always come from the core (POST /api/presets/channels); each gesture is one setItem.
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import type { Item, Op, PageEffect, PresetEffect } from '@ovs/project'
import { en } from '../src/i18n/en'
import { technicalOf } from '../src/errors'
import { resetEffectCatalog } from '../src/effectCatalog'
import { resetSettingRooms, SPEED_LIMITS, STRENGTH_LIMITS } from '../src/panels/EffectsList'
import { PropertiesPanel } from '../src/panels/PropertiesPanel'
import { EFFECTS_EVENT, HUMAN, useStudio } from '../src/store'
import { buildFixture } from './fixtures'

type Call = { url: string; body: { effect: string; settings?: Record<string, unknown>; at?: number; fps: number } }
let applied: Op[][] = []
let calls: Call[] = []
/** What the core answers next: channels, or an error. */
let reply: { status: number; body: unknown } = { status: 200, body: { channels: { x: [{ f: 80, v: 0 }], y: [{ f: 80, v: 0 }] } } }
/** The defaults the core answers with when the studio adds an effect (no settings sent). */
let defaults: Record<string, unknown> = { at: 80, length: 15, strength: 20, speed: 12, seed: 1 }
const realApply = useStudio.getState().applyLocal
const realAsk = useStudio.getState().askAgent
/** GETs made, and the effect routes' other calls. */
let gets: string[] = []
let others: { method: string; url: string; body: any }[] = []

const VIGNETTE_SETTINGS = [
  { name: 'amount', kind: 'number', min: 0, max: 1, default: 0.4, step: 0.01, label: 'Amount' },
  { name: 'softness', kind: 'number', min: 0, max: 1, default: 0.5, step: 0.01, label: 'Softness' },
  { name: 'color', kind: 'color', default: '#000000', label: 'Color' },
]
const HEADER = { title: 'Vignette', about: 'Darkens the corners.', settings: VIGNETTE_SETTINGS, alpha: false, ko: { title: '비네트', about: '모서리', labels: { amount: '양' } } }
const card = (use: string, name: string, title: string, extra: Record<string, unknown> = {}) => ({ use, name, title, about: '', settings: [], alpha: false, ...extra })
const CATALOG = {
  builtin: [card('builtin:glitch', 'glitch', 'Glitch', { ko: { title: '글리치', about: '', labels: {} } }), card('builtin:vignette', 'vignette', 'Vignette', { settings: VIGNETTE_SETTINGS, ko: HEADER.ko })],
  kept: [card('kept:soft-glow', 'soft-glow', 'Soft glow', { id: 'soft-glow' })],
  project: [
    // An unchanged copy of the built-in vignette (the core says copyOf while the bytes are the same): listed once,
    // under Built in.
    card('effects/vignette.html', 'vignette', 'Vignette', { path: 'effects/vignette.html', settings: VIGNETTE_SETTINGS, ko: HEADER.ko, copyOf: 'builtin:vignette' }),
    card('effects/물결.html', '물결', 'Ripple', { path: 'effects/물결.html' }),
    card('effects/broken.html', 'broken', 'broken', { path: 'effects/broken.html', error: 'the first line is not an ovs-effect header' }),
  ],
}
let catalog: any = structuredClone(CATALOG)

beforeEach(() => {
  applied = []
  calls = []
  reply = { status: 200, body: { channels: { x: [{ f: 80, v: 0 }], y: [{ f: 80, v: 0 }] } } }
  defaults = { at: 80, length: 15, strength: 20, speed: 12, seed: 1 }
  const fx = buildFixture()
  // clipB: start 100, in 30, out 330 (on the timeline 100..400); playhead 150 is its key frame 80. 30 fps.
  useStudio.setState({
    project: fx.project,
    sequences: fx.sequences,
    currentSequence: fx.seqId,
    playhead: 150,
    selection: ['clipB'],
    lang: 'en',
    toast: null,
    agentWork: { editing: [], stopped: null },
    applyLocal: async (ops: Op[]) => {
      applied.push(ops)
    },
  })
  gets = []
  others = []
  catalog = structuredClone(CATALOG)
  resetEffectCatalog()
  resetSettingRooms()
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    const u = String(url)
    const method = init?.method ?? 'GET'
    const ok = (v: unknown, status = 200) => new Response(JSON.stringify(v), { status })
    // The effects to choose from, and what the effect routes answer.
    if (method === 'GET') {
      gets.push(u)
      if (u.startsWith('/api/noise')) return ok({ error: { code: 'NotFound', message: 'no clip' } }, 404)
      return u === '/api/effects' ? ok(catalog) : ok({})
    }
    if (u.startsWith('/api/effects')) {
      const body = init?.body ? JSON.parse(String(init.body)) : undefined
      others.push({ method, url: u, body })
      if (u === '/api/effects/use') return ok({ path: body.use.startsWith('builtin:') ? `effects/${body.use.slice(8)}.html` : body.use, header: HEADER })
      if (u === '/api/effects/keep') return ok({ use: 'kept:vignette', id: 'vignette', name: 'vignette', title: 'Vignette', about: '', settings: VIGNETTE_SETTINGS, alpha: false })
      return ok({ removed: decodeURIComponent(u.split('/').pop()!) })
    }
    const body = JSON.parse(String(init?.body)) as Call['body']
    calls.push({ url: u, body })
    // The core answers the settings it used: those sent, or its defaults.
    const out = reply.status === 200 ? { settings: body.settings ?? defaults, ...(reply.body as object) } : reply.body
    return new Response(JSON.stringify(out), { status: reply.status })
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ applyLocal: realApply, askAgent: realAsk, confirm: null })
  resetEffectCatalog()
})

/** Changes an item in the shown sequence, as an applied edit would. */
function patchItem(id: string, patch: Record<string, unknown>) {
  const st = useStudio.getState()
  const seq = st.sequences.get(st.currentSequence!)!
  const tracks = seq.tracks.map((t) => ({ ...t, items: t.items.map((i) => (i.id === id ? ({ ...i, ...patch } as Item) : i)) }))
  act(() => useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks }]]) }))
}
const lastOp = () => applied.at(-1)?.[0] as { op: string; item: string; patch: { effects: PresetEffect[] }; expect: number }
const field = (id: string) => screen.getByTestId(`prop-${id}-field`) as HTMLInputElement
const effects = () => screen.getByRole('region', { name: 'Effects' })

const SHAKE: PresetEffect = {
  id: 'e1',
  effect: 'shake',
  on: true,
  settings: { at: 60, length: 15, strength: 20, speed: 12, seed: 1 },
  channels: { x: [{ f: 60, v: 0 }, { f: 75, v: 0 }], y: [{ f: 60, v: 0 }, { f: 75, v: 0 }] },
}
const FLASH: PresetEffect = {
  id: 'e2',
  effect: 'flash',
  on: true,
  settings: { at: 90, length: 9, strength: 1, color: '#ffffff' },
  channels: { wash: [{ f: 89, v: 0, ease: 'hold' }, { f: 90, v: 1, ease: 'out' }, { f: 99, v: 0 }] },
}

describe('Effects list', () => {
  it('add effect puts a shake at the playhead', async () => {
    render(<PropertiesPanel />)
    expect(within(effects()).queryAllByRole('listitem')).toHaveLength(0)
    fireEvent.click(within(effects()).getByRole('button', { name: 'Add effect' }))
    const menu = screen.getByRole('menu', { name: 'Add effect' })
    // Built in (presets and built-in pages, by title), Kept, In this project (not the copy of a built-in, not one
    // whose header has an error), then Make with agent.
    await waitFor(() => expect(within(menu).getAllByRole('menuitem').map((b) => b.textContent)).toEqual(['Flash', 'Glitch', 'Push-in', 'Shake', 'Vignette', 'Zoom punch', 'Soft glow', 'Ripple', 'Make with agent']))
    expect([...menu.querySelectorAll('.menu-heading')].map((h) => h.textContent)).toEqual(['Built in', 'Kept', 'In this project'])
    fireEvent.click(within(menu).getByRole('menuitem', { name: 'Shake' }))
    await waitFor(() => expect(applied).toHaveLength(1))
    // The core starts it from its defaults at the playhead's key frame (source frame 80), and says what they are.
    expect(calls).toEqual([{ url: '/api/presets/channels', body: { effect: 'shake', at: 80, fps: 30 } }])
    const op = lastOp()
    expect(op).toMatchObject({ op: 'setItem', item: 'clipB', expect: 1 })
    expect(op.patch.effects).toHaveLength(1)
    const fx = op.patch.effects[0]!
    // One prefix with the agent's add_effect (ovs-tools): fx.
    expect(fx.id).toMatch(/^fx[0-9a-z]{8}$/)
    expect(fx).toEqual({ id: fx.id, effect: 'shake', on: true, settings: { at: 80, length: 15, strength: 20, speed: 12, seed: 1 }, channels: { x: [{ f: 80, v: 0 }], y: [{ f: 80, v: 0 }] } })
  })

  it('a new effect goes after the others; one added off the clip starts at its nearest edge', async () => {
    patchItem('clipB', { effects: [SHAKE] })
    useStudio.setState({ playhead: 20 })
    defaults = { at: 30, length: 9, strength: 1, color: '#ffffff' }
    render(<PropertiesPanel />)
    fireEvent.click(within(effects()).getByRole('button', { name: 'Add effect' }))
    fireEvent.click(screen.getByRole('menuitem', { name: 'Flash' }))
    await waitFor(() => expect(applied).toHaveLength(1))
    expect(calls[0]!.body).toEqual({ effect: 'flash', at: 30, fps: 30 })
    expect(lastOp().patch.effects.map((e) => e.effect)).toEqual(['shake', 'flash'])
    expect(lastOp().patch.effects[1]!.settings).toEqual({ at: 30, length: 9, strength: 1, color: '#ffffff' })
  })

  it('Add effect sits in the Effects header, before the list, so it is reached without scrolling past the effects', () => {
    patchItem('clipB', { effects: [SHAKE, FLASH] })
    render(<PropertiesPanel />)
    const head = within(effects()).getByRole('heading', { name: 'Effects' }).parentElement!
    expect(head.classList.contains('props-section-head')).toBe(true)
    const add = within(head).getByRole('button', { name: 'Add effect' })
    expect(within(effects()).getAllByRole('button', { name: 'Add effect' })).toHaveLength(1)
    // Before the first card in the page's order.
    const first = within(effects()).getAllByRole('listitem')[0]!
    expect(add.compareDocumentPosition(first) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
  })

  it('shows each effect in order with its settings', () => {
    patchItem('clipB', { effects: [SHAKE, FLASH] })
    render(<PropertiesPanel />)
    const rows = within(effects()).getAllByRole('listitem')
    expect(rows.map((r) => within(r).getByRole('heading').textContent)).toEqual(['Shake', 'Flash'])
    expect(field('e1-strength').value).toBe('20')
    expect(field('e1-speed').value).toBe('12')
    expect(field('e1-length').value).toBe('0.50')
    expect(field('e2-strength').value).toBe('100')
    expect(screen.queryByTestId('prop-e2-speed-field')).toBeNull()
    expect((within(rows[1]!).getByLabelText('Colour') as HTMLInputElement).value).toBe('#ffffff')
    expect(within(rows[0]!).queryByLabelText('Colour')).toBeNull()
    // Where it starts, on the timeline (key frame 60 is timeline frame 130).
    expect(within(rows[0]!).getByRole('button', { name: /^Starts at/ }).textContent).toContain('00:00:04:10')
  })

  it('changing strength asks for new channels and sends one edit', async () => {
    patchItem('clipB', { effects: [SHAKE, FLASH] })
    render(<PropertiesPanel />)
    reply = { status: 200, body: { channels: { x: [{ f: 60, v: 1 }], y: [{ f: 60, v: 2 }] } } }
    fireEvent.change(field('e1-strength'), { target: { value: '40' } })
    fireEvent.keyDown(field('e1-strength'), { key: 'Enter' })
    // Shown at once, while the core works out the keys.
    expect(field('e1-strength').value).toBe('40')
    await waitFor(() => expect(applied).toHaveLength(1))
    expect(calls).toEqual([{ url: '/api/presets/channels', body: { effect: 'shake', settings: { ...SHAKE.settings, strength: 40 }, fps: 30 } }])
    expect(lastOp().patch.effects).toEqual([{ ...SHAKE, settings: { ...SHAKE.settings, strength: 40 }, channels: { x: [{ f: 60, v: 1 }], y: [{ f: 60, v: 2 }] } }, FLASH])
    expect(lastOp().expect).toBe(1)
  })

  it('settings in their own units: percent, seconds, colour', async () => {
    patchItem('clipB', { effects: [SHAKE, FLASH] })
    render(<PropertiesPanel />)
    fireEvent.change(field('e2-strength'), { target: { value: '50' } })
    fireEvent.keyDown(field('e2-strength'), { key: 'Enter' })
    await waitFor(() => expect(applied).toHaveLength(1))
    expect(calls.at(-1)!.body.settings).toEqual({ ...FLASH.settings, strength: 0.5 })
    // Seconds become whole frames.
    fireEvent.change(field('e1-length'), { target: { value: '1.01' } })
    fireEvent.keyDown(field('e1-length'), { key: 'Enter' })
    await waitFor(() => expect(applied).toHaveLength(2))
    expect(calls.at(-1)!.body.settings).toEqual({ ...SHAKE.settings, length: 30 })
    // A colour is sent once it is chosen.
    const colour = within(within(effects()).getAllByRole('listitem')[1]!).getByLabelText('Colour')
    fireEvent.change(colour, { target: { value: '#ff0000' } })
    await waitFor(() => expect(applied).toHaveLength(3))
    expect(calls.at(-1)!.body.settings).toEqual({ ...FLASH.settings, color: '#ff0000' })
    // The same value again changes nothing.
    fireEvent.change(field('e1-speed'), { target: { value: '12' } })
    fireEvent.keyDown(field('e1-speed'), { key: 'Enter' })
    expect(calls).toHaveLength(3)
  })

  it('a slower answer for an older change is dropped', async () => {
    patchItem('clipB', { effects: [SHAKE] })
    render(<PropertiesPanel />)
    const answers: ((r: Response) => void)[] = []
    vi.stubGlobal('fetch', (url: string, init?: RequestInit) => {
      calls.push({ url: String(url), body: JSON.parse(String(init?.body)) })
      return new Promise<Response>((resolve) => answers.push(resolve))
    })
    fireEvent.change(field('e1-strength'), { target: { value: '30' } })
    fireEvent.keyDown(field('e1-strength'), { key: 'Enter' })
    fireEvent.change(field('e1-strength'), { target: { value: '40' } })
    fireEvent.keyDown(field('e1-strength'), { key: 'Enter' })
    expect(calls).toHaveLength(2)
    const answer = (n: number) => new Response(JSON.stringify({ channels: { x: [{ f: 60, v: n }] } }), { status: 200 })
    await act(async () => answers[1]!(answer(40)))
    await waitFor(() => expect(applied).toHaveLength(1))
    await act(async () => answers[0]!(answer(30)))
    await new Promise((r) => setTimeout(r, 0))
    expect(applied).toHaveLength(1)
    expect(lastOp().patch.effects[0]!.settings.strength).toBe(40)
  })

  it('an old answer that comes after the panel was opened again is dropped too', async () => {
    patchItem('clipB', { effects: [SHAKE] })
    const answers: ((r: Response) => void)[] = []
    vi.stubGlobal('fetch', (url: string, init?: RequestInit) => {
      calls.push({ url: String(url), body: JSON.parse(String(init?.body)) })
      return new Promise<Response>((resolve) => answers.push(resolve))
    })
    render(<PropertiesPanel />)
    fireEvent.change(field('e1-strength'), { target: { value: '30' } })
    fireEvent.keyDown(field('e1-strength'), { key: 'Enter' })
    // Another clip is chosen and this one again: a new panel.
    cleanup()
    render(<PropertiesPanel />)
    fireEvent.change(field('e1-strength'), { target: { value: '40' } })
    fireEvent.keyDown(field('e1-strength'), { key: 'Enter' })
    expect(calls).toHaveLength(2)
    const answer = (n: number) => new Response(JSON.stringify({ settings: { ...SHAKE.settings, strength: n }, channels: { x: [{ f: 60, v: n }] } }), { status: 200 })
    await act(async () => answers[1]!(answer(40)))
    await waitFor(() => expect(applied).toHaveLength(1))
    await act(async () => answers[0]!(answer(30)))
    await new Promise((r) => setTimeout(r, 0))
    expect(applied).toHaveLength(1)
    expect(lastOp().patch.effects[0]!.settings.strength).toBe(40)
  })

  it('the strength and speed limits are the generator\'s (presets.rs)', () => {
    const dir = dirname(fileURLToPath(import.meta.url))
    const rs = readFileSync(join(dir, '../../../crates/ovs-project/src/presets.rs'), 'utf8')
    const arms = [...rs.matchAll(/PresetKind::(\w+) => \{([\s\S]*?)(?=PresetKind::\w+ => \{|$)/g)].filter((a) => a[2]!.includes('in_range('))
    const camel = (k: string) => k[0]!.toLowerCase() + k.slice(1)
    const range = (body: string, what: string) => {
      const m = body.match(new RegExp(`in_range\\(\\s*kind,\\s*"${what}",\\s*\\w+,\\s*(-?[\\d.]+),\\s*(-?[\\d.]+)`))
      return m ? [Number(m[1]), Number(m[2])] : null
    }
    const seen: string[] = []
    for (const [, kind, body] of arms) {
      const k = camel(kind!) as keyof typeof STRENGTH_LIMITS
      const lim = STRENGTH_LIMITS[k]
      const factor = lim.factor ?? 1
      expect([lim.min / factor, lim.max / factor], k).toEqual(range(body!, 'strength'))
      const speed = range(body!, 'speed')
      if (speed) expect([SPEED_LIMITS.min, SPEED_LIMITS.max], k).toEqual(speed)
      seen.push(k)
    }
    expect(seen.sort()).toEqual(Object.keys(STRENGTH_LIMITS).sort())
    expect(rs).toMatch(new RegExp(`const DEFAULT_SPEED: f64 = ${SPEED_LIMITS.unset}\\.0;`))
  })

  it('what the core refuses is said plainly and nothing changes', async () => {
    patchItem('clipB', { effects: [SHAKE] })
    render(<PropertiesPanel />)
    reply = { status: 400, body: { error: { code: 'Invalid', message: 'shake: length must be at most 4 hours (432000 frames at 30 fps), not 450000 frames.' } } }
    fireEvent.change(field('e1-length'), { target: { value: '15000' } })
    fireEvent.keyDown(field('e1-length'), { key: 'Enter' })
    await waitFor(() => expect(useStudio.getState().toast).toBe(`Could not change the effect. ${en.errors.invalid}`))
    expect(technicalOf(useStudio.getState().toast!)).toContain('at most 4 hours')
    expect(applied).toEqual([])
    // The field goes back to what is stored.
    expect(field('e1-length').value).toBe('0.50')
  })

  it('switching off sends on: false', () => {
    patchItem('clipB', { effects: [SHAKE, FLASH] })
    render(<PropertiesPanel />)
    const on = screen.getByRole('switch', { name: 'Shake on' }) as HTMLInputElement
    expect(on.checked).toBe(true)
    fireEvent.click(on)
    expect(calls).toEqual([])
    expect(lastOp().patch.effects).toEqual([{ ...SHAKE, on: false }, FLASH])
  })

  it('remove and reorder send the new list', () => {
    patchItem('clipB', { effects: [SHAKE, FLASH] })
    render(<PropertiesPanel />)
    fireEvent.click(screen.getByRole('button', { name: 'Remove effect: Shake' }))
    expect(lastOp().patch.effects).toEqual([FLASH])
    // Drag the flash onto the shake: it goes first.
    const rows = within(effects()).getAllByRole('listitem')
    fireEvent.dragStart(within(rows[1]!).getByRole('button', { name: /^Move Flash/ }))
    fireEvent.dragOver(rows[0]!)
    fireEvent.drop(rows[0]!)
    expect(lastOp().patch.effects).toEqual([FLASH, SHAKE])
    // The arrow keys on the handle move it too.
    fireEvent.keyDown(within(rows[0]!).getByRole('button', { name: /^Move Shake/ }), { key: 'ArrowDown' })
    expect(lastOp().patch.effects).toEqual([FLASH, SHAKE])
    // Nothing moves past the ends.
    const before = applied.length
    fireEvent.keyDown(within(rows[0]!).getByRole('button', { name: /^Move Shake/ }), { key: 'ArrowUp' })
    expect(applied).toHaveLength(before)
    expect(calls).toEqual([])
  })

  it('move to playhead starts the effect where the playhead is', async () => {
    patchItem('clipB', { effects: [SHAKE] })
    render(<PropertiesPanel />)
    fireEvent.click(screen.getByRole('button', { name: 'Move here' }))
    await waitFor(() => expect(applied).toHaveLength(1))
    expect(calls[0]!.body.settings).toEqual({ ...SHAKE.settings, at: 80 })
    // Off the clip, or already there: nothing to do.
    cleanup()
    patchItem('clipB', { effects: [{ ...SHAKE, settings: { ...SHAKE.settings, at: 80 } }] })
    render(<PropertiesPanel />)
    expect((screen.getByRole('button', { name: 'Move here' }) as HTMLButtonElement).disabled).toBe(true)
    cleanup()
    useStudio.setState({ playhead: 20 })
    render(<PropertiesPanel />)
    expect((screen.getByRole('button', { name: 'Move here' }) as HTMLButtonElement).disabled).toBe(true)
    // The start time jumps the playhead there.
    fireEvent.click(screen.getByRole('button', { name: /^Starts at/ }))
    expect(useStudio.getState().playhead).toBe(150)
  })

  it('on a clip with speed, the start time goes through its map; a start the clip never shows has none', () => {
    // clipB at 2x: source 30.. at timeline 100, source 60 at frame 115.
    patchItem('clipB', { speed: 2, speedFrom: 30, duration: 150, out: 329, effects: [SHAKE] })
    render(<PropertiesPanel />)
    const start = screen.getByRole('button', { name: /^Starts at/ })
    expect(start.textContent).toContain('00:00:03:25')
    fireEvent.click(start)
    expect(useStudio.getState().playhead).toBe(115)
    cleanup()
    // A start the clip never shows says on which side of the clip it is, and is no jump.
    patchItem('clipB', { effects: [{ ...SHAKE, settings: { ...SHAKE.settings, at: 10 } }] })
    render(<PropertiesPanel />)
    expect(screen.queryByRole('button', { name: /^Starts at/ })).toBeNull()
    expect(screen.getByText('Starts before the clip')).toBeTruthy()
    cleanup()
    patchItem('clipB', { effects: [{ ...SHAKE, settings: { ...SHAKE.settings, at: 400 } }] })
    render(<PropertiesPanel />)
    expect(screen.getByText('Starts after the clip')).toBeTruthy()
    cleanup()
    // Reversed (source 329 down to 30): a start past its range comes before it on the timeline.
    patchItem('clipB', { speed: -1, speedFrom: 330, duration: 300, out: 330 })
    render(<PropertiesPanel />)
    expect(screen.getByText('Starts before the clip')).toBeTruthy()
  })

  it('on a slowed clip, Move to playhead waits one frame before its start and at its end', () => {
    // clipB at 0.5x: timeline 100..699; frames 99 and 700 round to its end key times but are not on it.
    patchItem('clipB', { speed: 0.5, speedFrom: 30, duration: 600, effects: [SHAKE] })
    for (const [playhead, off] of [[99, true], [100, false], [700, true]] as const) {
      useStudio.setState({ playhead })
      render(<PropertiesPanel />)
      expect((screen.getByRole('button', { name: 'Move here' }) as HTMLButtonElement).disabled).toBe(off)
      cleanup()
    }
  })

  it('while an agent works, the list waits', () => {
    patchItem('clipB', { effects: [SHAKE] })
    useStudio.setState({ agentWork: { editing: [{ actor: 'Claude', runId: 'r1', description: 'Cut', sinceSec: 1 }], stopped: null } })
    render(<PropertiesPanel />)
    const list = effects()
    expect((within(list).getByRole('button', { name: 'Add effect' }) as HTMLButtonElement).disabled).toBe(true)
    expect((within(list).getByRole('switch') as HTMLInputElement).disabled).toBe(true)
    expect((within(list).getByRole('button', { name: 'Remove effect: Shake' }) as HTMLButtonElement).disabled).toBe(true)
    expect((within(list).getByRole('button', { name: /^Move Shake/ }) as HTMLButtonElement).disabled).toBe(true)
    expect((within(list).getByRole('button', { name: 'Move here' }) as HTMLButtonElement).disabled).toBe(true)
    expect(field('e1-strength').disabled).toBe(true)
  })

  it('only clips with a picture have effects', () => {
    useStudio.setState({ selection: ['scene1'] })
    render(<PropertiesPanel />)
    expect(screen.queryByRole('region', { name: 'Effects' })).toBeNull()
    cleanup()
    const st = useStudio.getState()
    useStudio.setState({ project: { ...st.project!, assets: { ...st.project!.assets, b: { ...st.project!.assets.b!, kind: 'audio' } } }, selection: ['clipB'] })
    render(<PropertiesPanel />)
    expect(screen.queryByRole('region', { name: 'Effects' })).toBeNull()
  })

  it('shows in Korean', () => {
    patchItem('clipB', { effects: [SHAKE, FLASH] })
    useStudio.setState({ lang: 'ko' })
    render(<PropertiesPanel />)
    const list = screen.getByRole('region', { name: '효과' })
    expect(within(list).getAllByRole('heading', { level: 4 }).map((h) => h.textContent)).toEqual(['흔들림', '플래시'])
    expect(within(list).getByRole('button', { name: '효과 추가' })).toBeTruthy()
  })
})

// Stage 3 (Task 15 of Open-VFX-Studio-dev plans/2026-12-18-effect-pages): page effects in the same list; Add effect
// lists built-in, kept and project effects (GET /api/effects) and "Make with agent".
describe('Page effects in the list', () => {
  const PAGE: PageEffect = { id: 'p1', effect: 'effects/물결.html', on: true, settings: {} }
  const openAdd = async () => {
    fireEvent.click(within(effects()).getByRole('button', { name: 'Add effect' }))
    const menu = screen.getByRole('menu', { name: 'Add effect' })
    await waitFor(() => within(menu).getByRole('menuitem', { name: 'Soft glow' }))
    return menu
  }

  it('shows a preset and a page in order, and drags them past each other in one edit', async () => {
    patchItem('clipB', { effects: [SHAKE, PAGE] })
    render(<PropertiesPanel />)
    await waitFor(() => expect(within(effects()).getAllByRole('listitem').map((r) => within(r).getByRole('heading').textContent)).toEqual(['Shake', 'Ripple']))
    const rows = within(effects()).getAllByRole('listitem')
    fireEvent.dragStart(within(rows[1]!).getByRole('button', { name: /^Move Ripple/ }))
    fireEvent.dragOver(rows[0]!)
    fireEvent.drop(rows[0]!)
    expect(applied).toHaveLength(1)
    expect(lastOp().patch.effects).toEqual([PAGE, SHAKE])
    // A page row switches and removes like a preset's.
    fireEvent.click(screen.getByRole('switch', { name: 'Ripple on' }))
    expect(lastOp().patch.effects).toEqual([SHAKE, { ...PAGE, on: false }])
    fireEvent.click(screen.getByRole('button', { name: 'Remove effect: Ripple' }))
    expect(lastOp().patch.effects).toEqual([SHAKE])
  })

  it('Add effect › a built-in page copies it in, then adds it with its header defaults in one edit', async () => {
    patchItem('clipB', { effects: [SHAKE] })
    render(<PropertiesPanel />)
    const menu = await openAdd()
    fireEvent.click(within(menu).getByRole('menuitem', { name: 'Vignette' }))
    await waitFor(() => expect(applied).toHaveLength(1))
    expect(others).toEqual([{ method: 'POST', url: '/api/effects/use', body: { use: 'builtin:vignette', actor: HUMAN } }])
    // No preset channels asked for.
    expect(calls).toEqual([])
    const added = lastOp().patch.effects
    expect(added[0]).toEqual(SHAKE)
    expect(added[1]!.id).toMatch(/^fx[0-9a-z]{8}$/)
    expect(added[1]).toEqual({ id: added[1]!.id, effect: 'effects/vignette.html', on: true, settings: { amount: 0.4, softness: 0.5, color: '#000000' } })
    expect(lastOp().expect).toBe(1)
  })

  it('kept and project effects are added the same way', async () => {
    render(<PropertiesPanel />)
    let menu = await openAdd()
    fireEvent.click(within(menu).getByRole('menuitem', { name: 'Soft glow' }))
    await waitFor(() => expect(applied).toHaveLength(1))
    expect(others.at(-1)).toEqual({ method: 'POST', url: '/api/effects/use', body: { use: 'kept:soft-glow', actor: HUMAN } })
    menu = await openAdd()
    fireEvent.click(within(menu).getByRole('menuitem', { name: 'Ripple' }))
    await waitFor(() => expect(applied).toHaveLength(2))
    expect(others.at(-1)!.body).toEqual({ use: 'effects/물결.html', actor: HUMAN })
    expect(lastOp().patch.effects.map((e) => e.effect)).toEqual(['effects/물결.html'])
  })

  it('what the core refuses when adding is said plainly and nothing changes', async () => {
    render(<PropertiesPanel />)
    const menu = await openAdd()
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ error: { code: 'Invalid', message: 'builtin:glitch: the page is not there' } }), { status: 400 }))
    fireEvent.click(within(menu).getByRole('menuitem', { name: 'Glitch' }))
    await waitFor(() => expect(useStudio.getState().toast).toBe(`Could not add the effect. ${en.errors.invalid}`))
    expect(applied).toEqual([])
  })

  it('"Make with agent" asks what it should be, and the request names the clip', async () => {
    // No agent can start here (no command): the request waits in the message box.
    useStudio.setState({ agentSettings: { agent: 'custom', talk: 'here', customCommand: null } as never })
    render(<PropertiesPanel />)
    const menu = await openAdd()
    const describe = within(menu).getByRole('menuitem', { name: 'Make with agent' })
    // After a line, at the end.
    expect(describe.previousElementSibling?.getAttribute('role')).toBe('separator')
    fireEvent.click(describe)
    const line = await screen.findByRole('textbox', { name: 'Tell the agent what it should do' })
    fireEvent.change(line, { target: { value: 'old film' } })
    fireEvent.submit(line.closest('form')!)
    await waitFor(() => expect(useStudio.getState().agentDraft).toBe('Make a new effect for the clip "한 글.mp4": old film'))
    expect(applied).toEqual([])
  })

  it('the list is read again when the effects change (an effects or effect event)', async () => {
    render(<PropertiesPanel />)
    await openAdd()
    const reads = () => gets.filter((g) => g === '/api/effects').length
    expect(reads()).toBe(1)
    catalog.kept.push(card('kept:spark', 'spark', 'Spark', { id: 'spark' }))
    act(() => void window.dispatchEvent(new Event(EFFECTS_EVENT)))
    await waitFor(() => expect(screen.getByRole('menuitem', { name: 'Spark' })).toBeTruthy())
    expect(reads()).toBe(2)
    // A file under effects/ written on disk (the watcher's effect event) reads it again too.
    catalog.project.push(card('effects/new.html', 'new', 'New one', { path: 'effects/new.html' }))
    act(() => useStudio.setState({ effectVersions: { 'effects/new.html': 'v1' } }))
    await waitFor(() => expect(screen.getByRole('menuitem', { name: 'New one' })).toBeTruthy())
    expect(reads()).toBe(3)
  })

  it('a kept effect is removed from its right-click menu, after the app asks', async () => {
    render(<PropertiesPanel />)
    const menu = await openAdd()
    fireEvent.contextMenu(within(menu).getByRole('menuitem', { name: 'Soft glow' }))
    const kept = screen.getByRole('menu', { name: 'Soft glow' })
    fireEvent.click(within(kept).getByRole('menuitem', { name: 'Remove from kept effects…' }))
    await waitFor(() => expect(useStudio.getState().confirm).not.toBeNull())
    expect(useStudio.getState().confirm!.text).toContain('Soft glow')
    expect(others).toEqual([])
    act(() => useStudio.getState().confirm!.resolve(true))
    await waitFor(() => expect(others).toEqual([{ method: 'DELETE', url: '/api/effects/kept/soft-glow', body: { actor: HUMAN } }]))
    expect(applied).toEqual([])
  })

  it('an edited copy of a built-in (no copyOf: its bytes differ) is listed under In this project', async () => {
    // The same name, title and settings as the built-in, edited in place.
    catalog.project[0] = { ...catalog.project[0], copyOf: undefined }
    render(<PropertiesPanel />)
    const menu = await openAdd()
    const items = [...menu.querySelectorAll('.menu-heading, [role=menuitem]')].map((e) => e.textContent)
    expect(items.slice(items.indexOf('In this project'))).toEqual(['In this project', 'Ripple', 'Vignette', 'Make with agent'])
    // Choosing it adds the project's own page.
    fireEvent.click(within(menu).getAllByRole('menuitem', { name: 'Vignette' }).at(-1)!)
    await waitFor(() => expect(applied).toHaveLength(1))
    expect(others.at(-1)!.body).toEqual({ use: 'effects/vignette.html', actor: HUMAN })
  })

  it('after another project opens, the last one\'s effects are never listed', async () => {
    useStudio.setState({ dir: 'C:/a' })
    render(<PropertiesPanel />)
    await openAdd()
    // The next project's list is slow to come.
    const held: (() => void)[] = []
    const release = () => held.forEach((r) => r())
    vi.stubGlobal('fetch', async (url: string) => {
      await new Promise<void>((r) => held.push(r))
      return new Response(JSON.stringify({ ...CATALOG, project: [] }), { status: url === '/api/effects' ? 200 : 404 })
    })
    act(() => void useStudio.setState({ dir: 'C:/b' }))
    fireEvent.click(within(effects()).getByRole('button', { name: 'Add effect' }))
    const menu = screen.getByRole('menu', { name: 'Add effect' })
    expect(within(menu).queryByRole('menuitem', { name: 'Ripple' })).toBeNull()
    expect(within(menu).queryByRole('menuitem', { name: 'Soft glow' })).toBeNull()
    expect(within(menu).getByRole('menuitem', { name: 'Loading effects…' }).getAttribute('aria-disabled')).toBe('true')
    await act(async () => release())
    await waitFor(() => within(menu).getByRole('menuitem', { name: 'Soft glow' }))
    expect(within(menu).queryByRole('menuitem', { name: 'Ripple' })).toBeNull()
  })

  it('the menus open from the keyboard too: Shift+F10 or the menu key on a card, and on a kept effect', async () => {
    patchItem('clipB', { effects: [{ ...PAGE, effect: 'effects/vignette.html' }] })
    render(<PropertiesPanel />)
    const grip = await waitFor(() => screen.getByRole('button', { name: /^Move Vignette/ }))
    grip.focus()
    fireEvent.keyDown(grip, { key: 'F10', shiftKey: true })
    let m = screen.getByRole('menu', { name: 'More for Vignette' })
    expect(document.activeElement).toBe(within(m).getByRole('menuitem', { name: 'Keep for every project' }))
    // Escape gives focus back to where it was.
    fireEvent.keyDown(m, { key: 'Escape' })
    await waitFor(() => expect(screen.queryByRole('menu', { name: 'More for Vignette' })).toBeNull())
    expect(document.activeElement).toBe(grip)
    fireEvent.keyDown(screen.getByRole('switch', { name: 'Vignette on' }), { key: 'ContextMenu' })
    m = screen.getByRole('menu', { name: 'More for Vignette' })
    fireEvent.keyDown(m, { key: 'Escape' })
    await waitFor(() => expect(screen.queryByRole('menu', { name: 'More for Vignette' })).toBeNull())
    // A preset's card has no menu.
    cleanup()
    patchItem('clipB', { effects: [SHAKE] })
    render(<PropertiesPanel />)
    fireEvent.keyDown(screen.getByRole('button', { name: /^Move Shake/ }), { key: 'F10', shiftKey: true })
    expect(screen.queryByRole('menu')).toBeNull()
    // A kept effect in Add effect: its own menu, the Add menu closed.
    const add = await openAdd()
    const kept = within(add).getByRole('menuitem', { name: 'Soft glow' })
    kept.focus()
    fireEvent.keyDown(kept, { key: 'F10', shiftKey: true })
    expect(screen.queryByRole('menu', { name: 'Add effect' })).toBeNull()
    const own = screen.getByRole('menu', { name: 'Soft glow' })
    expect(document.activeElement).toBe(within(own).getByRole('menuitem', { name: 'Remove from kept effects…' }))
    fireEvent.keyDown(own, { key: 'Escape' })
    await openAdd()
    fireEvent.keyDown(within(screen.getByRole('menu', { name: 'Add effect' })).getByRole('menuitem', { name: 'Soft glow' }), { key: 'ContextMenu' })
    expect(screen.getByRole('menu', { name: 'Soft glow' })).toBeTruthy()
  })

  it("a page row's menu keeps it for every project", async () => {
    patchItem('clipB', { effects: [{ ...PAGE, effect: 'effects/vignette.html' }] })
    render(<PropertiesPanel />)
    await waitFor(() => screen.getByRole('button', { name: 'More for Vignette' }))
    fireEvent.click(screen.getByRole('button', { name: 'More for Vignette' }))
    fireEvent.click(within(screen.getByRole('menu', { name: 'More for Vignette' })).getByRole('menuitem', { name: 'Keep for every project' }))
    await waitFor(() => expect(useStudio.getState().toast).toBe('Kept for every project: Vignette'))
    expect(others).toEqual([{ method: 'POST', url: '/api/effects/keep', body: { path: 'effects/vignette.html', actor: HUMAN } }])
    // Presets have no such menu.
    cleanup()
    patchItem('clipB', { effects: [SHAKE] })
    render(<PropertiesPanel />)
    expect(screen.queryByRole('button', { name: /^More for/ })).toBeNull()
  })

  it('a page whose file is missing, or whose header fails, shows its path and why under it', async () => {
    patchItem('clipB', { effects: [{ ...PAGE, effect: 'effects/gone.html' }, { ...PAGE, id: 'p2', effect: 'effects/broken.html' }] })
    render(<PropertiesPanel />)
    await waitFor(() => expect(screen.getByText('Effect page not found')).toBeTruthy())
    const [gone, broken] = within(effects()).getAllByRole('listitem')
    expect(within(gone!).getByRole('heading').textContent).toBe('gone')
    expect(within(gone!).getByText('effects/gone.html')).toBeTruthy()
    expect(within(broken!).getByText('Effect page has an error')).toBeTruthy()
    expect(within(broken!).getByText('effects/broken.html')).toBeTruthy()
    expect(within(broken!).getByText('Effect page has an error').closest('[title]')!.getAttribute('title')).toBe('the first line is not an ovs-effect header')
    // Neither has settings rows.
    expect(within(gone!).queryAllByRole('group')).toEqual([])
  })

  it('a page card keeps room for its settings while the effects are read: the last known rows, else one', async () => {
    patchItem('clipB', { effects: [{ ...PAGE, effect: 'effects/vignette.html' }] })
    const held = () => {
      let release!: () => void
      const gate = new Promise<void>((r) => (release = r))
      const real = globalThis.fetch
      vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
        if (String(url) === '/api/effects') await gate
        return real(url, init)
      })
      return () => release()
    }
    const placeholders = () => within(effects()).getByRole('listitem').querySelectorAll('.fx-row-placeholder')
    // Never read yet: one row's room.
    let release = held()
    const r = render(<PropertiesPanel />)
    expect(placeholders()).toHaveLength(1)
    release()
    await waitFor(() => expect(screen.getByText('Amount')).toBeTruthy())
    expect(placeholders()).toHaveLength(0)
    r.unmount()
    // Read again later (another project's catalog first): the vignette's three rows are kept.
    resetEffectCatalog()
    release = held()
    render(<PropertiesPanel />)
    expect(placeholders()).toHaveLength(3)
    for (const ph of placeholders()) expect(ph.getAttribute('aria-hidden')).toBe('true')
    release()
    await waitFor(() => expect(screen.getByText('Amount')).toBeTruthy())
    expect(placeholders()).toHaveLength(0)
  })

  it('shows in Korean', async () => {
    patchItem('clipB', { effects: [{ ...PAGE, effect: 'effects/vignette.html' }] })
    useStudio.setState({ lang: 'ko' })
    render(<PropertiesPanel />)
    const list = screen.getByRole('region', { name: '효과' })
    await waitFor(() => expect(within(list).getByRole('heading', { level: 4 }).textContent).toBe('비네트'))
    fireEvent.click(within(list).getByRole('button', { name: '효과 추가' }))
    const menu = screen.getByRole('menu', { name: '효과 추가' })
    await waitFor(() => within(menu).getByRole('menuitem', { name: '에이전트로 만들기' }))
    expect([...menu.querySelectorAll('.menu-heading')].map((h) => h.textContent)).toEqual(['기본 제공', '보관한 효과', '이 프로젝트'])
    expect(within(menu).getByRole('menuitem', { name: '비네트' })).toBeTruthy()
  })
})
