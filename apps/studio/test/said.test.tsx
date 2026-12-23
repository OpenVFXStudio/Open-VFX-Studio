// The search in what is said (spec: 2026-12-23-search-in-speech): under the files found by name, the places where the
// words are spoken, to hear and to put on the timeline, and the files nobody has listened to yet.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import type { Asset, Op } from '@ovs/project'
import { addToTimelineOps } from '../src/media'
import { forgetModels, useNeeds } from '../src/needs/state'
import { ASSET_DRAG_TYPE, draggedPart, MediaPanel, PART_DRAG_TYPE } from '../src/panels/MediaPanel'
import { useStudio } from '../src/store'
import { carried } from '../src/timeline/incoming'
import { useMediaFind } from '../src/workspace/find'
import type { Place, Said } from '../src/workspace/said'
import { buildFixture } from './fixtures'

const asset = (id: string, path: string, more: Partial<Asset> = {}): Asset => ({ id, path, kind: 'video', durationFrames: 900, srcFps: 30, width: 1920, height: 1080, hasAudio: true, vfr: false, proxy: null, meta: {}, ...more })
const FILES = [asset('v', 'media/Beach day.mp4'), asset('s', 'media/talk.wav', { kind: 'audio' }), asset('n', 'media/new.mp4')]
const place = (a: string, at: number): Place => ({ asset: a, name: a === 'v' ? 'Beach day.mp4' : 'talk.wav', startSec: at, endSec: at + 1, before: 'Please ', found: 'open the door', after: ' now.', inSec: at - 0.5, outSec: at + 2 })

let ops: Op[][]
let said: Said
let asked: string[]
let posts: any[]
let models: any[]

beforeEach(() => {
  ops = []
  asked = []
  posts = []
  models = []
  said = { found: [place('v', 12), place('s', 3)], total: 2, withoutWords: ['n'] }
  forgetModels()
  const f = buildFixture()
  useMediaFind.setState({ text: '', kind: 'all' })
  useStudio.setState({ project: { ...f.project, assets: Object.fromEntries(FILES.map((a) => [a.id, a])) }, sequences: f.sequences, currentSequence: f.seqId, playhead: 5000, jobs: [], playing: false, applyLocal: async (o: Op[]) => void ops.push(o) } as never)
  vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input)
    const answer = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (url.includes('/api/media/said')) {
      asked.push(new URL(url, 'http://x').searchParams.get('q')!)
      return answer(said)
    }
    if (url.includes('/api/models')) return answer({ gpu: { vendor: 'nvidia', name: 'G', vramGb: 24 }, models })
    if (url.includes('/api/generate')) {
      posts.push(JSON.parse(String(init?.body)))
      return answer({ id: `j${posts.length}`, kind: 'generate', state: 'queued', label: 'x' })
    }
    return answer({ mediaToken: 't' })
  })
  HTMLMediaElement.prototype.play = vi.fn(async () => undefined)
  HTMLMediaElement.prototype.pause = vi.fn()
  HTMLMediaElement.prototype.load = vi.fn()
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const type = (text: string) => fireEvent.change(screen.getByRole('searchbox', { name: 'Search media' }), { target: { value: text } })
const rows = () => screen.queryAllByTestId('said')
const clip = (n: number) => (ops[n]!.at(-1) as unknown as { item: { asset: string; start: number; in: number; out: number } }).item

describe('a part of a file on the timeline', () => {
  it('is that part, within the file, and has room by its own length', () => {
    const { sequences, seqId } = buildFixture()
    const seq = { ...sequences.get(seqId)!, tracks: [] }
    const ops = addToTimelineOps(seq, FILES[0]!, 30, { at: 10, part: { in: 28.5, out: 40 } })
    expect(ops.at(-1)).toMatchObject({ op: 'addItem', item: { start: 10, in: 855, out: 900 } })
  })
  it('comes with a drag, and a drag without one is the whole file', () => {
    const dt = (v: string) => ({ getData: (t: string) => (t === PART_DRAG_TYPE ? v : '') })
    expect(draggedPart(dt('{"in":1,"out":2}'))).toEqual({ in: 1, out: 2 })
    expect(draggedPart(dt(''))).toBeUndefined()
    expect(draggedPart(dt('{"in":"x"}'))).toBeUndefined()
  })
})

describe('the places in speech', () => {
  it('are asked for once the typing rests, and show the sentence, the file and the time', async () => {
    render(<MediaPanel />)
    expect(asked).toEqual([])
    type('open')
    type('open the door')
    await waitFor(() => expect(rows()).toHaveLength(2))
    expect(asked).toEqual(['open the door'])
    expect(rows()[0]!.textContent).toContain('Please open the door now.')
    expect(rows()[0]!.querySelector('mark')!.textContent).toBe('open the door')
    expect(rows()[0]!.textContent).toContain('Beach day.mp4')
    expect(rows()[0]!.textContent).toContain('0:12')
    // No file has that name: said in a line, not in place of what was found.
    expect(screen.getByText('No file with that name')).toBeTruthy()
    type('')
    await waitFor(() => expect(rows()).toHaveLength(0))
  })

  it('go on the timeline as that part: + at the end, a double click and Enter at the playhead, a drag with the part', async () => {
    render(<MediaPanel />)
    type('door')
    await waitFor(() => expect(rows()).toHaveLength(2))
    fireEvent.click(rows()[0]!.querySelector('button[aria-label="Add to timeline"]')!)
    expect(clip(0)).toMatchObject({ asset: 'v', in: 345, out: 420 })
    expect(clip(0).start).toBeLessThan(5000)
    fireEvent.doubleClick(rows()[1]!)
    expect(clip(1)).toMatchObject({ asset: 's', start: 5000, in: 75, out: 150 })
    fireEvent.keyDown(rows()[1]!, { key: 'Enter' })
    expect(clip(2)).toMatchObject({ asset: 's', start: 5000 })
    const data: Record<string, string> = {}
    fireEvent.dragStart(rows()[0]!, { dataTransfer: { setData: (t: string, v: string) => (data[t] = v) } })
    expect(data[ASSET_DRAG_TYPE]).toBe('v')
    expect(JSON.parse(data[PART_DRAG_TYPE]!)).toEqual({ in: 11.5, out: 14 })
    // The timeline is told, so that it shows the part where it would lie.
    expect(carried()).toEqual({ kind: 'assets', ids: ['v'], part: { in: 11.5, out: 14 } })
  })

  it('are heard one at a time from their beginning, and fall silent when the video plays', async () => {
    const { container } = render(<MediaPanel />)
    type('door')
    await waitFor(() => expect(rows()).toHaveLength(2))
    fireEvent.click(screen.getAllByRole('button', { name: 'Play open the door' })[0]!)
    await waitFor(() => expect(container.querySelector('.said video')?.getAttribute('src')).toContain('/media/asset/v'))
    expect((container.querySelector('.said video') as HTMLVideoElement).currentTime).toBe(11.5)
    fireEvent.click(screen.getByRole('button', { name: 'Play open the door' }))
    await waitFor(() => expect(container.querySelector('.said video')?.getAttribute('src')).toContain('/media/asset/s'))
    expect(container.querySelectorAll('.said video')).toHaveLength(1)
    act(() => useStudio.setState({ playing: true }))
    expect(container.querySelector('.said video')).toBeNull()
  })

  it('only of the kind that is chosen', async () => {
    render(<MediaPanel />)
    fireEvent.click(screen.getByRole('radio', { name: 'Audio' }))
    type('door')
    await waitFor(() => expect(rows().map((r) => r.dataset.asset)).toEqual(['s']))
    expect(screen.queryByRole('button', { name: 'Find speech' })).toBeNull()
  })
})

describe('files nobody has listened to', () => {
  it('need a model: the button opens the card of what is needed', async () => {
    render(<MediaPanel />)
    type('door')
    await waitFor(() => expect(screen.getByText('1 file not listened to yet')).toBeTruthy())
    await waitFor(() => expect((screen.getByRole('button', { name: 'Find speech' }) as HTMLButtonElement).disabled).toBe(false))
    fireEvent.click(screen.getByRole('button', { name: 'Find speech' }))
    expect(useNeeds.getState().need).toMatchObject({ job: 'speech-to-text' })
    expect(posts).toEqual([])
  })

  it('are listened to by the model that is installed; then the search asks again', async () => {
    models = [{ id: 'w', name: 'W', kind: 'captions', installed: true, capabilities: ['speech-to-text'], inputs: [{ id: 'audio', type: 'asset' }] }]
    render(<MediaPanel />)
    type('door')
    await waitFor(() => expect((screen.getByRole('button', { name: 'Find speech' }) as HTMLButtonElement).disabled).toBe(false))
    fireEvent.click(screen.getByRole('button', { name: 'Find speech' }))
    await waitFor(() => expect(screen.getByText('Listening to 1 file…')).toBeTruthy())
    expect(posts).toMatchObject([{ model: 'w', inputs: { audio: 'n' }, wordsOf: 'file' }])
    said = { ...said, withoutWords: [] }
    act(() => useStudio.setState((s) => ({ jobs: s.jobs.map((j) => ({ ...j, state: 'done' as const })) })))
    await waitFor(() => expect(screen.queryByText(/listened to yet|Listening/)).toBeNull())
    expect(asked).toHaveLength(2)
  })
})
