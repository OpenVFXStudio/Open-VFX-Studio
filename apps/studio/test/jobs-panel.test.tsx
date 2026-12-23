// Jobs (DESIGN.md of Open-VFX-Studio-dev, §0): the parts of the panel, its button on the rail, and the export dialog's
// line about the exports on their way.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { partsOf, quieterBy, railState, useJobMarks } from '../src/panels/jobParts'
import { JobsPanel } from '../src/panels/JobsPanel'
import { Layout } from '../src/panels/Layout'
import { RenderDialog } from '../src/panels/RenderDialog'
import { useLibrary } from '../src/mediaLibrary'
import { useStudio, type Job } from '../src/store'
import { openLibrary, rereadWorkspace } from '../src/workspace/state'
import { useMediaFind } from '../src/workspace/find'
import { buildFixture } from './fixtures'

let calls: { url: string; body: unknown }[] = []
const job = (id: string, state: string, more: Partial<Job> = {}): Job => ({ id, kind: 'render', label: `Render ${id}`, subject: `${id}.mp4`, lane: 'gpu', state, progress: 0, etaSec: null, error: null, result: null, log: [], ...more })
const ids = (l: Job[]) => l.map((j) => j.id)

beforeEach(() => {
  localStorage.clear()
  calls = []
  useJobMarks.setState({ cleared: 0, seen: 0 })
  window.innerWidth = 1600
  HTMLCanvasElement.prototype.getContext = (() => null) as never
  rereadWorkspace()
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    calls.push({ url: String(url), body: init?.body ? JSON.parse(String(init.body)) : undefined })
    return new Response('{}', { status: 200 })
  })
  const fx = buildFixture()
  useStudio.setState({ lang: 'en', jobs: [], hiddenRefusals: [], tab: 'media', project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, selection: [], renderOpen: false })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ project: null, sequences: new Map(), currentSequence: null, jobs: [], lang: 'en' })
})

describe('an export quieter than chosen', () => {
  it('says so in whole dB, and nothing when it is as loud as chosen', () => {
    useStudio.setState({ jobs: [job('a', 'done', { endedAt: 1, result: { outFile: 'C:/a.mp4', quieterBy: 12.7 } }), job('b', 'done', { endedAt: 2, result: { outFile: 'C:/b.mp4' } })] })
    render(<JobsPanel />)
    expect(screen.getAllByText(/quieter than chosen/).map((e) => e.textContent)).toEqual([expect.stringContaining('About 13 dB quieter')])
    expect(quieterBy(job('c', 'done', { result: { quieterBy: 0.5 } }))).toBe(1)
  })
})

describe('a new file that could not keep all of its clip', () => {
  it('says what was taken off, in the list and once when it ends', () => {
    const result = { applied: true, asset: 'x', takenOff: ['noise', 'smooth'] }
    const line = 'Taken off, since it was made for the old file: noise removal, Smooth.'
    useStudio.setState({ toast: null, jobs: [job('a', 'done', { kind: 'vfx-upscale', endedAt: 1, result }), job('b', 'done', { kind: 'vfx-upscale', endedAt: 2, result: { applied: true, asset: 'x' } })] })
    render(<JobsPanel />)
    expect(screen.getAllByText(line)).toHaveLength(1)
    const ends = () => act(() => useStudio.getState().handleEvent({ type: 'job', job: job('c', 'done', { kind: 'vfx-remove', result }) }))
    ends()
    expect(useStudio.getState().toast).toBe(line)
    useStudio.setState({ toast: null })
    ends()
    expect(useStudio.getState().toast).toBeNull()
  })
})

describe('the parts', () => {
  it('what runs, what waits per queue in the order it starts, what ended newest first', () => {
    const p = partsOf([
      job('old', 'failed', { endedAt: 10 }),
      job('down', 'running', { kind: 'install-model', lane: 'install' }),
      job('run', 'running'),
      job('later', 'queued'),
      job('b', 'queued', { place: 1 }),
      job('a', 'queued', { place: 0, kind: 'generate' }),
      job('i', 'queued', { kind: 'install-model', lane: 'install' }),
      job('new', 'done', { endedAt: 30 }),
      job('off', 'cancelled', { endedAt: 20 }),
    ])
    expect(ids(p.now)).toEqual(['run', 'down'])
    expect(p.waiting.map((w) => [w.lane, ids(w.jobs)])).toEqual([['gpu', ['a', 'b', 'later']], ['install', ['i']]])
    expect(ids(p.done)).toEqual(['new', 'off', 'old'])
  })

  it('files made ready for playback are only a number, a chain’s own jobs are its steps, and Clear is a time', () => {
    const jobs = [
      job('p1', 'running', { kind: 'proxy', subject: 'a.mp4' }),
      job('p2', 'queued', { kind: 'thumbs', subject: 'a.mp4' }),
      job('p3', 'queued', { kind: 'waveform', subject: 'b.wav' }),
      job('p4', 'done', { kind: 'proxy', subject: 'c.mp4', endedAt: 5 }),
      job('l', 'running', { kind: 'loudness', lane: 'light' }),
      job('step', 'running', { kind: 'vfx-mask' }),
      job('chain', 'running', { kind: 'chain', lane: 'chain', result: { steps: [{ tool: 'make_mask', state: 'running', jobId: 'step' }] } }),
      job('one', 'done', { endedAt: 5 }),
      job('two', 'done', { endedAt: 9 }),
    ]
    expect(partsOf(jobs, 5)).toMatchObject({ readying: 2, waiting: [] })
    expect([ids(partsOf(jobs, 5).now), ids(partsOf(jobs, 5).done), ids(partsOf(jobs).done)]).toEqual([['chain'], ['two'], ['two', 'one']])
    expect(railState(jobs, { cleared: 0, seen: 0 })).toEqual({ running: 1, waiting: 0, at: 0, failed: false })
    // One that could not be made ready is told in Done, without the red dot.
    const bad = [job('p', 'failed', { kind: 'proxy', endedAt: 3 })]
    expect(ids(partsOf(bad).done)).toEqual(['p'])
    expect(railState(bad, { cleared: 0, seen: 0 }).failed).toBe(false)
  })
})

describe('the panel', () => {
  const parts = () => screen.getAllByRole('heading', { level: 3 }).map((h) => h.textContent)

  it('shows the parts that have something; the waiting ones numbered, to be moved and cancelled', async () => {
    useStudio.setState({ jobs: [job('r', 'running', { progress: 0.4, etaSec: 30, by: 'claude-code' }), job('a', 'queued', { kind: 'generate', subject: 'a fox' }), job('b', 'queued'), job('c', 'queued')] })
    render(<JobsPanel />)
    expect(parts()).toEqual(['Running', 'Waiting'])
    const rows = screen.getAllByTestId('job-row')
    expect(rows[0]!.textContent).toContain('40% · 30s left · Claude Code')
    expect(rows.slice(1).map((r) => r.querySelector('.job-number')!.textContent)).toEqual(['1', '2', '3'])
    fireEvent.click(screen.getByRole('button', { name: 'Move up: Export c.mp4' }))
    fireEvent.click(screen.getByRole('button', { name: 'Move down: Generate: a fox' }))
    fireEvent.click(screen.getByRole('button', { name: 'Move down: Export b.mp4' }))
    fireEvent.click(screen.getByRole('button', { name: 'Move up: Generate: a fox' }))
    await waitFor(() => expect(calls).toHaveLength(3))
    expect(calls.map((c) => [c.url, c.body])).toEqual([['/api/jobs/c/move', { before: 'b' }], ['/api/jobs/a/move', { before: 'c' }], ['/api/jobs/b/move', { before: null }]])
    fireEvent.click(screen.getByRole('button', { name: 'Cancel: Export b.mp4' }))
    await waitFor(() => expect(calls.at(-1)!.url).toBe('/api/jobs/b/cancel'))
  })

  it('has no arrows where the core keeps the order, and names the queues when there are two', () => {
    useStudio.setState({ jobs: [job('a', 'queued'), job('x', 'queued', { kind: 'install-model', lane: 'install' }), job('y', 'queued', { kind: 'install-model', lane: 'install' })] })
    render(<JobsPanel />)
    expect(screen.queryByRole('button', { name: /^Move/ })).toBeNull()
    expect(screen.getAllByRole('list').map((l) => l.getAttribute('aria-label'))).toEqual(['Graphics card', 'Installs'])
  })

  it('Show in Media goes to the made file: a search and another folder give way', () => {
    const asset = Object.values(useStudio.getState().project!.assets)[0]!
    useMediaFind.setState({ text: 'nothing like it', kind: 'audio' })
    useLibrary.setState({ inside: 'elsewhere', show: 'missing', chosen: [] })
    useStudio.setState({ jobs: [job('g', 'done', { kind: 'generate', subject: 'a fox', result: { assets: [asset.id] }, endedAt: 3 })] })
    render(<JobsPanel />)
    fireEvent.click(screen.getByRole('button', { name: 'Show in Media: Generate: a fox' }))
    expect(useStudio.getState().tab).toBe('media')
    expect(useLibrary.getState()).toMatchObject({ inside: null, show: 'all', chosen: [asset.id], cursor: asset.id })
    expect(useMediaFind.getState()).toEqual({ text: '', kind: 'all' })
  })

  it('Retry is there for what can be started again here, not for what an agent asked for', () => {
    const failed = (id: string, more: Partial<Job>) => job(id, 'failed', { error: 'The model has no voice called Anna.', endedAt: 3, ...more })
    useStudio.setState({ jobs: [failed('mine', { kind: 'generate' }), failed('its', { kind: 'generate', by: 'claude-code' })] })
    render(<JobsPanel />)
    const [its, mine] = screen.getAllByTestId('job-row')
    expect(its!.textContent).toContain('Claude Code')
    expect(within(its!).queryByRole('button', { name: 'Retry' })).toBeNull()
    fireEvent.click(within(mine!).getByRole('button', { name: 'Retry' }))
    expect(useStudio.getState().tab).toBe('generate')
  })

  it('Clear empties Done and nothing else, also after a restart', () => {
    useStudio.setState({ jobs: [job('r', 'running'), job('w', 'queued'), job('d', 'done', { endedAt: 3 })] })
    render(<JobsPanel />)
    fireEvent.click(screen.getByRole('button', { name: 'Clear' }))
    expect(parts()).toEqual(['Running', 'Waiting'])
    expect(calls).toEqual([])
    expect(Number(localStorage.getItem('ovs.jobs.cleared'))).toBeGreaterThan(3)
    act(() => useStudio.setState({ jobs: [job('d', 'done', { endedAt: 3 }), job('n', 'done', { endedAt: Date.now() + 1000 })] }))
    expect(screen.getAllByTestId('job-row')).toHaveLength(1)
  })
})

describe('the button on the rail', () => {
  const button = () => screen.getByTestId('tab-jobs')

  it('stands apart at the end and tells the state, also to a screen reader', () => {
    render(<Layout />)
    expect(button().closest('.rail-sections')).toBeNull()
    expect(within(screen.getByTestId('rail')).getAllByRole('tab').at(-1)).toBe(button())
    expect(button().getAttribute('aria-label')).toBe('Jobs')
    expect(button().querySelector('.jobs-count, .jobs-line, .jobs-failed')).toBeNull()
    act(() => useStudio.setState({ jobs: [job('r', 'running', { progress: 0.25 }), job('a', 'queued'), job('b', 'queued'), job('p', 'running', { kind: 'proxy' })] }))
    expect(button().getAttribute('aria-label')).toBe('Jobs, 1 running, 2 waiting')
    expect(button().querySelector('.jobs-count')!.textContent).toBe('3')
    expect((button().querySelector('.jobs-line i') as HTMLElement).style.width).toBe('25%')
    act(() => useStudio.setState({ lang: 'ko' }))
    expect(button().getAttribute('aria-label')).toBe('작업, 1개 진행 중, 2개 대기')
  })

  it('has a red dot after a failure until the panel was open; it opens and shuts the panel, which has no Back', () => {
    render(<Layout />)
    act(() => useStudio.setState({ jobs: [job('x', 'failed', { endedAt: Date.now() })] }))
    expect(button().getAttribute('aria-label')).toBe('Jobs, one failed')
    expect(button().querySelector('.jobs-failed')).toBeTruthy()
    fireEvent.click(button())
    const library = screen.getByTestId('side-panel')
    expect(within(library).getByTestId('tab-panel-jobs')).toBeTruthy()
    expect(within(library).queryByRole('button', { name: 'Back' })).toBeNull()
    expect(button().querySelector('.jobs-failed')).toBeNull()
    fireEvent.click(button())
    expect(screen.queryByTestId('side-panel')).toBeNull()
    expect(button().querySelector('.jobs-failed')).toBeNull()
    act(() => openLibrary('history'))
    expect(within(screen.getByTestId('side-panel')).getByRole('button', { name: 'Back' })).toBeTruthy()
  })
})

it('the export dialog has one line about the exports on their way, which opens Jobs', () => {
  const onClose = vi.fn()
  useStudio.setState({ dir: 'C:/v', jobs: [job('a', 'queued'), job('b', 'queued'), job('g', 'queued', { kind: 'generate' })] })
  render(<RenderDialog onClose={onClose} />)
  const line = screen.getByRole('button', { name: '2 exports wait' })
  act(() => useStudio.setState({ jobs: [job('a', 'running'), job('b', 'queued')] }))
  expect(line.textContent).toBe('1 export runs, 1 waits')
  fireEvent.click(line)
  expect(useStudio.getState().tab).toBe('jobs')
  expect(onClose).toHaveBeenCalled()
  act(() => useStudio.setState({ jobs: [job('a', 'done')] }))
  expect(screen.queryByText(/export runs|exports? waits?/)).toBeNull()
})
