// Follow in the studio: the two tools, pointing on the preview, and what is said when it ends.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import type { Item } from '@ovs/project'
import { t } from '../src/i18n'
import { NeedsModelCard } from '../src/needs/NeedsModel'
import { forgetModels } from '../src/needs/state'
import { jobFailure } from '../src/panels/JobFailure'
import { useStudio, type Job } from '../src/store'
import { outcome, useFollow } from '../src/track/follow'
import { FollowPoint } from '../src/track/FollowPoint'
import { FollowSection, FollowTools } from '../src/track/FollowTools'
import { buildFixture } from './fixtures'

// jsdom has no PointerEvent: a mouse event stands in for it.
;(globalThis as { PointerEvent?: unknown }).PointerEvent ??= MouseEvent

let asked: { url: string; body: Record<string, unknown> }[] = []
let models: unknown[] = []
let refuse: { code: string; message: string; item?: string } | null = null
const job = { id: 'f1', kind: 'follow', state: 'running', progress: 0.25, label: '' } as unknown as Job
const TRACKER = { id: 'trail', name: 'Trail', installed: true, capabilities: ['track-points'] }
const SAM = { id: 'sam', name: 'SAM', installed: true, capabilities: ['segment'] }

function put(id: string, patch: Record<string, unknown>) {
  const st = useStudio.getState()
  const seq = st.sequences.get(st.currentSequence!)!
  const tracks = seq.tracks.map((t) => ({ ...t, items: t.items.map((i) => (i.id === id ? ({ ...i, ...patch } as Item) : i)) }))
  useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks }]]) })
}
beforeEach(() => {
  asked = []
  models = []
  refuse = null
  forgetModels()
  useFollow.setState({ pointing: null, size: false, turn: false, jobs: {} })
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    if (init?.method === 'POST') asked.push({ url: String(url), body: init.body ? (JSON.parse(String(init.body)) as Record<string, unknown>) : {} })
    if (String(url) === '/api/track/follow') return refuse ? new Response(JSON.stringify({ error: refuse }), { status: 409 }) : new Response(JSON.stringify(job), { status: 200 })
    if (String(url) === '/api/models') return new Response(JSON.stringify({ gpu: null, models }), { status: 200 })
    return new Response(JSON.stringify({ cards: [] }), { status: 200 })
  })
  const fx = buildFixture()
  useStudio.setState({ project: { ...fx.project, width: 1920, height: 1080 }, sequences: fx.sequences, currentSequence: fx.seqId, playhead: 110, selection: ['clipB'], jobs: [], lang: 'en', toast: null, agentWork: { editing: [], stopped: null } })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const button = (name: string) => screen.getByRole('button', { name })
/** The preview's layer, 200 by 100 on the screen. */
function layer(): HTMLElement {
  const el = screen.getByTestId('follow-point')
  el.getBoundingClientRect = () => ({ left: 0, top: 0, width: 200, height: 100, right: 200, bottom: 100, x: 0, y: 0, toJSON: () => ({}) })
  return el
}

describe('Follow', () => {
  it('Follow area: a box dragged on the preview starts it, with what comes along', async () => {
    render(<><FollowSection /><FollowPoint /></>)
    expect(screen.queryByTestId('follow-point')).toBeNull()
    // Follow object stands first.
    const names = screen.getAllByRole('button').map((b) => b.textContent)
    expect(names.indexOf('Follow object')).toBeLessThan(names.indexOf('Follow area'))
    fireEvent.click(button('Size'))
    fireEvent.click(button('Follow area'))
    expect(button('Follow area').getAttribute('aria-pressed')).toBe('true')
    const el = layer()
    fireEvent.pointerDown(el, { button: 0, clientX: 20, clientY: 10 })
    fireEvent.pointerMove(el, { clientX: 60, clientY: 40 })
    fireEvent.pointerUp(el, { clientX: 60, clientY: 40 })
    await waitFor(() => expect(asked).toHaveLength(1))
    expect(asked[0]!.url).toBe('/api/track/follow')
    expect(asked[0]!.body).toMatchObject({ item: 'clipB', method: 'area', size: true, turn: false, atSec: 110 / 30, actor: { kind: 'human' } })
    const b = asked[0]!.body.box as { x: number; y: number; w: number; h: number }
    expect([b.x, b.y, b.w, b.h].map((v) => Math.round(v * 100) / 100)).toEqual([0.1, 0.1, 0.2, 0.3])
    expect(screen.queryByTestId('follow-point')).toBeNull()

    // While it runs: how far it is, and a way to stop it.
    act(() => useStudio.setState({ jobs: [job] }))
    await waitFor(() => expect(screen.getByRole('status').textContent).toBe(t().track.follow.following('25%')))
    fireEvent.click(button('Cancel'))
    await waitFor(() => expect(asked.at(-1)!.url).toBe('/api/jobs/f1/cancel'))
    // It ends: the second it was lost at is said, and which tool finds things again.
    act(() => useStudio.setState({ jobs: [{ ...job, state: 'done', result: { method: 'area', lost: { afterSec: 4.2 } } }] }))
    expect(useStudio.getState().toast).toBe('It was lost at 0:04. The part before that is kept. Follow object finds things again.')
  })

  it('a click points at one spot; Escape puts the tool down; another item does too', async () => {
    models = [TRACKER, SAM]
    render(<><FollowSection /><FollowPoint /></>)
    fireEvent.click(button('Follow area'))
    fireEvent.keyDown(window, { key: 'Escape' })
    expect(screen.queryByTestId('follow-point')).toBeNull()
    fireEvent.click(button('Follow object'))
    act(() => useStudio.setState({ selection: ['clipA'], playhead: 10 }))
    expect(useFollow.getState().pointing).toBeNull()
    act(() => useStudio.setState({ selection: ['clipB'], playhead: 110 }))
    await waitFor(() => expect(screen.queryByText('Needs model')).toBeNull())
    fireEvent.click(button('Follow object'))
    const el = layer()
    fireEvent.pointerDown(el, { button: 0, clientX: 50, clientY: 50 })
    fireEvent.pointerUp(el, { clientX: 51, clientY: 50 })
    await waitFor(() => expect(asked).toHaveLength(1))
    expect(asked[0]!.body).toMatchObject({ method: 'object', point: { x: 0.25, y: 0.5 } })
    expect(asked[0]!.body.box).toBeUndefined()
  })

  it('without a model Follow object opens the card, whose second button is Follow area; nothing is asked of the core', async () => {
    render(<><FollowSection /><NeedsModelCard /></>)
    expect(await screen.findByText('Needs model')).toBeTruthy()
    fireEvent.click(button('Follow object'))
    const card = await screen.findByRole('dialog')
    expect(card.textContent).toContain('Follow object needs a model')
    expect(asked).toEqual([])
    fireEvent.click([...card.querySelectorAll('button')].find((b) => b.textContent === 'Follow area')!)
    expect(useFollow.getState().pointing).toMatchObject({ method: 'area', target: { item: 'clipB' } })
  })

  it('the core names a missing model all the same: the card opens instead of an error', async () => {
    models = [TRACKER, SAM]
    refuse = { code: 'NeedsModel', message: 'no', item: 'sam' }
    render(<><FollowSection /><FollowPoint /><NeedsModelCard /></>)
    await waitFor(() => expect(screen.queryByText('Needs model')).toBeNull())
    fireEvent.click(button('Follow object'))
    const el = layer()
    fireEvent.pointerDown(el, { button: 0, clientX: 50, clientY: 50 })
    fireEvent.pointerUp(el, { clientX: 50, clientY: 50 })
    expect(await screen.findByRole('dialog')).toBeTruthy()
    expect(useStudio.getState().toast).toBeNull()
  })

  it('a drawn mask follows what is under it at once', async () => {
    put('clipB', { shapes: [{ id: 's1', kind: 'rect', x: 0, y: 0, w: 400, h: 300 }] })
    render(<FollowTools target={{ item: 'clipB', shape: 's1' }} />)
    fireEvent.click(button('Follow area'))
    await waitFor(() => expect(asked).toHaveLength(1))
    expect(asked[0]!.body).toMatchObject({ item: 'clipB', shape: 's1', method: 'area' })
    expect(asked[0]!.body.box).toBeUndefined()
    expect(useFollow.getState().pointing).toBeNull()
  })

  it('off the clip there is nothing to point at', () => {
    useStudio.setState({ playhead: 5 })
    render(<FollowSection />)
    expect(button('Follow area').hasAttribute('disabled')).toBe(true)
  })

  it('says how it ended in every case', () => {
    const w = t().track.follow
    const end = (state: string, more: Partial<Job> = {}) => outcome({ state, error: null, result: null, ...more })
    expect(end('done', { result: { method: 'area' } })).toBe(w.done)
    expect(end('done', { result: { method: 'object', lost: { beforeSec: 1, afterSec: 63 } } })).toBe(w.keptBetween('0:01', '1:03'))
    expect(end('done', { result: { method: 'area', lost: { beforeSec: 2 } } })).toBe(`${w.keptFrom('0:02')} ${w.objectFinds}`)
    expect(end('failed', { errorCode: 'NothingToHold' })).toBe(w.failed.NothingToHold)
    expect(end('failed', { errorCode: 'Odd' })).toBe(w.notDone)
    expect(end('cancelled')).toBeNull()
    // The Jobs panel says the same, with the core's own text behind Details.
    expect(jobFailure({ kind: 'follow', state: 'failed', error: 'raw', errorCode: 'LostAtOnce', result: null }, t(), false)).toEqual({ say: w.failed.LostAtOnce, log: 'raw' })
  })
})
