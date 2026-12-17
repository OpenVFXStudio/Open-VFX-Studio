// The Effects section of the Properties section (stage 1 of Open-VFX-Studio-dev
// specs/2026-12-17-effects-keyframes-speed-design.md): the built-in presets in one list, their settings as controls,
// and Add effect. Channels always come from the core (POST /api/presets/channels); each gesture is one setItem.
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import type { Item, Op, PresetEffect } from '@ovs/project'
import { SPEED_LIMITS, STRENGTH_LIMITS } from '../src/panels/EffectsList'
import { PropertiesPanel } from '../src/panels/PropertiesPanel'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

type Call = { url: string; body: { effect: string; settings?: Record<string, unknown>; at?: number; fps: number } }
let applied: Op[][] = []
let calls: Call[] = []
/** What the core answers next: channels, or an error. */
let reply: { status: number; body: unknown } = { status: 200, body: { channels: { x: [{ f: 80, v: 0 }], y: [{ f: 80, v: 0 }] } } }
/** The defaults the core answers with when the studio adds an effect (no settings sent). */
let defaults: Record<string, unknown> = { at: 80, length: 15, strength: 20, speed: 12, seed: 1 }
const realApply = useStudio.getState().applyLocal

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
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    const body = JSON.parse(String(init?.body)) as Call['body']
    calls.push({ url: String(url), body })
    // The core answers the settings it used: those sent, or its defaults.
    const out = reply.status === 200 ? { settings: body.settings ?? defaults, ...(reply.body as object) } : reply.body
    return new Response(JSON.stringify(out), { status: reply.status })
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ applyLocal: realApply })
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
    expect(within(menu).getAllByRole('menuitem').map((b) => b.textContent)).toEqual(['Shake', 'Zoom punch', 'Push-in', 'Flash'])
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
    expect(within(rows[0]!).getByRole('button', { name: /^Starts at/ }).textContent).toContain('(f130)')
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
    await waitFor(() => expect(useStudio.getState().toast).toBe('Could not change the effect: shake: length must be at most 4 hours (432000 frames at 30 fps), not 450000 frames.'))
    expect(applied).toEqual([])
    // The field goes back to what is stored.
    expect(field('e1-length').value).toBe('0.50')
  })

  it('switching off sends on: false', () => {
    patchItem('clipB', { effects: [SHAKE, FLASH] })
    render(<PropertiesPanel />)
    const on = screen.getByRole('checkbox', { name: 'Shake on' }) as HTMLInputElement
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
    fireEvent.click(screen.getByRole('button', { name: 'Move to playhead' }))
    await waitFor(() => expect(applied).toHaveLength(1))
    expect(calls[0]!.body.settings).toEqual({ ...SHAKE.settings, at: 80 })
    // Off the clip, or already there: nothing to do.
    cleanup()
    patchItem('clipB', { effects: [{ ...SHAKE, settings: { ...SHAKE.settings, at: 80 } }] })
    render(<PropertiesPanel />)
    expect((screen.getByRole('button', { name: 'Move to playhead' }) as HTMLButtonElement).disabled).toBe(true)
    cleanup()
    useStudio.setState({ playhead: 20 })
    render(<PropertiesPanel />)
    expect((screen.getByRole('button', { name: 'Move to playhead' }) as HTMLButtonElement).disabled).toBe(true)
    // The start time jumps the playhead there.
    fireEvent.click(screen.getByRole('button', { name: /^Starts at/ }))
    expect(useStudio.getState().playhead).toBe(150)
  })

  it('on a clip with speed, the start time goes through its map; a start the clip never shows has none', () => {
    // clipB at 2x: source 30.. at timeline 100, source 60 at frame 115.
    patchItem('clipB', { speed: 2, speedFrom: 30, duration: 150, out: 329, effects: [SHAKE] })
    render(<PropertiesPanel />)
    const start = screen.getByRole('button', { name: /^Starts at/ })
    expect(start.textContent).toContain('(f115)')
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
      expect((screen.getByRole('button', { name: 'Move to playhead' }) as HTMLButtonElement).disabled).toBe(off)
      cleanup()
    }
  })

  it('while an agent works, the list waits', () => {
    patchItem('clipB', { effects: [SHAKE] })
    useStudio.setState({ agentWork: { editing: [{ actor: 'Claude', runId: 'r1', description: 'Cut', sinceSec: 1 }], stopped: null } })
    render(<PropertiesPanel />)
    const list = effects()
    expect((within(list).getByRole('button', { name: 'Add effect' }) as HTMLButtonElement).disabled).toBe(true)
    expect((within(list).getByRole('checkbox') as HTMLInputElement).disabled).toBe(true)
    expect((within(list).getByRole('button', { name: 'Remove effect: Shake' }) as HTMLButtonElement).disabled).toBe(true)
    expect((within(list).getByRole('button', { name: /^Move Shake/ }) as HTMLButtonElement).disabled).toBe(true)
    expect((within(list).getByRole('button', { name: 'Move to playhead' }) as HTMLButtonElement).disabled).toBe(true)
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
