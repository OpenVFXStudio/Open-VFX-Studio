// "Needs model" (Open-VFX-Studio-dev specs/2026-12-23-0.2.0-additions-design.md §1): the mark beside a tool without a model
// and the one card it opens. Nothing is installed or downloaded from here: the agent gets a written request.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { NeedsModelCard, NeedsModelMark } from '../src/needs/NeedsModel'
import { forgetModels, openNeedsModel, type Need } from '../src/needs/state'
import { changed } from '../src/modelsFolder'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

const SAM = {
  id: 'sam2-hiera-large', name: 'SAM 2.1 (large)', summary: '', source: 'verified', kind: 'mask', capabilities: ['segment'], runner: 'sam-mask', repo: null, sizeGb: 0.9, vramGb: 4,
  license: 'Apache-2.0', commercial: true, label: { use: 'commercial', credit: false }, downloads: null, remoteCode: false, verdict: { status: 'installable', reasons: {} },
}
let calls: { method: string; url: string }[] = []
let models: unknown[] = []
let cards: unknown[] = []
let storage: unknown
const agent = (talk: 'chat' | 'ownApp') => useStudio.setState({ agentSettings: { talk } as never, agents: [] })

beforeEach(() => {
  calls = []
  models = [{ id: 'sam2-hiera-large', name: 'SAM', installed: false, capabilities: ['segment'] }]
  storage = undefined
  cards = [SAM]
  forgetModels()
  const fx = buildFixture()
  useStudio.setState({ project: { ...fx.project, name: '바다 영상' }, sequences: fx.sequences, currentSequence: fx.seqId, lang: 'en', jobs: [], agentOpen: false, agentDraft: '' as never })
  agent('ownApp')
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string }) => {
    calls.push({ method: init?.method ?? 'GET', url: String(url) })
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (String(url) === '/api/models') return ok({ gpu: { vendor: 'nvidia', name: 'RTX 5080', vramGb: 15.9 }, models, storage })
    if (String(url).startsWith('/api/models/store')) return ok({ cards })
    if (String(url) === '/api/settings') return ok(useStudio.getState().agentSettings)
    return ok({})
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const pick: Need = { tool: 'Select subject', job: 'segment' }
const show = (need: Need) =>
  render(
    <>
      <NeedsModelMark need={need} />
      <NeedsModelCard />
    </>,
  )
/** Nothing but reading was asked of the core. */
const onlyRead = () => expect(calls.filter((c) => c.method !== 'GET')).toEqual([])

describe('Needs model', () => {
  it('the mark opens the card: name, size, licence, runs on this PC; Ask agent hands over the request and downloads nothing', async () => {
    useStudio.setState({ agents: [{ name: 'claude-code', connected: true }] as never })
    show(pick)
    fireEvent.click(await screen.findByRole('button', { name: 'Select subject: needs a model' }))
    expect(await screen.findByText('SAM 2.1 (large)')).toBeTruthy()
    for (const t of ['Select subject needs a model', '900 MB', 'Apache 2.0', 'Runs on this PC']) expect(screen.getByText(t)).toBeTruthy()
    onlyRead()
    fireEvent.click(screen.getByRole('button', { name: 'Ask agent' }))
    const s = useStudio.getState()
    expect(s.agentOpen).toBe(true)
    // The job, the model, the tool and the project, by name; our own collection comes first.
    for (const t of ['"segment"', 'collection', 'SAM 2.1 (large)', 'sam2-hiera-large', 'Select subject', '바다 영상']) expect(s.agentDraft).toContain(t)
    onlyRead()
    expect(calls.some((c) => /install/.test(c.url))).toBe(false)
  })

  it('names a model that was connected before the job had rules, and asks the agent to connect it anew', async () => {
    cards = []
    const old = { installed: true, output: 'video', capabilities: ['video-upscale', 'video-to-video'] }
    models = [{ id: 'seedvr2-3b', name: 'SeedVR2 3B', ...old }, { id: 'pictures', name: 'Pictures', ...old, output: 'image' }, { id: 'gone', name: 'Gone', ...old, installed: false }]
    const upscale: Need = { tool: 'Upscale', job: 'upscale-video' }
    show(upscale)
    fireEvent.click(await screen.findByRole('button', { name: 'Upscale: needs a model' }))
    expect((await screen.findByText(/^Already here, /)).textContent).toContain('from before this tool: SeedVR2 3B. ')
    fireEvent.click(screen.getByRole('button', { name: /agent$/ }))
    const asked = String(useStudio.getState().agentDraft)
    expect(asked).toContain('Already installed: seedvr2-3b, ')
    expect(asked).toContain('rewrite its connection for "upscale-video" with write_model')
  })

  it("asks for the library's own model where it has one, and still names the older one", async () => {
    models = [{ id: 'seedvr2-3b', name: 'SeedVR2 3B', installed: true, output: 'video', capabilities: ['video-upscale', 'video-to-video'] }]
    cards = [{ ...SAM, id: 'ovs.real-esrgan', name: 'Real-ESRGAN (fast)', capabilities: ['upscale-video'], sizeGb: 0.01 }]
    const need = { tool: 'Upscale', job: 'upscale-video' }
    show(need)
    act(() => openNeedsModel(need))
    expect(await screen.findByText('Real-ESRGAN (fast)')).toBeTruthy()
    expect((await screen.findByText(/^Already here, /)).textContent).toContain('SeedVR2 3B')
    fireEvent.click(screen.getByRole('button', { name: /agent$/ }))
    const asked = String(useStudio.getState().agentDraft)
    expect(asked).toContain('Real-ESRGAN (fast) (ovs.real-esrgan)')
    expect(asked).not.toContain('Already installed')
  })

  // It said "0.01 GB" (the weights) for a first install of 3.5 GB (2026-12-23).
  it('says what an install fetches on this PC, the Python packages that are not here among it', async () => {
    const own = { ...SAM, id: 'ovs.real-esrgan', name: 'Real-ESRGAN (fast)', capabilities: ['upscale-video'], sizeGb: 0.0098 }
    const need = { tool: 'Upscale', job: 'upscale-video' }
    const facts = async (download: unknown) => {
      cards = [{ ...own, download }]
      forgetModels()
      show(need)
      act(() => openNeedsModel(need))
      await screen.findByText('Real-ESRGAN (fast)')
      const said = screen.getByRole('dialog').textContent
      cleanup()
      return said
    }
    expect(await facts({ gb: 3.5098, packagesGb: 3.5 })).toContain('3.5\u00a0GB')
    const here = await facts({ gb: 0.0098, packagesGb: 0 })
    expect(here).toContain('10\u00a0MB')
    expect(here).not.toContain('0\u00a0GB')
    expect(await facts({ gb: 0.0098, packagesGb: 0, more: true })).toContain('10\u00a0MB + Python packages of unknown size')
  })

  it('has the keyboard at once: Escape puts it away while it still reads, and the main button has it once it is ready', async () => {
    show(pick)
    act(() => openNeedsModel(pick))
    const card = screen.getByRole('dialog')
    expect(card.contains(document.activeElement)).toBe(true)
    fireEvent.keyDown(document.activeElement!, { key: 'Escape' })
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
    act(() => openNeedsModel(pick))
    await waitFor(() => expect(document.activeElement?.textContent).toBe('Connect agent'))
  })

  // Two of the collection clean a voice: one on the graphics card, one small enough for any processor.
  const cleaner = (name: string, needGb: number, fit: string, status = 'installable') => ({
    ...SAM, id: name, name, capabilities: ['denoise'], vramGb: needGb, verdict: { status, reasons: { gpu: { needGb, haveGb: 0, name: '', fit } } },
  })
  const offered = async (list: unknown[]) => {
    cards = list
    show({ tool: 'Remove noise', job: 'denoise' })
    act(() => openNeedsModel({ tool: 'Remove noise', job: 'denoise' }))
    return (await waitFor(() => document.querySelector('.needs-name') ?? Promise.reject(new Error('no card yet'))))?.textContent
  }

  it('with a graphics card it fits, the one for the card comes first', async () => {
    expect(await offered([cleaner('Small', 0, 'fits'), cleaner('Large', 4, 'fits')])).toBe('Large')
  })

  it.each([
    ['without a graphics card', 'cpu', 'slow'],
    ['with too small a card', 'tight', 'slow'],
    ['on a PC it does not run on', 'none', 'unsupportedHere'],
  ])('%s, the one that needs none comes first', async (_, fit, status) => {
    expect(await offered([cleaner('Large', 4, fit, status), cleaner('Small', 0, fit === 'tight' ? 'fits' : 'cpu', 'slow')])).toBe('Small')
  })

  it('without an agent the button says so', async () => {
    show(pick)
    act(() => openNeedsModel(pick))
    expect(await screen.findByRole('button', { name: 'Connect agent' })).toBeTruthy()
    expect(screen.queryByRole('button', { name: 'Ask agent' })).toBeNull()
  })

  it('no model known for the job: what kind it is; the request has the job, this PC and the contract, and no name', async () => {
    const need = { tool: 'Follow object', job: 'track-points' }
    show(need)
    fireEvent.click(await screen.findByRole('button', { name: 'Follow object: needs a model' }))
    expect(await screen.findByText('A model that follows points through a video.')).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Connect agent' }))
    const draft = String(useStudio.getState().agentDraft)
    for (const t of ['track-points', 'collection', 'Follow object', '바다 영상', 'RTX 5080, 16\u00a0GB', 'write_model', "A model for one of OVS's tools"]) expect(draft).toContain(t)
    expect(draft).not.toMatch(/SAM|AllTracker/)
    onlyRead()
  })

  it("another tool's button is there only when the caller names one", async () => {
    const run = vi.fn()
    show(pick)
    act(() => openNeedsModel(pick))
    await screen.findByText('SAM 2.1 (large)')
    expect(screen.queryByRole('button', { name: 'Follow area' })).toBeNull()
    act(() => openNeedsModel({ tool: 'Follow object', job: 'track-points', other: { name: 'Follow area', run } }))
    fireEvent.click(await screen.findByRole('button', { name: 'Follow area' }))
    expect(run).toHaveBeenCalledOnce()
    await waitFor(() => expect(screen.queryByText('Follow object needs a model')).toBeNull())
  })

  it('no mark once an installed model does the job, also right after its install ends', async () => {
    show(pick)
    await screen.findByRole('button', { name: 'Select subject: needs a model' })
    models = [{ id: 'other', name: 'Another', installed: true, capabilities: ['segment'] }]
    act(() => useStudio.setState({ jobs: [{ id: 'j', kind: 'agent-model', state: 'done', label: '', progress: 1 }] as never }))
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Select subject: needs a model' })).toBeNull())
  })

  it('is there again when the model is removed, and not while the models are not there to look at', async () => {
    models = [{ id: 'other', name: 'Another', installed: true, capabilities: ['segment'] }]
    show(pick)
    await waitFor(() => expect(calls.length).toBeGreaterThan(0))
    models = []
    act(changed)
    await screen.findByRole('button', { name: 'Select subject: needs a model' })
    storage = { there: false }
    act(changed)
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Select subject: needs a model' })).toBeNull())
  })

  it('reads in Korean', async () => {
    useStudio.setState({ lang: 'ko' })
    show({ tool: '물체 따라가기', job: 'track-points' })
    expect((await screen.findByRole('button', { name: '물체 따라가기: 모델 필요' })).textContent).toBe('모델 필요')
  })
})
