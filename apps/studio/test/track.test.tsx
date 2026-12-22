// Steady and Follow in the studio: what the preview asks for and plays, and the sections of the Video tab.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import type { Item } from '@ovs/project'
import { t } from '../src/i18n'
import { effectTiming, layersAt, madeMediaChanged, mediaTiming, speedKey, speedReady, steadyRequest, type PlayerLayer } from '../src/preview/player'
import { useStudio, type Job } from '../src/store'
import { SteadySection } from '../src/track/SteadySection'
import { buildFixture } from './fixtures'

const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
let asked: { url: string; body: Record<string, unknown> }[] = []
let answer: (url: string) => unknown = () => ({})

function put(id: string, patch: Record<string, unknown>) {
  const st = useStudio.getState()
  const seq = st.sequences.get(st.currentSequence!)!
  const tracks = seq.tracks.map((t) => ({ ...t, items: t.items.map((i) => (i.id === id ? ({ ...i, ...patch } as Item) : i)) }))
  useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks }]]) })
}
beforeEach(() => {
  asked = []
  answer = () => ({})
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    asked.push({ url: String(url), body: init?.body ? (JSON.parse(String(init.body)) as Record<string, unknown>) : {} })
    return new Response(JSON.stringify(answer(String(url))), { status: 200, headers: { 'content-type': 'application/json' } })
  })
  const fx = buildFixture()
  // clipB: start 100, in 30: frame 110 shows its source frame 40.
  useStudio.setState({ project: { ...fx.project, width: 1920, height: 1080 }, sequences: fx.sequences, currentSequence: fx.seqId, playhead: 110, selection: ['clipB'], jobs: [], lang: 'en', agentWork: { editing: [], stopped: null } })
  put('clipB', { transform: T })
  speedReady.clear()
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

type Video = Extract<PlayerLayer, { type: 'video' }>
const shown = (id: string): Video => layersAt(110).find((l): l is Video => l.itemId === id && l.type === 'video')!

describe('a steadied clip in the preview', () => {
  it('asks for a stretch on whole steps, so a small trim plays the same file, and counts from where that starts', () => {
    expect(steadyRequest(shown('clipB'))).toBeNull()
    put('clipB', { steady: { amount: 0.8, zoom: 1.12 } })
    const l = shown('clipB')
    expect(l.steady!.from).toBe(0)
    expect(l.steady!.to % 150).toBe(0)
    const q = steadyRequest(l)!
    expect(q).toBe(`/api/track/steadied?asset=${l.assetId}&from=0&to=${l.steady!.to}&amount=0.8&zoom=1.12`)
    const seq = useStudio.getState().sequences.get(useStudio.getState().currentSequence!)!
    const c = seq.tracks.flatMap((x) => x.items).find((i) => i.id === 'clipB') as Extract<Item, { type: 'clip' }>
    put('clipB', { in: c.in + 5, start: c.start + 5 })
    expect(steadyRequest(shown('clipB'))).toBe(q)
    const from: Video = { ...l, steady: { ...l.steady!, from: 30 } }
    expect(mediaTiming(from, 'steadied', 30)).toEqual({ at: l.mediaSec - 1, play: l.playSec - 1, clock: { base: 1, sign: 1 }, stepped: false })
  })

  it('a page effect takes its picture from the steadied file once it is made, from the clip itself until then', () => {
    put('clipB', { steady: { amount: 1, zoom: 1.1 }, effects: [{ id: 'fx1', effect: 'effects/a.html', on: true, settings: {} }] })
    const l = shown('clipB')
    expect(l.effectSource).toEqual({ kind: 'bitmap' })
    speedReady.set(speedKey(steadyRequest(l)!, l.steady!.version), 'cache/steady/a.mp4')
    madeMediaChanged()
    const now = shown('clipB')
    expect(now.effectSource).toEqual({ kind: 'video', path: 'cache/steady/a.mp4' })
    expect(effectTiming(now, 30)).toEqual(mediaTiming(now, 'steadied', 30))
  })
})

describe('the Steady section', () => {
  it('starts the measuring, shows how far it is, and can stop it', async () => {
    const job = { id: 'j1', kind: 'steady', state: 'running', progress: 0.4, label: '' } as unknown as Job
    answer = (u) => (u.endsWith('/steady') ? { job } : {})
    render(<SteadySection />)
    fireEvent.click(screen.getByRole('button', { name: 'Steady' }))
    await waitFor(() => expect(asked).toHaveLength(1))
    expect(asked[0]).toMatchObject({ url: '/api/track/steady', body: { item: 'clipB', amount: 1, actor: { kind: 'human' } } })
    await waitFor(() => expect(screen.getByRole('button', { name: 'Steady' }).hasAttribute('disabled')).toBe(false))
    useStudio.setState({ jobs: [job] })
    await waitFor(() => expect(screen.getByRole('status').textContent).toBe(t().track.steady.measuring('40%')))
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    await waitFor(() => expect(asked.at(-1)!.url).toBe('/api/jobs/j1/cancel'))
  })

  it('a steadied clip: the amount, how much it is enlarged, and Remove', async () => {
    put('clipB', { steady: { amount: 1, zoom: 1.084 } })
    render(<SteadySection />)
    expect(screen.getByText(/Enlarged by 8%/)).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Remove' }))
    await waitFor(() => expect(asked).toHaveLength(1))
    expect(asked[0]!.body).toMatchObject({ item: 'clipB', amount: null })
  })
})
