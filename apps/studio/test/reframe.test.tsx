// Reframe in the studio: the section, pointing on the file's whole picture, what is said at the end, and the button after
// "Duplicate as".
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import type { Item } from '@ovs/project'
import { t } from '../src/i18n'
import { NeedsModelCard } from '../src/needs/NeedsModel'
import { forgetModels } from '../src/needs/state'
import { jobFailure } from '../src/panels/JobFailure'
import { Toast } from '../src/panels/Layout'
import { useStudio, type Job } from '../src/store'
import { duplicateAs } from '../src/timeline/timelines'
import { reframed, useReframe } from '../src/track/reframe'
import { ReframePoint } from '../src/track/ReframePoint'
import { ReframeSection } from '../src/track/ReframeSection'
import { inspectedOf } from '../src/workspace/inspected'
import { INSPECTOR } from '../src/workspace/panels'
import { SHAPES } from '../src/workspace/projectSize'
import { Thumb } from '../src/panels/MediaPanel'
import { describeAsset } from '../src/media'
import { useTiles } from '../src/shownSize'
import { buildFixture } from './fixtures'

// jsdom has no PointerEvent: a mouse event stands in for it.
;(globalThis as { PointerEvent?: unknown }).PointerEvent ??= MouseEvent

let asked: { url: string; body: Record<string, unknown> }[] = []
let models: unknown[] = []
let refuse: { code: string; message: string; item?: string } | null = null
const job = { id: 'r1', kind: 'reframe', state: 'running', progress: 0.25, label: '', error: null } as unknown as Job
const DINO = { id: 'dino', name: 'DINO', installed: true, capabilities: ['detect'] }
const SAM = { id: 'sam', name: 'SAM', installed: true, capabilities: ['segment'] }

function put(id: string, patch: Record<string, unknown>) {
  const st = useStudio.getState()
  const seq = st.sequences.get(st.currentSequence!)!
  const tracks = seq.tracks.map((x) => ({ ...x, items: x.items.map((i) => (i.id === id ? ({ ...i, ...patch } as Item) : i)) }))
  useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks }]]) })
}
beforeEach(() => {
  asked = []
  models = [DINO, SAM]
  refuse = null
  forgetModels()
  useReframe.setState({ pointing: null, jobs: {} })
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    if (init?.method === 'POST') asked.push({ url: String(url), body: init.body ? (JSON.parse(String(init.body)) as Record<string, unknown>) : {} })
    const answer = (v: unknown, status = 200) => new Response(JSON.stringify(v), { status })
    if (String(url) === '/api/track/reframe') return refuse ? answer({ error: refuse }, 409) : answer(job)
    if (String(url) === '/api/timelines') return answer({ timeline: 'tall' })
    if (String(url) === '/api/models') return answer({ gpu: null, models })
    if (String(url) === '/api/session') return answer({ mediaToken: 'mt' })
    return answer({ cards: [] })
  })
  const fx = buildFixture()
  useStudio.setState({ project: { ...fx.project, width: 1080, height: 1920, assets: { ...fx.project.assets, b: { ...fx.project.assets.b!, width: 1920, height: 1080 } } }, sequences: fx.sequences, currentSequence: fx.seqId, playhead: 110, selection: ['clipB'], jobs: [], lang: 'en', toast: null, toastAbout: null, agentWork: { editing: [], stopped: null } })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const button = (name: string) => screen.getByRole('button', { name })
const seq = () => useStudio.getState().currentSequence
const toast = () => useStudio.getState().toast

describe('Reframe', () => {
  it('stands in the inspector for a clip whose picture has another shape than the frame', () => {
    const part = INSPECTOR.find((x) => x.id === 'reframe')!
    const shows = () => part.shows!(useStudio.getState())
    expect(inspectedOf(useStudio.getState())!.asset).toMatchObject({ width: 1920, height: 1080 })
    expect(shows()).toBe(true)
    useStudio.setState((s) => ({ project: { ...s.project!, width: 1920, height: 1080 } }))
    expect(shows()).toBe(false)
    put('clipB', { transform: { x: 0, y: 0, scale: 1.4, rotation: 0, opacity: 1 } })
    expect(shows()).toBe(true)
  })

  it('goes by the size a phone video is shown at, which its thumbnails tell', async () => {
    const part = INSPECTOR.find((x) => x.id === 'reframe')!
    const shows = () => part.shows!(useStudio.getState())
    // Stored 1920x1080 and shown 1080x1920, in a tall project: it fills the frame.
    const b = { ...useStudio.getState().project!.assets.b!, meta: { thumbs: 'cache/thumbs/b.jpg' } }
    useStudio.setState((s) => ({ project: { ...s.project!, assets: { ...s.project!.assets, b } } }))
    expect(shows()).toBe(true)
    expect(describeAsset(b, 30)).toContain('1920×1080')
    const other = globalThis.fetch
    vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => (String(url).includes('b.json') ? new Response(JSON.stringify({ sheets: ['b.jpg'], cols: 10, tileWidth: 160, tileHeight: 284 })) : other(url, init)))
    render(<Thumb asset={b} />)
    await waitFor(() => expect(shows()).toBe(false))
    expect(describeAsset(b, 30)).toContain('1080×1920')
    useStudio.setState((s) => ({ project: { ...s.project!, width: 1920, height: 1080 } }))
    expect(shows()).toBe(true)
    useTiles.setState({}, true)
  })

  it('Find person asks for this clip, says how far it is, and what did not fit; its button shows that shot whole', async () => {
    render(<><ReframeSection /><Toast /></>)
    await waitFor(() => expect(screen.queryByText('Needs model')).toBeNull())
    fireEvent.click(button('Find person'))
    await waitFor(() => expect(asked).toHaveLength(1))
    expect(asked[0]).toMatchObject({ url: '/api/track/reframe', body: { sequence: seq(), items: ['clipB'], find: 'person', actor: { kind: 'human' } } })
    act(() => useStudio.setState({ jobs: [job] }))
    await waitFor(() => expect(screen.getByRole('status').textContent).toBe('Reframing, 25%'))
    const shots = [
      { item: 'clipB', fromSec: 0, toSec: 2, did: 'followed', keys: 4 },
      { item: 'clipB', fromSec: 2, toSec: 4, did: 'followed', keys: 4, apart: [2.2, 3] },
      { item: 'clipB', fromSec: 4, toSec: 6, did: 'nobody', keys: 0 },
    ]
    act(() => useStudio.setState({ jobs: [{ ...job, state: 'done', result: { shots } }] }))
    expect(toast()).toBe('Two people are too far apart for this frame (0:02). Nobody was found, so nothing was changed there (0:04).')
    fireEvent.click([...screen.getByTestId('toast').querySelectorAll('button')].find((b) => b.textContent === 'Show whole')!)
    await waitFor(() => expect(asked).toHaveLength(2))
    expect(asked[1]!.body).toMatchObject({ items: ['clipB'], whole: 'bars', atSec: 2.2 })
  })

  it('Point: the whole picture of the file is shown, and a box on it says who stays', async () => {
    render(<><ReframeSection /><ReframePoint /></>)
    await waitFor(() => expect(screen.queryByText('Needs model')).toBeNull())
    fireEvent.click(button('Point'))
    const el = await screen.findByTestId('reframe-point')
    const img = el.parentElement!.querySelector('img')!
    expect(img.getAttribute('src')).toBe(`/media/source-frame?item=clipB&sequence=${seq()}&at=110&mt=mt`)
    el.getBoundingClientRect = () => ({ left: 0, top: 0, width: 200, height: 100, right: 200, bottom: 100, x: 0, y: 0, toJSON: () => ({}) })
    const drag = () => {
      fireEvent.pointerDown(el, { button: 0, clientX: 20, clientY: 10 })
      fireEvent.pointerMove(el, { clientX: 60, clientY: 60 })
      fireEvent.pointerUp(el, { clientX: 60, clientY: 60 })
    }
    // Nothing is seen yet: nothing is meant.
    drag()
    expect(asked).toHaveLength(0)
    fireEvent.load(img)
    // The playhead went on, the picture did not yet.
    act(() => useStudio.setState({ playhead: 112 }))
    drag()
    await waitFor(() => expect(asked).toHaveLength(1))
    expect(asked[0]!.body).toMatchObject({ items: ['clipB'], method: 'object', onPicture: true, atSec: 110 / 30, box: { x: 0.1, y: 0.1, h: 0.5 } })
    expect(screen.queryByTestId('reframe-point')).toBeNull()
  })

  it('Area needs no model; Escape puts it away; off the clip it says where to go', async () => {
    models = []
    render(<><ReframeSection /><ReframePoint /></>)
    fireEvent.click(button('Area'))
    await screen.findByTestId('reframe-point')
    fireEvent.keyDown(window, { key: 'Escape' })
    expect(screen.queryByTestId('reframe-point')).toBeNull()
    act(() => useStudio.setState({ playhead: 100000 }))
    fireEvent.click(button('Area'))
    expect(useReframe.getState().pointing).toBeNull()
    expect(toast()).toBe('Move the playhead onto the clip first.')
  })

  it('without a model Find person opens the card, whose second button is Area', async () => {
    models = [SAM]
    render(<><ReframeSection /><NeedsModelCard /></>)
    await screen.findByText('Needs model')
    fireEvent.click(button('Find person'))
    const card = await screen.findByRole('dialog')
    expect(card.textContent).toContain('Find person needs a model')
    expect(asked).toEqual([])
    fireEvent.click([...card.querySelectorAll('button')].find((b) => b.textContent === 'Area')!)
    expect(useReframe.getState().pointing).toEqual({ item: 'clipB', method: 'area' })
  })

  it('Show whole and Blur behind: the shot at the playhead, or all of a clip that is not shown there', async () => {
    render(<ReframeSection />)
    fireEvent.click(button('Show whole'))
    await waitFor(() => expect(asked).toHaveLength(1))
    expect(asked[0]!.body).toMatchObject({ items: ['clipB'], whole: 'bars', atSec: 110 / 30 })
    act(() => useStudio.setState({ playhead: 100000 }))
    fireEvent.click(button('Blur behind'))
    await waitFor(() => expect(asked).toHaveLength(2))
    expect(asked[1]!.body.whole).toBe('blur')
    expect(asked[1]!.body.atSec).toBeUndefined()
  })

  it('a refusal is said in plain words, also in Jobs', async () => {
    refuse = { code: 'Turned', message: 'This clip is turned. …' }
    render(<ReframeSection />)
    fireEvent.click(button('Show whole'))
    await waitFor(() => expect(toast()).toBe('This clip is turned. Set its rotation to 0 first.'))
    const failed = { ...job, state: 'failed', errorCode: 'NobodyFound', error: 'x', result: null } as unknown as Job
    expect(jobFailure(failed, t(), false).say).toBe('Nobody was found. Point at who stays, at a moment they are seen well.')
    expect(reframed({ state: 'done', result: { shots: [{ item: 'a', fromSec: 0, toSec: 1, did: 'whole' }] } } as unknown as Job)).toBeNull()
    // Followed for a moment only: it is not simply done.
    expect(reframed({ state: 'done', result: { shots: [{ item: 'a', fromSec: 0, toSec: 10, did: 'followed', unseen: [{ fromSec: 3.2, toSec: 10 }] }] } } as unknown as Job)?.say).toBe('Lost from sight (0:03).')
  })

  it('after Duplicate as another shape the toast offers to follow people, in the new timeline', async () => {
    useStudio.setState((s) => ({ project: { ...s.project!, width: 1920, height: 1080 } }))
    render(<Toast />)
    const of = useStudio.getState().sequences.get(seq()!)!
    const tall = SHAPES.find((s) => s.id === '9:16')!
    await act(() => duplicateAs(of, tall))
    expect(toast()).toBe('9:16 version made.')
    fireEvent.click(button('Follow people'))
    await waitFor(() => expect(asked).toHaveLength(2))
    expect(asked[1]!.body).toMatchObject({ sequence: 'tall', find: 'person' })
    expect(asked[1]!.body.items).toBeUndefined()
  })
})
