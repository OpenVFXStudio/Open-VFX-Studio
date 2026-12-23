// Smooth slow motion in the studio: the switch in the Speed tab (panels/SmoothRow.tsx) and the file the preview plays
// (preview/player.ts).
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { withSpeed, type ClipItem, type Keyed } from '@ovs/project'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { api, ApiError } from '../src/api'
import { knownCause } from '../src/errors'
import { en } from '../src/i18n/en'
import { forgetModels, useNeeds } from '../src/needs/state'
import { SpeedRows } from '../src/panels/SpeedSection'
import { layersAt, mediaTiming, speedKey, speedReady, speedRequest, type PlayerLayer } from '../src/preview/player'
import { firstOf, useSmoothMade } from '../src/smooth/made'
import type { SmoothStatus } from '../src/smooth/state'
import { useStudio, type Job } from '../src/store'
import { buildFixture } from './fixtures'

const words = en.properties.smooth
const RIFE = { id: 'rife', name: 'RIFE' }
let status: SmoothStatus
let posted: [string, unknown][]
let nth = 0

/** clipB (from frame 100, source 30..330) at `speed`. */
function clipAt(speed: Keyed, more: Partial<ClipItem> = {}) {
  const fx = buildFixture()
  const seqs = structuredClone(fx.sequences)
  const track = seqs.get(fx.seqId)!.tracks.find((t) => t.items.some((i) => i.id === 'clipB'))!
  const at = track.items.findIndex((i) => i.id === 'clipB')
  track.items[at] = { ...withSpeed(track.items[at] as ClipItem, speed, null), ...more }
  return { project: structuredClone(fx.project), sequences: seqs, currentSequence: fx.seqId, clip: track.items[at] as ClipItem }
}
function show(speed: Keyed, more: Partial<ClipItem> = {}) {
  const s = clipAt(speed, more)
  useStudio.setState({ project: s.project, sequences: s.sequences, currentSequence: s.currentSequence, jobs: [], lang: 'en' })
  return <SpeedRows sequence={s.currentSequence} item={s.clip} playhead={150} onItem held={false} />
}
const job = (patch: Partial<Job> = {}): Job => ({ id: 'j1', kind: 'smooth', label: 'Smooth', subject: '한 글.mp4', state: 'running', progress: 0.3, etaSec: null, error: null, result: null, log: [], ...patch })
const smooth = () => screen.findByRole('button', { name: words.title })
const settle = (ms: number) => act(() => new Promise((r) => setTimeout(r, ms)))

beforeEach(() => {
  status = { useful: true, needsModel: true, model: RIFE, ready: false, seconds: null }
  posted = []
  forgetModels()
  vi.spyOn(api, 'get').mockImplementation(async (url: string) => {
    if (url.startsWith('/api/smooth?')) return status as never
    if (url === '/api/vfx/models') return { jobs: { 'frames-between': [RIFE] } } as never
    return { models: status.model ? [{ ...RIFE, installed: true, capabilities: ['frames-between'] }] : [] } as never
  })
  vi.spyOn(api, 'post').mockImplementation(async (url: string, body?: unknown) => void posted.push([url, body]) as never)
})
afterEach(() => {
  cleanup()
  speedReady.clear()
  vi.restoreAllMocks()
})

describe('the switch', () => {
  it('is there only for a clip that plays slower than it was filmed', async () => {
    status = { ...status, useful: false }
    render(show(2))
    await waitFor(() => expect(vi.mocked(api.get).mock.calls.some(([u]) => u.startsWith('/api/smooth?'))).toBe(true))
    await settle(0)
    expect(screen.queryByRole('button', { name: words.title })).toBeNull()
    expect(screen.getByRole('button', { name: 'Reverse' })).toBeTruthy()
  })

  it('is not there for the sound of a video on a sound track', async () => {
    const row = show(0.5)
    const s = useStudio.getState()
    const seq = s.sequences.get(s.currentSequence!)!
    useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks: seq.tracks.map((t) => ({ ...t, kind: 'audio' as const })) }]]), selection: ['clipB'] })
    render(row)
    await settle(50)
    expect(api.get).toHaveBeenCalled()
    expect(screen.queryByRole('button', { name: words.title })).toBeNull()
    useStudio.setState({ selection: [] })
  })

  it('makes it with one press, shows how far that is, and goes back with one press', async () => {
    status = { ...status, seconds: 41 }
    const { rerender } = render(show(0.5))
    const b = await smooth()
    expect(b.getAttribute('aria-pressed')).toBe('false')
    expect(screen.getByText(/about 41 s/).textContent).toContain(words.hint)
    fireEvent.click(b)
    const ask = { sequence: useStudio.getState().currentSequence, items: ['clipB'], actor: { kind: 'human', name: 'user' } }
    expect(posted).toEqual([['/api/smooth', { ...ask, on: true }]])
    act(() => useStudio.setState({ jobs: [job()] }))
    expect(screen.getByRole('progressbar').getAttribute('value')).toBe('0.3')
    expect(screen.queryByRole('button', { name: words.title })).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    expect(posted[1]![0]).toBe('/api/jobs/j1/cancel')

    const n = useSmoothMade.getState().n
    act(() => useStudio.setState({ jobs: [job({ state: 'done' })] }))
    expect(useSmoothMade.getState().n).toBe(n + 1)
    status = { ...status, ready: true, seconds: null }
    rerender(show(0.5, { smooth: true, version: 2 }))
    await waitFor(async () => expect((await smooth()).getAttribute('aria-pressed')).toBe('true'))
    fireEvent.click(await smooth())
    // Drawn again, the test's project is another one.
    expect(posted[2]).toEqual(['/api/smooth', { ...ask, sequence: useStudio.getState().currentSequence, on: false }])
  })

  it('with several clips chosen the switch is for all that have a speed', async () => {
    const shown = show(0.5)
    const s = useStudio.getState()
    const sequences = structuredClone(s.sequences)
    const t = sequences.get(s.currentSequence!)!.tracks.find((x) => x.items.some((i) => i.id === 'clipA'))!
    const at = t.items.findIndex((i) => i.id === 'clipA')
    act(() => useStudio.setState({ sequences, selection: ['clipB', 'clipA'] }))
    render(shown)
    fireEvent.click(await smooth())
    expect(posted[0]![1]).toMatchObject({ items: ['clipB'], on: true })
    const next = structuredClone(sequences)
    next.get(s.currentSequence!)!.tracks.find((x) => x.id === t.id)!.items[at] = withSpeed(t.items[at] as ClipItem, 0.25, null)
    act(() => useStudio.setState({ sequences: next }))
    fireEvent.click(await smooth())
    expect(posted[1]![1]).toMatchObject({ items: ['clipB', 'clipA'], on: true })
    act(() => useStudio.setState({ selection: [] }))
  })

  it('without a model it says so and the press opens the card; the file’s own frames need none', async () => {
    status = { ...status, model: null }
    render(show(0.5))
    await screen.findByText('Needs model')
    fireEvent.click(await smooth())
    expect(posted).toEqual([])
    expect(useNeeds.getState().need).toEqual({ tool: words.title, job: 'frames-between' })
    cleanup()
    status = { ...status, needsModel: false }
    render(show(0.25))
    await smooth()
    expect(screen.queryByText('Needs model')).toBeNull()
  })

  it('a refusal for want of a model opens the card too', async () => {
    vi.spyOn(api, 'post').mockRejectedValue(new ApiError(409, { code: 'NeedsModel', message: 'none' }))
    render(show(0.5))
    fireEvent.click(await smooth())
    await waitFor(() => expect(useNeeds.getState().need?.job).toBe('frames-between'))
  })

  it('after a change of the speed it makes what is missing once, a second later, and says that it still stutters', async () => {
    render(show({ keys: [{ f: 0, v: 0.5 }, { f: 40 + nth++, v: 0.3 }] }, { smooth: true }))
    await screen.findByText(words.notYet)
    await settle(300)
    expect(posted).toEqual([])
    await waitFor(() => expect(posted).toHaveLength(1), { timeout: 2000 })
    expect(posted[0]![1]).toMatchObject({ on: true })
    // Cancelled or failed: it does not begin again by itself.
    act(() => useStudio.setState({ jobs: [job()] }))
    act(() => useStudio.setState({ jobs: [job({ state: 'failed' })] }))
    await settle(1300)
    expect(posted).toHaveLength(1)
  })

  it('without the model nothing begins by itself', async () => {
    status = { ...status, model: null }
    render(show({ keys: [{ f: 0, v: 0.5 }, { f: 40 + nth++, v: 0.3 }] }, { smooth: true }))
    await screen.findByText(words.notYet)
    await settle(1300)
    expect(posted).toEqual([])
  })

  it('says that a masked clip is smooth in the exported video only', async () => {
    status = { ...status, ready: true }
    render(show(0.5, { smooth: true, mask: { asset: 'k', invert: false, feather: 0, grow: 0 } }))
    await screen.findByText(words.plain)
  })

  it('an export that was refused says what to press', () => {
    expect(knownCause('the frames in between are not made yet for all of clip c1: switch Smooth on again', en)).toBe(words.exportNotYet)
  })
})

describe('what the preview plays', () => {
  type Video = Extract<PlayerLayer, { type: 'video' }>
  const video = (s: ReturnType<typeof clipAt>, f: number) => layersAt(f, s).find((l) => l.itemId === 'clipB' && l.type === 'video') as Video
  const sound = (s: ReturnType<typeof clipAt>, f: number) => layersAt(f, s).find((l) => l.itemId === 'clipB' && l.type === 'audio')
  const made = (s: ReturnType<typeof clipAt>, path = 'media/smooth/k/rife-1/-3_700.mp4') => {
    const q = video(s, 110).speed!.smooth!
    speedReady.set(speedKey(q.request, q.version), path)
    return q.request
  }
  /** The core has made its sound. */
  const heard = (s: ReturnType<typeof clipAt>) => {
    const a = sound(s, 110) as Extract<PlayerLayer, { type: 'audio' }>
    speedReady.set(speedKey(speedRequest(a)!, a.speedSound!.version), 'cache/speed/s.wav')
  }

  it('reads where a file begins from its name', () => {
    expect(firstOf('media/smooth/a/rife-1/-30_90.mp4')).toBe(-30)
    expect(firstOf('media/smooth/a/own/12_90.webm')).toBe(12)
    expect(firstOf('cache/x.mp4')).toBeNull()
  })

  it('plays the file at the timeline’s pace once it and its sound are there', () => {
    const s = clipAt(0.5, { smooth: true })
    expect(video(s, 110).rate).toBe(0.5)
    expect(made(s)).toBe('/api/speed/smooth?asset=b&speed=0.5&from=30&cut=0&start=0&end=600')
    // Its sound comes from the clip's own file until the one of its speed is made: it goes on as it was.
    expect(video(s, 110).rate).toBe(0.5)
    expect(sound(s, 110)).toMatchObject({ meanwhile: 'video' })
    heard(s)
    const v = video(s, 110)
    expect(v).toMatchObject({ rate: 1, made: true, speed: { smooth: { file: { path: 'media/smooth/k/rife-1/-3_700.mp4' } } } })
    const t = mediaTiming(v, 'smooth', 30)
    // Speed frame 10, in a file that begins with -3.
    expect(t.at).toBeCloseTo(13 / 30, 9)
    // Its time in the source, for a linked copy: source frame 35 there.
    expect(t.clock.base + t.clock.sign * t.at).toBeCloseTo(35 / 30, 9)
    expect(t.stepped).toBe(false)
    expect(sound(s, 110)).toMatchObject({ rate: 1, mediaSec: 10 / 30 })
  })

  it('a reversed one plays forward in its file', () => {
    const s = clipAt(-0.5, { smooth: true })
    made(s)
    heard(s)
    const v = video(s, 110)
    const t = mediaTiming(v, 'smooth', 30)
    expect([v.rate, t.stepped]).toEqual([1, false])
    expect(t.at).toBeCloseTo(13 / 30, 9)
    expect(t.clock.sign).toBe(-0.5)
  })

  it('without the switch, masked or steadied it plays as ever', () => {
    expect(video(clipAt(0.5), 110).speed!.smooth).toBeUndefined()
    expect(video(clipAt(0.5, { smooth: true, steady: { amount: 0.5, zoom: 1 } }), 110).speed!.smooth).toBeUndefined()
  })
})
