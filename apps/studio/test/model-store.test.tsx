// The model store (spec: Open-VFX-Studio-dev specs/2026-12-07-model-store-design.md): sources, search, filters, and a
// verdict for this PC on every card, with its reasons and the one action it allows.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { ModelStore } from '../src/panels/ModelStore'
import { ConfirmDialog } from '../src/ui/ConfirmDialog'
import { GeneratePanel } from '../src/panels/GeneratePanel'
import { ProjectBar } from '../src/panels/Layout'
import { useStudio } from '../src/store'

const reasons = (o: Record<string, unknown> = {}) => ({
  gpu: { needGb: 4, haveGb: 31.8, name: 'NVIDIA GeForce RTX 5090', fit: 'fits' },
  ramGb: 63.6,
  disk: { needGb: 1, freeGb: 300, enough: true },
  platform: 'windows-nvidia',
  platformStatus: 'works',
  runner: null,
  gated: false,
  license: 'Apache-2.0',
  commercial: true,
  verified: true,
  remoteCode: false,
  ...o,
})
const card = (o: Record<string, unknown>) => ({
  summary: '', kind: 'image', capabilities: ['text-to-image'], runner: null, repo: null, sizeGb: 33, vramGb: 20, license: 'Apache-2.0',
  commercial: true, downloads: null, remoteCode: false, source: 'verified', verdict: { status: 'installable', reasons: reasons() }, ...o,
})
const SYSTEM = { os: 'windows', gpu: { vendor: 'nvidia', name: 'NVIDIA GeForce RTX 5090', vramGb: 31.8 }, ramGb: 63.6, freeDiskGb: 300 }

let calls: { method: string; url: string; body: any }[] = []
let reply: (url: string) => unknown
beforeEach(() => {
  calls = []
  reply = () => ({
    system: SYSTEM,
    cards: [
      card({ id: 'z-image-turbo', name: 'Z-Image Turbo', verdict: { status: 'ready', reasons: reasons() } }),
      card({ id: 'huge', name: 'Huge video', kind: 'video', sizeGb: 80, vramGb: 40, verdict: { status: 'tooBig', reasons: reasons({ gpu: { needGb: 40, haveGb: 31.8, name: 'RTX', fit: 'tooBig' }, ramGb: 16 }) } }),
    ],
  })
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const method = init?.method ?? 'GET'
    calls.push({ method, url: String(url), body: init?.body ? JSON.parse(init.body) : undefined })
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (String(url).startsWith('/api/models/store')) return ok(await reply(String(url)))
    if (String(url) === '/api/models') return ok({ gpu: SYSTEM.gpu, models: [] })
    if (method === 'POST') return ok({ id: 'j1', kind: 'install-model', label: 'Install x', state: 'queued', progress: 0, log: [] })
    return ok({ projects: [] })
  })
  useStudio.setState({ lang: 'en', jobs: [] })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const storeUrls = () => calls.filter((c) => c.url.startsWith('/api/models/store')).map((c) => c.url)

describe('Model library', () => {
  it('says of a model whose files are there unchecked that Install checks them', async () => {
    reply = () => ({ system: SYSTEM, cards: [card({ id: 'lama', name: 'LaMa', unchecked: true }), card({ id: 'other', name: 'Other' })] })
    render(<ModelStore onClose={() => {}} />)
    const [lama, other] = await screen.findAllByTestId('store-card')
    const line = 'The files are here but not checked. Install checks them; that needs the internet.'
    expect(lama!.textContent).toContain(line)
    expect(within(lama!).getByRole('button', { name: 'Install' }).hasAttribute('disabled')).toBe(false)
    expect(other!.textContent).not.toContain(line)
  })

  it('does not promise that check for a model the collection took back: it is not installed again', async () => {
    const collection = { withdrawn: { id: 'lama', why: 'It breaks files.' } }
    reply = () => ({ system: SYSTEM, cards: [card({ id: 'lama', name: 'LaMa', unchecked: true, collection })] })
    render(<ModelStore onClose={() => {}} />)
    const one = await screen.findByTestId('store-card')
    expect(one.textContent).toContain('It breaks files.')
    expect(one.textContent).not.toContain('Install checks them')
  })

  it('opens from File › Model library… and from the Generate tab', async () => {
    render(<ProjectBar />)
    fireEvent.click(screen.getByRole('menuitem', { name: 'File' }))
    fireEvent.click(screen.getByRole('menuitem', { name: /Model library/ }))
    expect(await screen.findByRole('dialog', { name: 'Model library' })).toBeTruthy()
    fireEvent.keyDown(screen.getByRole('dialog', { name: 'Model library' }), { key: 'Escape' })
    expect(screen.queryByRole('dialog', { name: 'Model library' })).toBeNull()
    cleanup()
    render(
      <>
        <ProjectBar />
        <GeneratePanel />
      </>,
    )
    fireEvent.click(await screen.findByRole('button', { name: 'Browse' }))
    expect(await screen.findByRole('dialog', { name: 'Model library' })).toBeTruthy()
  })

  it('says why a model does not run here, every reason under Details, and only the action it allows', async () => {
    render(
      <>
        <ModelStore onClose={() => {}} />
        <ConfirmDialog />
      </>,
    )
    const huge = (await screen.findByText('Huge video')).closest('[data-testid=store-card]') as HTMLElement
    expect(within(huge).getByText('Too big for this PC')).toBeTruthy()
    expect(within(huge).getByText('Needs 40 GB GPU memory, this PC has 31.8 GB.')).toBeTruthy()
    expect((within(huge).getByRole('button', { name: 'Install' }) as HTMLButtonElement).disabled).toBe(true)
    fireEvent.click(within(huge).getByRole('button', { name: 'Details' }))
    expect(within(huge).getByText('System memory: 16 GB')).toBeTruthy()
    expect(within(huge).getByText('Apache-2.0 · commercial use allowed')).toBeTruthy()
    const z = screen.getByText('Z-Image Turbo').closest('[data-testid=store-card]') as HTMLElement
    expect(within(z).getByText('Installed')).toBeTruthy()
    fireEvent.click(within(z).getByRole('button', { name: 'Remove' }))
    expect(calls.some((c) => c.method === 'DELETE')).toBe(false)
    fireEvent.click(within(await screen.findByRole('dialog', { name: 'Remove Z-Image Turbo from this computer?' })).getByRole('button', { name: 'Remove' }))
    await waitFor(() => expect(calls.some((c) => c.method === 'DELETE' && c.url === '/api/models/z-image-turbo')).toBe(true))
  })

  it('has the Models / Add-ons switch in its header, beside the title', () => {
    render(<ModelStore onClose={() => {}} />)
    const head = screen.getByRole('heading', { name: 'Model library' }).parentElement!
    expect(head.classList.contains('store-head')).toBe(true)
    expect(within(head).getByRole('tablist')).toBeTruthy()
  })

  it('groups the sections by task under a plain heading', async () => {
    render(<ModelStore onClose={() => {}} />)
    const nav = screen.getByRole('tablist', { name: 'Model library sections' })
    expect(nav.textContent).toContain('By task')
    expect(nav.textContent).not.toContain('What it does')
  })

  it('a first install says the disk it needs includes setting up Python', async () => {
    reply = () => ({
      system: SYSTEM,
      cards: [
        card({ id: 'small', name: 'Small', sizeGb: 1, download: { gb: 3.8, packagesGb: 2.8 }, verdict: { status: 'notEnoughDisk', reasons: reasons({ disk: { needGb: 4.5, envGb: 3.5, freeGb: 4, enough: false } }) } }),
      ],
    })
    render(<ModelStore onClose={() => {}} />)
    const small = (await screen.findByText('Small')).closest('[data-testid=store-card]') as HTMLElement
    expect(within(small).getByText('Needs 4.5 GB (3.5 GB of it for Python, once), 4 GB is free.')).toBeTruthy()
    fireEvent.click(within(small).getByRole('button', { name: 'Details' }))
    expect(within(small).getByText('Download: 3.8 GB, 2.8 GB of it for Python, once (4 GB free)')).toBeTruthy()
  })

  it('a card and its details say what an install fetches here; an installed one says its size', async () => {
    const disk = reasons({ disk: { needGb: 3.52, envGb: 3.5, freeGb: 400, enough: true } })
    reply = () => ({
      system: SYSTEM,
      cards: [
        card({ id: 'small', name: 'Small', sizeGb: 0.0098, download: { gb: 3.0598, packagesGb: 3.05 }, verdict: { status: 'installable', reasons: disk } }),
        card({ id: 'unknown', name: 'Unknown', sizeGb: 0.5, download: { gb: 0.5, packagesGb: 0, more: true }, verdict: { status: 'installable', reasons: disk } }),
        card({ id: 'here', name: 'Here', sizeGb: 0.0098, verdict: { status: 'ready', reasons: reasons() } }),
      ],
    })
    render(<ModelStore onClose={() => {}} />)
    const of = (name: string) => screen.getByText(name).closest('[data-testid=store-card]') as HTMLElement
    await screen.findByText('Small')
    expect(of('Small').querySelector('.store-size')?.textContent).toBe('3.1\u00a0GB')
    fireEvent.click(within(of('Small')).getByRole('button', { name: 'Details' }))
    expect(within(of('Small')).getByText('Download: 3.1 GB, 3.1 GB of it for Python, once (400 GB free)')).toBeTruthy()
    expect(of('Unknown').querySelector('.store-size')?.textContent).toBe('500\u00a0MB + Python packages of unknown size')
    expect(of('Here').querySelector('.store-size')?.textContent).toBe('10\u00a0MB')
    fireEvent.click(within(of('Here')).getByRole('button', { name: 'Details' }))
    expect(of('Here').textContent).not.toContain('Download:')
  })

  // "Look at what is new on Hugging Face, not only the most downloaded" (the user, 2026-12-14): the store lists its
  // Hugging Face results most downloaded first, trending, or newest, and a card's Details say when the model was
  // published and how many people liked it.
  it('sorts Hugging Face results by downloads, trending or newest, and shows when a model was published and its likes', async () => {
    const day = 86_400_000
    reply = () => ({
      system: SYSTEM,
      cards: [
        card({ id: 'hf--a--fresh', name: 'Fresh', source: 'huggingface', repo: 'a/fresh', downloads: 40, likes: 120, createdAt: new Date(Date.now() - 3 * day).toISOString() }),
        card({ id: 'hf--a--old', name: 'Old', source: 'huggingface', repo: 'a/old', downloads: 9000, likes: 1, createdAt: new Date(Date.now() - 400 * day).toISOString() }),
      ],
    })
    render(<ModelStore onClose={() => {}} />)
    const fresh = (await screen.findByText('Fresh')).closest('[data-testid=store-card]') as HTMLElement
    expect(within(fresh).queryByText('120 likes')).toBeNull()
    fireEvent.click(within(fresh).getByRole('button', { name: 'Details' }))
    expect(within(fresh).getByText('Published 3 days ago')).toBeTruthy()
    expect((within(fresh).getByRole('link', { name: 'Model page' }) as HTMLAnchorElement).href).toBe('https://huggingface.co/a/fresh')
    expect(within(fresh).getByText('120 likes')).toBeTruthy()
    const old = screen.getByText('Old').closest('[data-testid=store-card]') as HTMLElement
    fireEvent.click(within(old).getByRole('button', { name: 'Details' }))
    expect(within(old).getByText('Published 13 months ago')).toBeTruthy()
    expect(within(old).getByText('1 like')).toBeTruthy()

    const sort = within(screen.getByRole('radiogroup', { name: 'Sort' }))
    expect((sort.getByRole('radio', { name: 'Most downloaded' }) as HTMLInputElement).checked).toBe(true)
    expect(storeUrls().at(-1)).not.toContain('sort=')
    fireEvent.click(sort.getByRole('radio', { name: 'Newest' }))
    await waitFor(() => expect(storeUrls().at(-1)).toContain('sort=newest'))
    fireEvent.click(sort.getByRole('radio', { name: 'Trending' }))
    await waitFor(() => expect(storeUrls().at(-1)).toContain('sort=trending'))
    expect(sort.getAllByRole('radio').map((o) => o.parentElement!.textContent)).toEqual(['Most downloaded', 'Trending', 'Newest'])
  })

  it('filters ask the core: runs on this PC, commercial use, verified only; sections pick the source', async () => {
    render(<ModelStore onClose={() => {}} />)
    await screen.findByText('Huge video')
    fireEvent.click(screen.getByRole('checkbox', { name: 'Runs on this PC' }))
    await waitFor(() => expect(storeUrls().at(-1)).toContain('runsHere=1'))
    fireEvent.click(screen.getByRole('tab', { name: 'Installed' }))
    await waitFor(() => expect(storeUrls().at(-1)).toContain('source=installed'))
    fireEvent.click(screen.getByRole('tab', { name: 'Masks' }))
    await waitFor(() => expect(storeUrls().at(-1)).toContain('capability=segment'))
  })

  it('says that the library is loading, not that nothing matches, while the first list is on its way', async () => {
    const list = { generated: null, at: 0, leftOut: [] }
    reply = () => ({ system: SYSTEM, cards: [], list: { ...list, coming: true } })
    render(<ModelStore onClose={() => {}} />)
    await waitFor(() => expect(screen.getByRole('button', { name: 'Refresh' })).toBeTruthy())
    expect(screen.queryByText('No models match.')).toBeNull()
    expect(screen.getByRole('status').textContent).toBe('Loading the model library')
    reply = () => ({ system: SYSTEM, cards: [], list: { ...list, coming: false } })
    fireEvent.click(screen.getByRole('checkbox', { name: 'Commercial use' }))
    await screen.findByText('No models match.')
  })

  it('OVS verified is a check that stays on from one kind of model to the next, not a place of its own', async () => {
    reply = (url) => ({ system: SYSTEM, cards: url.includes('verifiedOnly=1') && url.includes('capability=music') ? [] : [card({ id: 'lama', name: 'LaMa' })] })
    render(<ModelStore onClose={() => {}} />)
    await screen.findAllByTestId('store-card')
    expect(screen.queryByRole('tab', { name: 'OVS verified' })).toBeNull()
    fireEvent.click(screen.getByRole('checkbox', { name: 'OVS verified' }))
    await waitFor(() => expect(storeUrls().at(-1)).toContain('verifiedOnly=1'))
    fireEvent.click(screen.getByRole('tab', { name: 'Masks' }))
    await waitFor(() => expect(storeUrls().at(-1)).toMatch(/capability=segment.*verifiedOnly=1/))

    // None here: says so, and one click shows the others.
    fireEvent.click(screen.getByRole('tab', { name: 'Music' }))
    const empty = (await screen.findByText('No OVS verified model for this yet.')).closest('.empty-state') as HTMLElement
    fireEvent.click(within(empty).getByRole('button', { name: 'Show all' }))
    await waitFor(() => expect(storeUrls().at(-1)).not.toContain('verifiedOnly'))
    expect((screen.getByRole('checkbox', { name: 'OVS verified' }) as HTMLInputElement).checked).toBe(false)
  })

  it("Hugging Face's own list has no such check: nothing there is verified", async () => {
    render(<ModelStore onClose={() => {}} />)
    await screen.findAllByTestId('store-card')
    fireEvent.click(screen.getByRole('checkbox', { name: 'OVS verified' }))
    fireEvent.click(screen.getByRole('tab', { name: 'Hugging Face' }))
    await waitFor(() => expect(storeUrls().at(-1)).toContain('source=hf'))
    expect(storeUrls().at(-1)).not.toContain('verifiedOnly')
    expect(screen.queryByRole('checkbox', { name: 'OVS verified' })).toBeNull()
    fireEvent.click(screen.getByRole('tab', { name: 'All' }))
    expect((screen.getByRole('checkbox', { name: 'OVS verified' }) as HTMLInputElement).checked).toBe(true)
  })

  it('a Hugging Face result says under Details that OVS did not check it; a model with code asks first, then installs with allowCode', async () => {
    reply = (url) =>
      url.includes('source=hf')
        ? {
            system: SYSTEM,
            cards: [
              card({ id: 'hf--zhengpeng7--birefnet', name: 'BiRefNet', source: 'huggingface', repo: 'ZhengPeng7/BiRefNet', runner: 'matte', kind: 'matte', sizeGb: 0.4, downloads: 391655, remoteCode: true,
                verdict: { status: 'installable', reasons: reasons({ verified: false, remoteCode: true, runner: 'matte', license: 'mit' }) } }),
            ],
          }
        : { system: SYSTEM, cards: [] }
    const closed = vi.fn()
    render(<ModelStore onClose={closed} />)
    fireEvent.click(screen.getByRole('tab', { name: 'Hugging Face' }))
    fireEvent.change(screen.getByRole('searchbox', { name: 'Search models' }), { target: { value: 'background' } })
    const c = (await screen.findByText('BiRefNet')).closest('[data-testid=store-card]') as HTMLElement
    fireEvent.click(within(c).getByRole('button', { name: 'Details' }))
    expect(within(c).getByText('Not checked by OVS')).toBeTruthy()
    expect(within(c).getByText('Runs its own Python code on this PC')).toBeTruthy()
    // One primary per view (DESIGN.md §2): a card's Install is not it.
    expect(within(c).getByRole('button', { name: 'Install' }).classList.contains('primary')).toBe(false)
    fireEvent.click(within(c).getByRole('button', { name: 'Install' }))
    const confirm = screen.getByRole('alertdialog')
    expect(confirm.textContent).toContain('ZhengPeng7/BiRefNet')
    expect(calls.some((x) => x.url === '/api/models/hf/install')).toBe(false)
    // It has its own backdrop: a press beside it, or Escape, closes only it.
    expect(document.activeElement).toBe(within(confirm).getByRole('button', { name: 'Cancel' }))
    const behind = confirm.parentElement!
    expect(behind.className).toBe('dialog-backdrop')
    fireEvent.pointerDown(behind)
    fireEvent.click(behind)
    expect(closed).not.toHaveBeenCalled()
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull())
    fireEvent.click(within(c).getByRole('button', { name: 'Install' }))
    fireEvent.keyDown(screen.getByRole('alertdialog'), { key: 'Escape' })
    expect(closed).not.toHaveBeenCalled()
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull())
    fireEvent.click(within(c).getByRole('button', { name: 'Install' }))
    fireEvent.click(within(screen.getByRole('alertdialog')).getByRole('button', { name: 'Install anyway' }))
    await waitFor(() =>
      expect(calls.find((x) => x.url === '/api/models/hf/install')?.body).toEqual({ repo: 'ZhengPeng7/BiRefNet', allowCode: true, actor: { kind: 'human', name: 'user' } }),
    )
    await waitFor(() => expect(storeUrls().some((u) => u.includes('q=background'))).toBe(true))
  })

  it('says when Hugging Face cannot be reached, and still lists the rest', async () => {
    reply = () => ({ system: SYSTEM, cards: [card({ id: 'z-image-turbo', name: 'Z-Image Turbo' })], hfError: 'Hugging Face did not answer: 503' })
    render(<ModelStore onClose={() => {}} />)
    expect(await screen.findByText(/Hugging Face can't be reached right now/)).toBeTruthy()
    expect(screen.getByText('Z-Image Turbo')).toBeTruthy()
  })

  it('shows what is here at once while Hugging Face is searched, and says when results could not be read', async () => {
    let release: (v: unknown) => void = () => {}
    reply = (url) =>
      url.includes('noHf=1')
        ? { system: SYSTEM, cards: [card({ id: 'z-image-turbo', name: 'Z-Image Turbo' })] }
        : url.includes('q=sam')
          ? new Promise((r) => (release = r))
          : { system: SYSTEM, cards: [] }
    render(<ModelStore onClose={() => {}} />)
    fireEvent.change(screen.getByRole('searchbox', { name: 'Search models' }), { target: { value: 'sam' } })
    expect(await screen.findByText('Searching Hugging Face…')).toBeTruthy()
    expect(await screen.findByText('Z-Image Turbo')).toBeTruthy()
    act(() => release({ system: SYSTEM, cards: [card({ id: 'hf--sam', name: 'SAM 2.1', source: 'huggingface' })], hfMissing: 2 }))
    expect(await screen.findByText('SAM 2.1')).toBeTruthy()
    expect(screen.queryByText('Searching Hugging Face…')).toBeNull()
    expect(screen.getByText(/2 results from Hugging Face could not be read/)).toBeTruthy()
  })

  it('a model OVS cannot run shows no size', async () => {
    reply = () => ({ system: SYSTEM, cards: [card({ id: 'x', name: 'Odd model', sizeGb: 0, source: 'huggingface', verdict: { status: 'unsupportedModel', reasons: reasons() } })] })
    render(<ModelStore onClose={() => {}} />)
    const c = (await screen.findByText('Odd model')).closest('li')!
    expect(c.textContent).not.toContain('0\u00a0GB')
  })

  it('updates the verified list on request', async () => {
    const before = reply
    reply = (url: string) => ({ ...(before as (u: string) => object)(url), list: { generated: null, at: 1, coming: false, leftOut: [] } })
    render(<ModelStore onClose={() => {}} />)
    await screen.findByText('Z-Image Turbo')
    const asked = storeUrls().length
    fireEvent.click(screen.getByRole('button', { name: 'Refresh' }))
    await waitFor(() => expect(calls.some((c) => c.method === 'POST' && c.url === '/api/models/registry/refresh')).toBe(true))
    await waitFor(() => expect(storeUrls().length).toBeGreaterThan(asked))
  })

  it('says before the download that the parts waiting in RAM have no room, and which setting makes it', async () => {
    reply = () => ({ system: SYSTEM, cards: [
      card({ id: 'waits', name: 'Waits in RAM', kind: 'video', sizeGb: 46, vramGb: 23, verdict: { status: 'tooBig', reasons: reasons({ gpu: { needGb: 23, haveGb: 24, name: 'RTX', fit: 'noRam' }, ramGb: 32, shortOfRam: { needGb: 18.4, mayGb: 16, enoughWithMore: true } }) } }),
    ] })
    render(<ModelStore onClose={() => {}} />)
    const waits = (await screen.findByText('Waits in RAM')).closest('[data-testid=store-card]') as HTMLElement
    expect(within(waits).getByText('Its parts that wait in RAM need 18.4 GB, and models may use 16 GB of it. Set “RAM for waiting models” to More in Settings.')).toBeTruthy()
    expect((within(waits).getByRole('button', { name: 'Install' }) as HTMLButtonElement).disabled).toBe(true)
  })

  it('reads in Korean', async () => {
    act(() => useStudio.setState({ lang: 'ko' }))
    render(<ModelStore onClose={() => {}} />)
    expect(await screen.findByText('이 PC에서 실행 불가')).toBeTruthy()
    expect(screen.getAllByText('설치됨').at(-1)).toBeTruthy()
    expect(screen.getByRole('dialog', { name: '모델 라이브러리' })).toBeTruthy()
  })

  it('says what a model does in Korean when the card has it, else in English', async () => {
    act(() => useStudio.setState({ lang: 'ko' }))
    reply = () => ({
      system: SYSTEM,
      cards: [
        card({ id: 'lama', name: 'LaMa', summary: 'Paints a masked object out.', summaryKo: '마스크한 물체를 지워요.' }),
        card({ id: 'other', name: 'Other', summary: 'Only English here. The rest waits under Details.' }),
      ],
    })
    render(<ModelStore onClose={() => {}} />)
    expect(await screen.findByText('마스크한 물체를 지워요.')).toBeTruthy()
    expect(screen.queryByText('Paints a masked object out.')).toBeNull()
    expect(screen.getByText('Only English here.')).toBeTruthy()
  })

  it('lists agent-made models, and one that is not working yet with its error and Remove', async () => {
    reply = () => ({
      system: SYSTEM,
      cards: [
        card({ id: 'musicgen-small', name: 'MusicGen small', kind: 'audio', source: 'agent', agentState: 'working', verdict: { status: 'ready', reasons: reasons({ verified: false }) } }),
        card({ id: 'voice-model', name: 'Voice model', kind: 'audio', source: 'agent', agentState: 'notWorkingYet', agentError: 'boom: no module named scipy', verdict: { status: 'installable', reasons: reasons({ verified: false }) } }),
      ],
    })
    render(
      <>
        <ModelStore onClose={() => undefined} />
        <ConfirmDialog />
      </>,
    )
    const cards = await screen.findAllByTestId('store-card')
    const music = cards.find((c) => c.textContent?.includes('MusicGen small'))!
    expect(music.textContent).toContain('Made by your agent')
    expect(music.textContent).not.toContain('OVS verified')
    const voice = cards.find((c) => c.textContent?.includes('Voice model'))!
    expect(voice.textContent).toContain('Not working yet')
    expect(voice.textContent).toContain('Last try: This job failed.')
    expect(voice.textContent).not.toContain('boom')
    fireEvent.click(within(voice).getAllByRole('button', { name: 'Details' })[0]!)
    expect(voice.textContent).toContain('boom: no module named scipy')
    expect(within(voice).queryByRole('button', { name: 'Install' })).toBeNull()
    fireEvent.click(within(voice).getByRole('button', { name: 'Remove' }))
    expect(calls.some((c) => c.method === 'DELETE')).toBe(false)
    fireEvent.click(within(await screen.findByRole('dialog', { name: "Remove Voice model from this computer? Your agent made it, so it can't be downloaded again." })).getByRole('button', { name: 'Remove' }))
    await waitFor(() => expect(calls.some((c) => c.method === 'DELETE' && c.url === '/api/models/voice-model')).toBe(true))
  })

  it('marks an agent-made model that loads its decoder in half precision, in both languages', async () => {
    reply = () => ({
      system: SYSTEM,
      cards: [
        card({ id: 'hissy', name: 'Hissy music', kind: 'audio', source: 'agent', agentState: 'working', note: 'Load the decoder (VAE/vocoder) in float32.', verdict: { status: 'ready', reasons: reasons({ verified: false }) } }),
        card({ id: 'clean', name: 'Clean music', kind: 'audio', source: 'agent', agentState: 'working', verdict: { status: 'ready', reasons: reasons({ verified: false }) } }),
      ],
    })
    render(<ModelStore onClose={() => undefined} />)
    const cards = await screen.findAllByTestId('store-card')
    const hissy = cards.find((c) => c.textContent?.includes('Hissy music'))!
    const clean = cards.find((c) => c.textContent?.includes('Clean music'))!
    expect(hissy.textContent).toContain('half precision')
    expect(clean.textContent).not.toContain('half precision')
    cleanup()
    act(() => useStudio.setState({ lang: 'ko' }))
    render(<ModelStore onClose={() => undefined} />)
    const ko = (await screen.findAllByTestId('store-card')).find((c) => c.textContent?.includes('Hissy music'))!
    expect(ko.textContent).toContain('반정밀도')
  })

  it('marks an agent-made model written by older model rules and asks the agent to update it, in both languages', async () => {
    const line = 'Free a part used once per run with report.drop after its use.'
    reply = () => ({
      system: SYSTEM,
      cards: [
        card({ id: 'old-video', name: 'Old video model', kind: 'video', source: 'agent', agentState: 'working', rulesBehind: [line], verdict: { status: 'ready', reasons: reasons({ verified: false }) } }),
        card({ id: 'new-video', name: 'New video model', kind: 'video', source: 'agent', agentState: 'working', verdict: { status: 'ready', reasons: reasons({ verified: false }) } }),
      ],
    })
    useStudio.setState({ agents: [{ id: 'a1', client: 'claude-desktop', connectedAt: '' }] })
    render(<ModelStore onClose={() => undefined} />)
    const cards = await screen.findAllByTestId('store-card')
    const old = cards.find((c) => c.textContent?.includes('Old video model'))!
    const fresh = cards.find((c) => c.textContent?.includes('New video model'))!
    expect(old.textContent).toContain('Made with older model rules')
    expect(old.textContent).toContain(line)
    expect(fresh.textContent).not.toContain('older model rules')
    fireEvent.click(within(old).getByRole('button', { name: 'Update' }))
    expect(useStudio.getState().agentDraft).toContain('Old video model')
    expect(useStudio.getState().agentOpen).toBe(true)
    cleanup()
    act(() => useStudio.setState({ lang: 'ko' }))
    render(<ModelStore onClose={() => undefined} />)
    const ko = (await screen.findAllByTestId('store-card')).find((c) => c.textContent?.includes('Old video model'))!
    expect(ko.textContent).toContain('예전 모델 규칙')
  })

  it('says what a connection leaves out of its model, and asks the agent to add it', async () => {
    const line = 'Reference clips: not tried yet.'
    reply = () => ({
      system: SYSTEM,
      cards: [
        card({ id: 'ref-video', name: 'Reference video', kind: 'video', source: 'agent', agentState: 'working', installed: true, leavesOut: [line], verdict: { status: 'ready', reasons: reasons({ verified: false }) } }),
        card({ id: 'whole-video', name: 'Whole video', kind: 'video', source: 'agent', agentState: 'working', installed: true, verdict: { status: 'ready', reasons: reasons({ verified: false }) } }),
      ],
    })
    useStudio.setState({ agents: [{ id: 'a1', client: 'claude-desktop', connectedAt: '' }] })
    render(<ModelStore onClose={() => undefined} />)
    const cards = await screen.findAllByTestId('store-card')
    const ref = cards.find((c) => c.textContent?.includes('Reference video'))!
    expect(ref.textContent).toContain('Missing:')
    expect(ref.textContent).toContain(line)
    expect(cards.find((c) => c.textContent?.includes('Whole video'))!.textContent).not.toContain('Missing:')
    fireEvent.click(within(ref).getByRole('button', { name: 'Ask agent' }))
    expect(useStudio.getState().agentDraft).toContain('Reference video')
    expect(useStudio.getState().agentDraft).toContain('leavesOut')
  })

  it('groups what models do as designed, audio, voice, music, upscale and interpolate included', async () => {
    render(<ModelStore onClose={() => undefined} />)
    await screen.findAllByTestId('store-card')
    const nav = screen.getByRole('tablist', { name: 'Model library sections' })
    for (const heading of ['Generate', 'VFX', 'Quality', 'Audio']) expect(nav.textContent).toContain(heading)
    for (const tab of ['Images', 'Video', 'Sound', 'Masks', 'Background removal', 'Depth', 'Upscale', 'Smooth slow motion', 'Speech to text', 'Voice', 'Music'])
      expect(within(nav).getByRole('tab', { name: tab })).toBeTruthy()
    // One row a job: not a second one for what Hugging Face calls it.
    for (const twin of ['Video upscaling', 'Frame interpolation']) expect(within(nav).queryByRole('tab', { name: twin })).toBeNull()
    reply = () => ({ system: SYSTEM, cards: [] })
    fireEvent.click(within(nav).getByRole('tab', { name: 'Music' }))
    await waitFor(() => expect(storeUrls().some((u) => u.includes('capability=music'))).toBe(true))
    // Nothing yet for it: the agent can make a model work (the shared empty state, with the way to the agent).
    const said = await screen.findByText(/Your agent can find one/)
    const empty = said.closest('.empty-state') as HTMLElement
    expect(empty).toBeTruthy()
    expect(within(empty).getByRole('button', { name: /agent/ })).toBeTruthy()
  })

  it('shows a licence only where it limits something: the use, or credit when asked', async () => {
    reply = () => ({
      system: SYSTEM,
      cards: [
        card({ id: 'a', name: 'Free one', license: 'Apache-2.0', commercial: true, label: { use: 'commercial', credit: false } }),
        card({ id: 'b', name: 'Research one', license: 'cc-by-nc-4.0', commercial: false, label: { use: 'nonCommercial', credit: true } }),
        card({ id: 'c', name: 'Unclear one', license: 'other', commercial: null }),
        card({ id: 'd', name: 'Credit one', license: 'cc-by-4.0', commercial: true }),
      ],
    })
    render(<ModelStore onClose={() => undefined} />)
    const cards = await screen.findAllByTestId('store-card')
    const text = (name: string) => cards.find((c) => c.textContent?.includes(name))!.textContent
    expect(cards.find((c) => c.textContent?.includes('Free one'))!.querySelector('.licence-badge')).toBeNull()
    expect(text('Research one')).toContain('Non-commercial')
    expect(text('Research one')).toContain('Credit required')
    // No label from the core: read from the licence and its commercial flag.
    expect(text('Unclear one')).toContain('Check licence')
    expect(text('Credit one')).toContain('Credit required')
    expect(text('Free one')).not.toContain('Licence: ')
  })
})

describe('gated models', () => {
  it('a card that needs the Hugging Face account offers Settings › Accounts', async () => {
    reply = () => ({
      system: SYSTEM,
      cards: [card({ id: 'flux', name: 'FLUX.1-dev', source: 'huggingface', repo: 'black-forest-labs/FLUX.1-dev', verdict: { status: 'needsAccount', reasons: reasons({ gated: true }) } })],
    })
    render(<ModelStore onClose={() => undefined} />)
    const flux = (await screen.findAllByTestId('store-card')).find((c) => c.textContent?.includes('FLUX.1-dev'))!
    expect(within(flux).getByRole('button', { name: 'Open Accounts' })).toBeTruthy()
  })
})

// Stage 2b: a Hugging Face card says whether the model runs on this PC (the best version for it) and how it connects:
// Runs on this PC, Needs the agent or Can't run here (spec "Bringing a Hugging Face model in").
describe('Hugging Face cards: will it run here, and how it connects', () => {
  const verdict = (status: string, o: Record<string, unknown> = {}) => ({ status, reasons: reasons({ verified: false, ...o }) })
  const version = (id: string, label: string, sizeGb: number, vramGb: number, status = 'installable') => ({
    id, label, precision: id, sizeGb, vramGb,
    verdict: verdict(status, { gpu: { needGb: vramGb, haveGb: 31.8, name: 'RTX', fit: status === 'tooBig' ? 'tooBig' : 'fits' } }),
  })
  const READY = {
    repo: 'acme/flux', connect: 'ready', why: null, task: 'image', best: 'fp8', license: 'apache-2.0', commercial: true, gated: false,
    versions: [version('bf16', 'BF16', 33, 40, 'tooBig'), version('fp8', 'FP8', 17, 20), version('q4', 'GGUF Q4', 9.42, 10)],
  }
  const AGENT = { repo: 'acme/odd', connect: 'agent', why: 'its pipeline class OddPipeline is not one OVS knows', task: null, best: null, versions: [], license: 'mit', commercial: true, gated: false }
  const READY_ODD = { ...READY, repo: 'acme/odd' }
  const CANT = { repo: 'acme/text', connect: 'cantRun', why: 'it makes text, which OVS has no place for', task: null, best: null, versions: [], license: 'mit', commercial: true, gated: false }
  const hfCard = (repo: string, o: Record<string, unknown> = {}) =>
    card({ id: `hf--${repo.replace('/', '--')}`, name: repo.split('/')[1], source: 'huggingface', repo, runner: null, downloads: 10, verdict: verdict('unsupportedModel'), ...o })
  let inspections: Record<string, unknown>
  let installAnswer: (() => Response) | null
  /** Where the user talks to an agent (as `/api/settings` answers): by default in its own app, where one counts only
   *  while it is connected. */
  let settings: Record<string, unknown>
  const SETTINGS = (o: Record<string, unknown> = {}) => ({
    agent: 'claude', talk: 'ownApp', customCommand: null, autoApproveOvsTools: true, claudeAuth: 'plan', keys: { anthropic: false, openai: false }, ...o,
  })
  const inspectUrls = () => calls.filter((c) => c.url.startsWith('/api/models/hf/inspect')).map((c) => c.url)
  const installs = () => calls.filter((c) => c.method === 'POST' && c.url === '/api/models/hf/install')
  beforeEach(() => {
    inspections = { 'acme/flux': READY, 'acme/odd': AGENT, 'acme/text': CANT }
    installAnswer = null
    settings = SETTINGS()
    localStorage.clear()
    useStudio.setState({ agents: [], agentSettings: null, agentOpen: false, agentDraft: null, chat: { status: { state: 'idle', agent: null, authMethods: [], error: null, queued: 0 }, entries: [] } })
    const base = globalThis.fetch
    vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
      const u = String(url)
      if (u.startsWith('/api/models/hf/inspect')) {
        calls.push({ method: 'GET', url: u, body: undefined })
        const repo = new URLSearchParams(u.split('?')[1]).get('repo')!
        const v = inspections[repo]
        if (v instanceof Promise) return new Response(JSON.stringify(await v), { status: 200 })
        return v ? new Response(JSON.stringify(v), { status: 200 }) : new Response(JSON.stringify({ error: { code: 'HubUnavailable', message: 'no' } }), { status: 502 })
      }
      if (u === '/api/settings') return new Response(JSON.stringify(settings), { status: 200 })
      if (u === '/api/models/hf/install' && installAnswer) {
        calls.push({ method: 'POST', url: u, body: init?.body ? JSON.parse(init.body) : undefined })
        return installAnswer()
      }
      return base(url, init as RequestInit)
    })
  })
  const cardOf = async (name: string) => (await screen.findByText(name)).closest('[data-testid=store-card]') as HTMLElement

  it('a_ready_card_says_its_best_versions_size_and_installs_it', async () => {
    reply = () => ({ system: SYSTEM, cards: [hfCard('acme/flux', { verdict: verdict('installable'), runner: 'diffusers-text-to-image' })] })
    render(<ModelStore onClose={() => {}} />)
    const c = await cardOf('flux')
    expect(await within(c).findByText('Runs on this PC')).toBeTruthy()
    expect(within(c).getByText('17 GB')).toBeTruthy()
    expect(within(c).queryByText('Not supported by OVS yet')).toBeNull()
    fireEvent.click(within(c).getByRole('button', { name: 'Install' }))
    await waitFor(() => expect(installs()[0]?.body).toEqual({ repo: 'acme/flux', version: 'fp8', actor: { kind: 'human', name: 'user' } }))
  })

  it('the_details_list_each_version_with_its_verdict', async () => {
    reply = () => ({ system: SYSTEM, cards: [hfCard('acme/flux')] })
    render(<ModelStore onClose={() => {}} />)
    const c = await cardOf('flux')
    await within(c).findByText('17 GB')
    const toggle = within(c).getByRole('button', { name: 'Details' })
    expect(within(c).queryByTestId('store-versions')).toBeNull()
    fireEvent.click(toggle)
    const rows = within(within(c).getByTestId('store-versions')).getAllByRole('listitem')
    expect(rows.map((r) => r.querySelector('.store-version-name')?.textContent)).toEqual(['BF16', 'FP8', 'GGUF Q4'])
    expect(rows[0]!.textContent).toContain('33\u00a0GB')
    expect(rows[0]!.textContent).toContain('Too big for this PC')
    expect(rows[2]!.textContent).toContain('9.4\u00a0GB')
    expect(rows[2]!.textContent).toContain('Runs on this PC')
    expect(within(rows[0]!).queryByRole('button', { name: 'Install' })).toBeNull()
    // The best one is the card's own button.
    expect(within(rows[1]!).queryByRole('button', { name: 'Install' })).toBeNull()
    fireEvent.click(within(rows[2]!).getByRole('button', { name: 'Install' }))
    await waitFor(() => expect(installs()[0]?.body).toEqual({ repo: 'acme/flux', version: 'q4', actor: { kind: 'human', name: 'user' } }))
  })

  it('a_needs_the_agent_card_asks_the_agent', async () => {
    useStudio.setState({ agents: [{ id: 'a1', client: 'claude-desktop', connectedAt: '' }] })
    reply = () => ({ system: SYSTEM, cards: [hfCard('acme/odd')] })
    const onClose = vi.fn()
    render(<ModelStore onClose={onClose} />)
    const c = await cardOf('odd')
    expect(await within(c).findByText('Needs the agent')).toBeTruthy()
    fireEvent.click(within(c).getByRole('button', { name: 'Details' }))
    expect(within(c).getByText(/OddPipeline/)).toBeTruthy()
    fireEvent.click(within(c).getByRole('button', { name: 'Ask agent' }))
    expect(useStudio.getState().agentDraft).toBe('Bring in acme/odd for this PC, with every input it takes (pictures, clips, sounds, settings), and tell me what does not work here')
    expect(useStudio.getState().agentOpen).toBe(true)
    // The agent window shows over the library: the library closes.
    expect(onClose).toHaveBeenCalled()
    expect(installs()).toEqual([])
  })

  it('a_needs_the_agent_card_counts_claude_in_ovs_unless_it_waits_for_a_sign_in', async () => {
    // Claude in OVS is the agent picked: off until the first message starts it, so it takes the request.
    settings = SETTINGS({ talk: 'here' })
    reply = () => ({ system: SYSTEM, cards: [hfCard('acme/odd')] })
    render(<ModelStore onClose={() => {}} />)
    const c = await cardOf('odd')
    expect(await within(c).findByRole('button', { name: 'Ask agent' })).toBeTruthy()
    act(() => useStudio.setState({ chat: { status: { state: 'needsSignIn', agent: 'Claude Code', authMethods: [], error: null, queued: 0 }, entries: [] } }))
    expect(within(c).getByRole('button', { name: 'Connect agent' })).toBeTruthy()
  })

  it('an_agent_that_cannot_start_does_not_count', async () => {
    // Claude Code on an API key with no key saved, or "another agent" with no command: neither can take the request.
    for (const s of [SETTINGS({ talk: 'here', claudeAuth: 'apiKey' }), SETTINGS({ talk: 'here', agent: 'custom', customCommand: null })]) {
      settings = s
      reply = () => ({ system: SYSTEM, cards: [hfCard('acme/odd')] })
      render(<ModelStore onClose={() => {}} />)
      const c = await cardOf('odd')
      await within(c).findByText('Needs the agent')
      await new Promise((r) => setTimeout(r, 20))
      expect(within(c).getByRole('button', { name: 'Connect agent' })).toBeTruthy()
      cleanup()
    }
    settings = SETTINGS({ talk: 'here', claudeAuth: 'apiKey', keys: { anthropic: true, openai: false } })
    render(<ModelStore onClose={() => {}} />)
    expect(await within(await cardOf('odd')).findByRole('button', { name: 'Ask agent' })).toBeTruthy()
  })

  it('says_why_in_korean', async () => {
    act(() => useStudio.setState({ lang: 'ko' }))
    inspections['acme/odd'] = { ...AGENT, why: 'OVS does not know the pipeline OddPipeline', whyCode: 'unknownPipeline', whyParams: { class: 'OddPipeline' } }
    inspections['acme/text'] = { ...CANT, why: 'even the smallest version (GGUF Q4) needs 11.3 GB…', whyCode: 'tooBig', whyParams: { label: 'GGUF Q4', needGb: '11.3', slowGb: '5.7', haveGb: '4.0', ramGb: '8.0' } }
    reply = () => ({ system: SYSTEM, cards: [hfCard('acme/odd'), hfCard('acme/text')] })
    render(<ModelStore onClose={() => {}} />)
    const odd = await cardOf('odd')
    await within(odd).findByText('에이전트 필요')
    fireEvent.click(within(odd).getByRole('button', { name: '자세히' }))
    expect(within(odd).getByText('OVS가 모르는 파이프라인(OddPipeline)이에요.')).toBeTruthy()
    expect(odd.textContent).not.toContain('does not know')
    const text = await cardOf('text')
    expect(await within(text).findByText(/가장 작은 버전\(GGUF Q4\)도 GPU 메모리가 11.3 GB, 느리게 돌려도 5.7 GB 필요해요/)).toBeTruthy()
  })

  it('an_install_refused_for_the_agent_says_why_in_korean', async () => {
    act(() => useStudio.setState({ lang: 'ko' }))
    inspections = {}
    installAnswer = () =>
      new Response(JSON.stringify({ error: { code: 'NeedsAgent', message: 'OVS cannot wire acme/odd by itself: …', whyCode: 'componentWeights', whyParams: { name: 'transformer' } } }), { status: 409 })
    reply = () => ({ system: SYSTEM, cards: [hfCard('acme/odd', { verdict: verdict('installable'), runner: 'diffusers-text-to-image' })] })
    render(<ModelStore onClose={() => {}} />)
    const c = await cardOf('odd')
    await waitFor(() => expect(inspectUrls().length).toBe(2))
    fireEvent.click(within(c).getByRole('button', { name: '설치' }))
    expect(await within(c).findByText('에이전트 필요')).toBeTruthy()
    fireEvent.click(within(c).getByRole('button', { name: '자세히' }))
    expect(within(c).getByText(/transformer/).textContent).not.toContain('OVS cannot wire')
  })

  it('an_install_refused_because_the_repo_moved_says_so_in_korean', async () => {
    act(() => useStudio.setState({ lang: 'ko', toast: null }))
    installAnswer = () =>
      new Response(JSON.stringify({ error: { code: 'RepoMoved', message: 'acme/flux changed on Hugging Face since flux was installed (commit 1111111 is now 2222222)…' } }), { status: 409 })
    reply = () => ({ system: SYSTEM, cards: [hfCard('acme/flux', { verdict: verdict('installable'), runner: 'diffusers-text-to-image' })] })
    render(<ModelStore onClose={() => {}} />)
    const c = await cardOf('flux')
    await within(c).findByText('17 GB')
    fireEvent.click(within(c).getByRole('button', { name: '설치' }))
    await waitFor(() => expect(useStudio.getState().toast).toBe('설치한 뒤에 모델이 바뀌었어요. 업데이트하려면 지우고 다시 설치하세요.'))
  })

  it('the_stores_other_refusals_are_said_in_the_users_words', async () => {
    reply = () => ({ system: SYSTEM, cards: [hfCard('acme/flux', { verdict: verdict('installable'), runner: 'diffusers-text-to-image' })] })
    render(<ModelStore onClose={() => {}} />)
    const c = await cardOf('flux')
    await within(c).findByText('17 GB')
    const button = within(c).getByRole('button', { name: 'Install' })
    for (const [code, said] of [
      ['UnsupportedHere', "OVS can't run this model on this PC."],
      ['AlreadyInstalled', "It's already installed and ready."],
      ['Busy', "It's in use right now. Try again when that ends."],
      ['Invalid', "That version isn't offered for this model any more. Check the model again."],
    ]) {
      act(() => useStudio.setState({ toast: null }))
      installAnswer = () => new Response(JSON.stringify({ error: { code, message: `core words for ${code}` } }), { status: code === 'Invalid' ? 400 : 409 })
      fireEvent.click(button)
      await waitFor(() => expect(useStudio.getState().toast).toBe(said))
    }
  })

  it('a_failed_inspection_is_tried_again_once_and_never_says_not_supported_for_images', async () => {
    let n = 0
    inspections = {}
    const base = globalThis.fetch
    vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
      if (String(url).startsWith('/api/models/hf/inspect')) n++
      return base(url, init)
    })
    reply = () => ({ system: SYSTEM, cards: [hfCard('acme/pic', { kind: 'text-to-image' })] })
    render(<ModelStore onClose={() => {}} />)
    const c = await cardOf('pic')
    expect(await within(c).findByText("Couldn't check how it runs here")).toBeTruthy()
    expect(n).toBe(2)
    expect(within(c).queryByText('Not supported by OVS yet')).toBeNull()
    fireEvent.click(within(c).getByRole('button', { name: 'Check again' }))
    await waitFor(() => expect(n).toBe(4))
  })

  it('an_answer_from_before_the_account_changed_is_dropped', async () => {
    let first: (v: unknown) => void = () => {}
    inspections = { 'acme/odd': new Promise((r) => (first = r)) }
    reply = () => ({ system: SYSTEM, cards: [hfCard('acme/odd')] })
    render(<ModelStore onClose={() => {}} />)
    const c = await cardOf('odd')
    await waitFor(() => expect(inspectUrls().length).toBe(1))
    inspections = { 'acme/odd': READY_ODD }
    act(() => {
      window.dispatchEvent(new CustomEvent('ovs:account', { detail: { account: { connected: true } } }))
    })
    await waitFor(() => expect(inspectUrls().length).toBe(2))
    expect(await within(c).findByText('Runs on this PC')).toBeTruthy()
    act(() => first(AGENT))
    await new Promise((r) => setTimeout(r, 20))
    expect(within(c).getByText('Runs on this PC')).toBeTruthy()
    expect(within(c).queryByText('Needs the agent')).toBeNull()
  })

  it('with_no_agent_it_says_how_to_connect', async () => {
    reply = () => ({ system: SYSTEM, cards: [hfCard('acme/odd')] })
    render(<ModelStore onClose={() => {}} />)
    const c = await cardOf('odd')
    expect(await within(c).findByText('Needs the agent')).toBeTruthy()
    expect(within(c).queryByRole('button', { name: 'Ask agent' })).toBeNull()
    fireEvent.click(within(c).getByRole('button', { name: 'Connect agent' }))
    expect(useStudio.getState().agentOpen).toBe(true)
    expect(installs()).toEqual([])
  })

  it('an_install_the_core_sends_to_the_agent_shows_the_agent_path', async () => {
    inspections = {}
    installAnswer = () => new Response(JSON.stringify({ error: { code: 'NeedsAgent', message: 'OVS cannot wire acme/odd by itself: it has two denoisers. Ask the agent to bring it in for this PC.' } }), { status: 409 })
    useStudio.setState({ agents: [{ id: 'a1', client: 'claude-desktop', connectedAt: '' }] })
    reply = () => ({ system: SYSTEM, cards: [hfCard('acme/odd', { verdict: verdict('installable'), runner: 'diffusers-text-to-image' })] })
    render(<ModelStore onClose={() => {}} />)
    const c = await cardOf('odd')
    // Hugging Face did not answer: asked once more, then the quick verdict stays.
    await waitFor(() => expect(inspectUrls().length).toBe(2))
    fireEvent.click(within(c).getByRole('button', { name: 'Install' }))
    expect(await within(c).findByText('Needs the agent')).toBeTruthy()
    expect(within(c).getByRole('button', { name: 'Ask agent' })).toBeTruthy()
  })

  it('a_cant_run_card_says_why', async () => {
    reply = () => ({ system: SYSTEM, cards: [hfCard('acme/text')] })
    render(<ModelStore onClose={() => {}} />)
    const c = await cardOf('text')
    expect(await within(c).findByText("Can't run here")).toBeTruthy()
    expect(within(c).getByText(/it makes text, which OVS has no place for/)).toBeTruthy()
    expect(within(c).queryByText('Not supported by OVS yet')).toBeNull()
    expect(within(c).queryByRole('button', { name: /^Install/ })).toBeNull()
  })

  it('a_failed_trial_shows_on_the_card', async () => {
    reply = () => ({ system: SYSTEM, cards: [card({ id: 'hf--acme--flux', name: 'flux', source: 'huggingface', repo: 'acme/flux', trialError: 'CUDA out of memory', verdict: verdict('ready') })] })
    render(<ModelStore onClose={() => {}} />)
    const c = await cardOf('flux')
    expect(c.textContent).toContain('Its first try on this PC failed. The graphics card ran out of memory.')
    expect(c.textContent).not.toContain('CUDA')
  })

  it('the_hugging_face_section_explains_first', async () => {
    reply = () => ({ system: SYSTEM, cards: [] })
    render(<ModelStore onClose={() => {}} />)
    expect(screen.queryByRole('region', { name: 'Models from Hugging Face' })).toBeNull()
    fireEvent.click(screen.getByRole('tab', { name: 'Hugging Face' }))
    const ex = screen.getByRole('region', { name: 'Models from Hugging Face' })
    for (const label of ['Runs on this PC', 'Needs the agent']) expect(within(ex).getByText(label)).toBeTruthy()
    expect(ex.textContent).toContain('asks before it downloads')
    expect(await within(ex).findByText('No agent is connected now.')).toBeTruthy()
    fireEvent.click(within(ex).getByRole('button', { name: 'Connect agent' }))
    expect(useStudio.getState().agentOpen).toBe(true)
    act(() => useStudio.setState({ agents: [{ id: 'a1', client: 'claude-desktop', connectedAt: '' }] }))
    expect(within(ex).getByText('An agent is connected.')).toBeTruthy()
    expect(within(ex).queryByRole('button', { name: 'Connect agent' })).toBeNull()
    fireEvent.click(within(ex).getByRole('button', { name: 'Got it' }))
    expect(screen.queryByRole('region', { name: 'Models from Hugging Face' })).toBeNull()
    expect(localStorage.getItem('ovs.hfExplainer')).toBe('dismissed')
    cleanup()
    render(<ModelStore onClose={() => {}} />)
    fireEvent.click(screen.getByRole('tab', { name: 'Hugging Face' }))
    expect(screen.queryByRole('region', { name: 'Models from Hugging Face' })).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: 'How it works' }))
    expect(screen.getByRole('region', { name: 'Models from Hugging Face' })).toBeTruthy()
  })

  it('inspects_only_cards_in_view_four_at_a_time', async () => {
    const seen: ((e: { isIntersecting: boolean; target: Element }[]) => void)[] = []
    const watched: Element[] = []
    class IO {
      constructor(private cb: (e: { isIntersecting: boolean; target: Element }[]) => void) {
        seen.push(cb)
      }
      observe(el: Element) {
        watched.push(el)
        // The last two cards are out of view.
        const visible = !['acme/m10', 'acme/m11'].includes(el.querySelector('.store-card-repo')?.textContent ?? '')
        this.cb([{ isIntersecting: visible, target: el }])
      }
      unobserve() {}
      disconnect() {}
    }
    vi.stubGlobal('IntersectionObserver', IO)
    const release: Record<string, (v: unknown) => void> = {}
    const repos = Array.from({ length: 12 }, (_, i) => `acme/m${i}`)
    inspections = Object.fromEntries(repos.map((r) => [r, new Promise((res) => (release[r] = res))]))
    reply = () => ({ system: SYSTEM, cards: repos.map((r) => hfCard(r)) })
    render(<ModelStore onClose={() => {}} />)
    await screen.findByText('m0')
    await waitFor(() => expect(inspectUrls().length).toBe(4))
    await new Promise((r) => setTimeout(r, 20))
    expect(inspectUrls().length).toBe(4)
    for (let round = 0; round < 3; round++) {
      const asked = inspectUrls().map((u) => decodeURIComponent(u.split('repo=')[1]!))
      act(() => asked.forEach((r) => release[r]!({ ...AGENT, repo: r })))
      await waitFor(() => expect(inspectUrls().length).toBe(Math.min(10, 4 * (round + 2))))
    }
    // Out of view: never asked.
    expect(inspectUrls().some((u) => u.includes('m10') || u.includes('m11'))).toBe(false)
    expect(watched.length).toBeGreaterThanOrEqual(12)
  })

  it('reads in Korean', async () => {
    act(() => useStudio.setState({ lang: 'ko' }))
    reply = () => ({ system: SYSTEM, cards: [hfCard('acme/flux'), hfCard('acme/odd')] })
    render(<ModelStore onClose={() => {}} />)
    const c = await cardOf('flux')
    expect(await within(c).findByText('이 PC에서 실행 가능')).toBeTruthy()
    expect(within(c).getByRole('button', { name: '설치' })).toBeTruthy()
    const odd = await cardOf('odd')
    expect(await within(odd).findByText('에이전트 필요')).toBeTruthy()
    expect(within(odd).getByRole('button', { name: '에이전트 연결' })).toBeTruthy()
  })
})

describe('Model library: more from Hugging Face', () => {
  it('when Hugging Face has more, the next page joins the list at the end of it', async () => {
    reply = (url) =>
      url.includes('page=1')
        ? { system: SYSTEM, cards: [card({ id: 'hf--b--two', name: 'Two', source: 'huggingface', repo: 'b/two' })] }
        : { system: SYSTEM, cards: [card({ id: 'hf--a--one', name: 'One', source: 'huggingface', repo: 'a/one' })], hfMore: true }
    render(<ModelStore onClose={() => {}} />)
    fireEvent.click(await screen.findByRole('tab', { name: 'Hugging Face' }))
    fireEvent.click(await screen.findByRole('button', { name: 'More from Hugging Face' }))
    expect(await screen.findByText('Two')).toBeTruthy()
    expect(screen.getByText('One')).toBeTruthy()
    expect(storeUrls().some((u) => u.includes('source=hf') && u.includes('page=1'))).toBe(true)
    // That page was the last: no button to ask for more.
    expect(screen.queryByRole('button', { name: 'More from Hugging Face' })).toBeNull()
  })
})

describe('A PC with no GPU OVS can use', () => {
  it('says a model runs on the CPU, slower, and why one does not run here, in both languages', async () => {
    const { mainReason } = await import('../src/panels/ModelStore')
    const { gpuLine } = await import('../src/panels/GeneratePanel')
    const { en } = await import('../src/i18n/en')
    const { ko } = await import('../src/i18n/ko')
    const onCpu = (status: string, fit: string, name = '') =>
      card({ verdict: { status, reasons: reasons({ gpu: { needGb: 6, haveGb: 0, name, fit }, platform: 'windows-none', platformStatus: fit === 'cpu' ? 'slower' : 'unknown' }) } }) as never
    expect(mainReason(onCpu('slow', 'cpu'), en)).toBe(en.modelStore.because.cpu)
    // A Hugging Face model of a runner that runs on the CPU, never tried there: it says so.
    const untested = card({ verdict: { status: 'slow', reasons: reasons({ gpu: { needGb: 1, haveGb: 0, name: '', fit: 'cpu' }, platform: 'windows-none', platformStatus: 'untested' }) } }) as never
    expect(mainReason(untested, en)).toBe(en.modelStore.because.cpuUntested)
    expect(en.modelStore.because.cpuUntested).toMatch(/not tried on the CPU/i)
    expect(ko.modelStore.because.cpuUntested).toMatch(/CPU/)
    expect(mainReason(onCpu('unsupportedHere', 'none'), en)).toBe(en.modelStore.because.noGpu)
    // Only NVIDIA is supported for now: an AMD or Intel GPU reads the same as none.
    expect(mainReason(onCpu('unsupportedHere', 'none', 'AMD Radeon RX 7900 XTX'), en)).toBe(en.modelStore.because.noGpu)
    expect(en.modelStore.because.cpu).toMatch(/CPU/)
    expect(ko.modelStore.because.cpu).toMatch(/CPU/)
    // The Generate tab's line about this PC's GPU.
    expect(gpuLine({ vendor: 'nvidia', name: 'RTX', vramGb: 31.8 }, en)).toBe(en.generate.gpu('RTX', 31.8))
    expect(gpuLine({ vendor: 'amd', name: 'AMD Radeon RX 7900 XTX', vramGb: 24 }, en)).toBe(en.generate.noGpu)
    expect(gpuLine({ vendor: 'intel', name: 'Intel(R) Arc(TM) A770 Graphics', vramGb: 16 }, en)).toBe(en.generate.noGpu)
    expect('gpuNotYet' in en.generate || 'gpuNotYet' in en.modelStore.because).toBe(false)
    expect(gpuLine({ vendor: 'none', name: '', vramGb: 0 }, en)).toBe(en.generate.noGpu)
    expect(en.generate.noGpu).not.toMatch(/NVIDIA GPU for now/)
    expect(en.generate.fit.cpu).toMatch(/CPU/)
    expect(ko.generate.fit.cpu).toMatch(/CPU/)
  })
})
