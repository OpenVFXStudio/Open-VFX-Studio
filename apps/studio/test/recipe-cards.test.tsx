// Recipe cards in the studio (stage 3a, Decision 5): a context menu on Media items and timeline clips whose asset has a
// card (Make again, More like this, Change the prompt…, Show recipe); disabled with a reason without one; a variant
// not installed asks to install it or use what is here; Change the prompt fills the Generate form; Show recipe is a
// card view in the Media side with Copy as JSON.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { en } from '../src/i18n/en'
import { MediaPanel } from '../src/panels/MediaPanel'
import { GeneratePanel } from '../src/panels/GeneratePanel'
import { MakeAgainDialog } from '../src/panels/MakeAgainDialog'
import { Timeline } from '../src/timeline/Timeline'
import { useStudio, type Job } from '../src/store'
import { buildFixture } from './fixtures'

const CARD = {
  v: 1,
  model: 'z-image-turbo',
  modelName: 'Z-Image Turbo',
  family: 'z-image-turbo',
  familyVersion: 'a1b2c3d4e5f6',
  variants: { transformer: 'fp8', text_encoder: 'bf16' },
  quality: 'balanced',
  addons: [
    { id: 'lora-ink', kind: 'lora', revision: 'abc123', strength: 0.7 },
    { id: 'cn-union', kind: 'controlnet', strength: 1.2, image: 'map1', mode: 'pose', start: 0, end: 0.8 },
  ],
  inputs: { prompt: 'a red fox in the snow', aspect: '9:16', seed: 42 },
  seed: 42,
  size: { width: 768, height: 1344 },
  engine: { ovs: '0.1.0', python: '3.12.4', torch: '2.7.0+cu128', diffusers: '0.35.1' },
  gpu: 'NVIDIA GeForce RTX 5090',
  at: 1765300000000,
  approximate: 'olderEngine',
}
const MADE = {
  model: 'z-image-turbo', modelName: 'Z-Image Turbo', licence: 'apache-2.0', label: { use: 'commercial', credit: false },
  addons: [{ id: 'lora-ink', name: 'Ink Wash', kind: 'lora', strength: 0.7, label: { use: 'nonCommercial', credit: true } }],
  guides: [{ asset: 'map1', kind: 'pose', detector: 'vitpose', licence: 'apache-2.0', label: { use: 'commercial', credit: false } }],
  status: { use: 'nonCommercial', credit: true },
}
const picture = (id: string, path: string, meta: Record<string, unknown>) => ({
  id, path, kind: 'image', durationFrames: 1, srcFps: 30, width: 768, height: 1344, hasAudio: false, vfr: false, proxy: null, meta,
})
const MODELS = {
  gpu: { vendor: 'nvidia', name: 'RTX', vramGb: 32 },
  models: [
    {
      id: 'z-image-turbo', name: 'Z-Image Turbo', kind: 'image', output: 'image', summary: '', license: 'Apache-2.0', commercial: true, vramGb: 16, diskGb: 20,
      installed: true, fit: 'fits', family: 'z-image-turbo',
      addons: { base: ['z-image'], lora: true, controlnet: true, ipadapter: false },
      inputs: [
        { id: 'prompt', type: 'text', label: 'Prompt', required: true },
        { id: 'aspect', type: 'choice', label: 'Shape', options: ['16:9', '9:16', '1:1'], default: '16:9' },
        { id: 'seed', type: 'integer', label: 'Seed' },
      ],
    },
    // A model with no prompt (Change the prompt's focus request has nothing to focus).
    { id: 'upscale-x', name: 'Upscale X', kind: 'image', output: 'image', summary: '', license: 'MIT', commercial: true, vramGb: 4, diskGb: 1, installed: true, fit: 'fits', inputs: [{ id: 'image', type: 'asset', label: 'Picture', accepts: ['image'] }] },
  ],
}

type Reply = { status: number; body: unknown }
let calls: { method: string; url: string; body: any }[] = []
let againReplies: Reply[] = []
let storeCards: unknown[] = []
/** The versions `/api/models/hf/inspect` lists for the model's repository. */
let inspectVersions: string[] = []
/** `/api/models/{id}/runs`: what runs here beside what was installed. */
let runs: unknown = {}
/** `/api/models/hf/install` refuses with this, when set. */
let installRefusal: { status: number; body: unknown } | null = null
let job = 0
const jobOf = (id: string, state = 'queued'): Job => ({ id, kind: 'generate', label: 'Z-Image Turbo: a red fox', state, progress: 0, etaSec: null, error: null, result: null, log: [] })

beforeEach(() => {
  calls = []
  againReplies = []
  storeCards = []
  inspectVersions = ['bf16', 'fp8']
  runs = {}
  installRefusal = null
  job = 0
  HTMLCanvasElement.prototype.getContext = (() => null) as never
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    const method = init?.method ?? 'GET'
    calls.push({ method, url: u, body: init?.body ? JSON.parse(init.body) : undefined })
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (u === '/api/recipes/again') {
      const r = againReplies.shift()
      if (r) return new Response(JSON.stringify(r.body), { status: r.status })
      const body = calls.at(-1)!.body
      const n = body.mode === 'more' ? (body.count ?? 1) : 1
      return ok({ jobs: Array.from({ length: n }, () => jobOf(`g${++job}`)) })
    }
    if (u === '/api/models') return ok(MODELS)
    if (u.startsWith('/api/models/store')) return ok({ cards: storeCards })
    if (u === '/api/models/hf/install') {
      if (installRefusal) return new Response(JSON.stringify(installRefusal.body), { status: installRefusal.status })
      return ok({ ...jobOf('i1'), kind: 'install-model', label: 'Install Z-Image Turbo fp8 (20 GB)' })
    }
    if (u.startsWith('/api/models/hf/inspect')) return ok({ connect: 'ready', versions: inspectVersions.map((id) => ({ id, label: id })) })
    if (/^\/api\/models\/[^/]+\/runs$/.test(u)) return ok(runs)
    if (u === '/api/generate') return ok(jobOf(`f${++job}`))
    if (u === '/api/addons') return ok([{ id: 'lora-ink', name: 'Ink Wash', kind: 'lora', base: ['z-image'], installed: true, label: { use: 'nonCommercial', credit: true } }])
    if (u.startsWith('/api/controls/guides')) return ok({ pose: { addon: 'cn-union', name: 'Union ControlNet', kind: 'controlnet', label: { use: 'commercial', credit: false }, mode: 'pose' }, depth: null, edges: null, softedge: null, normal: null, reference: null, install: {} })
    if (u === '/api/session') return ok({ mediaToken: 'mt' })
    return ok({})
  })
  const fx = buildFixture()
  const project = {
    ...fx.project,
    assets: {
      ...fx.project.assets,
      // a: a video with no card (imported); b's card is below.
      gen1: picture('gen1', 'generated/j1/fox.png', { recipe: CARD, made: MADE }),
      old1: picture('old1', 'generated/j0/old.png', { made: MADE }),
      map1: picture('map1', 'generated/j0/pose.png', { control: { kind: 'pose' } }),
    },
  }
  // Clip A on the first track plays gen1, so the timeline's clip menu has a card.
  const seq = fx.sequences.get(fx.seqId)!
  const tracks = seq.tracks.map((t, i) => (i === 0 ? { ...t, items: t.items.map((it) => ({ ...it, asset: 'gen1' })) } : t))
  useStudio.setState({
    project: project as never,
    sequences: new Map([[fx.seqId, { ...seq, tracks } as never]]),
    currentSequence: fx.seqId,
    jobs: [],
    lang: 'en',
    tab: 'media',
    toast: null,
    selection: [],
    guides: {},
    recipeView: null,
    againAsk: null,
    generateForm: { chosen: null, values: {}, picked: {} },
    generateFocus: 0,
    controlEdit: null,
    confirm: null,
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const itemOf = (name: string) => screen.getAllByTestId('media-item').find((li) => li.textContent?.includes(name))!
const openMenu = (name: string) => {
  fireEvent.contextMenu(itemOf(name), { clientX: 40, clientY: 50 })
  return screen.getByRole('menu')
}
/** The card's own actions: the last five, under the media library's (add, move, replace, remove). */
const cardItems = (menu: HTMLElement) => within(menu).getAllByRole('menuitem').slice(-5)
const againPosts = () => calls.filter((c) => c.url === '/api/recipes/again')

describe('the recipe menu', () => {
  it('an asset with a card: Make again, More like this, Change the prompt…, Show recipe, Save as look…', () => {
    render(<MediaPanel />)
    const menu = openMenu('fox.png')
    const items = cardItems(menu)
    expect(items.map((i) => i.querySelector('.menu-label')!.textContent)).toEqual(['Make again', 'More like this', 'Change the prompt…', 'Show recipe', 'Save as look…'])
    expect(items.every((i) => i.getAttribute('aria-disabled') !== 'true')).toBe(true)
    expect(document.activeElement?.textContent).toBe('Add to timeline')
  })

  it('without a card the items are disabled and say why; made before cards says that', () => {
    render(<MediaPanel />)
    let menu = openMenu('a.mp4')
    for (const i of cardItems(menu)) expect(i.getAttribute('aria-disabled')).toBe('true')
    expect(within(menu).getByText('Only pictures and videos made in OVS have a recipe.')).toBeTruthy()
    fireEvent.keyDown(menu, { key: 'Escape' })
    expect(screen.queryByRole('menu')).toBeNull()
    menu = openMenu('old.png')
    expect(within(menu).getByText('Made before OVS kept recipes.')).toBeTruthy()
    fireEvent.click(within(menu).getByRole('menuitem', { name: /Make again/ }))
    expect(againPosts()).toHaveLength(0)
  })

  it('opens from the keyboard (Shift+F10, the menu key); arrows move; Escape closes and gives focus back', () => {
    render(<MediaPanel />)
    const li = itemOf('fox.png')
    li.focus()
    fireEvent.keyDown(li, { key: 'F10', shiftKey: true })
    const menu = screen.getByRole('menu')
    const items = within(menu).getAllByRole('menuitem')
    fireEvent.keyDown(menu, { key: 'ArrowDown' })
    expect(document.activeElement).toBe(items[1])
    fireEvent.keyDown(menu, { key: 'ArrowUp' })
    fireEvent.keyDown(menu, { key: 'ArrowUp' })
    expect(document.activeElement).toBe(items.at(-1))
    fireEvent.keyDown(menu, { key: 'Escape' })
    expect(screen.queryByRole('menu')).toBeNull()
    expect(document.activeElement).toBe(li)
    fireEvent.keyDown(li, { key: 'ContextMenu' })
    expect(screen.getByRole('menu')).toBeTruthy()
  })

  it('a timeline clip whose asset has a card opens the same menu', () => {
    render(<Timeline />)
    // Clip A: track 1, the lowest of three video rows (60 px) under the ruler and the captions; frames 0–300 at one frame a pixel.
    fireEvent.contextMenu(screen.getByTestId('timeline-canvas'), { clientX: 50, clientY: 26 + 28 + 120 + 20 })
    const menu = screen.getByRole('menu')
    expect(within(menu).getByRole('menuitem', { name: /Make again/ }).getAttribute('aria-disabled')).not.toBe('true')
    expect(useStudio.getState().selection).toEqual(['clipA'])
  })

  it('in Korean', () => {
    useStudio.setState({ lang: 'ko' })
    render(<MediaPanel />)
    const menu = openMenu('fox.png')
    expect(cardItems(menu).map((i) => i.querySelector('.menu-label')!.textContent)).toEqual(['다시 만들기', '비슷하게 더 만들기', '프롬프트 바꾸기…', '레시피 보기', '룩으로 저장…'])
    fireEvent.keyDown(menu, { key: 'Escape' })
    expect(within(openMenu('old.png')).getByText('OVS가 레시피를 남기기 전에 만들었어요.')).toBeTruthy()
  })
})

describe('Make again and More like this', () => {
  it('Make again posts the asset, exact, as the user; the result lands in Media with a toast and the timeline stays', async () => {
    render(<MediaPanel />)
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /Make again/ }))
    await waitFor(() => expect(againPosts()).toHaveLength(1))
    expect(againPosts()[0]!.body).toEqual({ asset: 'gen1', mode: 'exact', actor: { kind: 'human', name: 'user' } })
    await waitFor(() => expect(useStudio.getState().jobs.map((j) => j.id)).toEqual(['g1']))
    expect(screen.queryByRole('menu')).toBeNull()
    act(() => useStudio.getState().handleEvent({ type: 'job', job: { ...jobOf('g1', 'done'), result: { assets: ['gen2'] } } }))
    expect(useStudio.getState().toast).toBe('Made again — in Media')
    expect(calls.some((c) => c.url === '/api/ops')).toBe(false)
  })

  it('More like this makes two', async () => {
    render(<MediaPanel />)
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /More like this/ }))
    await waitFor(() => expect(againPosts()).toHaveLength(1))
    expect(againPosts()[0]!.body).toEqual({ asset: 'gen1', mode: 'more', count: 2, actor: { kind: 'human', name: 'user' } })
    await waitFor(() => expect(useStudio.getState().jobs.map((j) => j.id)).toEqual(['g1', 'g2']))
    act(() => useStudio.getState().handleEvent({ type: 'job', job: jobOf('g1', 'done') }))
    expect(useStudio.getState().toast).toBeNull() // one still running
    act(() => useStudio.getState().handleEvent({ type: 'job', job: jobOf('g2', 'done') }))
    expect(useStudio.getState().toast).toBe('2 made — in Media')
  })

  it('More like this says how many in Korean', async () => {
    useStudio.setState({ lang: 'ko' })
    render(<MediaPanel />)
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /비슷하게 더 만들기/ }))
    await waitFor(() => expect(useStudio.getState().jobs).toHaveLength(2))
    act(() => useStudio.getState().handleEvent({ type: 'job', job: jobOf('g1', 'done') }))
    act(() => useStudio.getState().handleEvent({ type: 'job', job: jobOf('g2', 'done') }))
    expect(useStudio.getState().toast).toBe('2개 만들었어요 — 미디어에 있어요')
  })

  it('a guide picture that is gone: no Make again can bring it back, so the toast says to make a new map', async () => {
    againReplies.push({ status: 409, body: { error: { code: 'GuideMissing', message: 'the picture map1 is gone', whyCode: 'guideMissing', asset: 'map9', addon: 'cn-union' } } })
    render(<MediaPanel />)
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /Make again/ }))
    await waitFor(() => expect(useStudio.getState().toast).toBe('The guide picture map9 is no longer in the project, so this can’t be made again. Make a new map in Generate › Guides, or generate without that guide.'))
  })

  it("a refusal is said in the user's language", async () => {
    useStudio.setState({ lang: 'ko' })
    againReplies.push({ status: 409, body: { error: { code: 'AddonMissing', message: 'the add-on lora-ink is not installed', whyCode: 'addonMissing', addon: 'lora-ink' } } })
    render(<MediaPanel />)
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /다시 만들기/ }))
    await waitFor(() => expect(useStudio.getState().toast).toBe('애드온 lora-ink이(가) 설치되어 있지 않아요. 설치하면 다시 만들 수 있어요.'))
  })
})

describe('a variant that is not installed', () => {
  const refusal = (missing: { part: string; variant: string }[]) => ({
    status: 409,
    body: { error: { code: 'VariantMissing', message: '…', whyCode: 'variantMissing', part: missing[0]!.part, variant: missing[0]!.variant, missing, model: 'z-image-turbo', modelName: 'Z-Image Turbo' } },
  })
  const missing = refusal([{ part: 'transformer', variant: 'fp8' }])
  const HF = [{ id: 'z-image-turbo', name: 'Z-Image Turbo', source: 'huggingface', repo: 'Tongyi-MAI/Z-Image-Turbo' }]
  const renderBoth = () =>
    render(
      <>
        <MediaPanel />
        <MakeAgainDialog />
      </>,
    )
  let opened = vi.fn()
  beforeEach(() => {
    opened = vi.fn()
    window.addEventListener('ovs:show-model-store', opened)
  })
  afterEach(() => window.removeEventListener('ovs:show-model-store', opened))

  it("names it, and Use what's here (not exact) asks again with allowNotExact", async () => {
    againReplies.push(missing)
    storeCards = HF
    renderBoth()
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /Make again/ }))
    const dialog = await screen.findByRole('dialog')
    expect(dialog.textContent).toContain('Z-Image Turbo was made with the transformer version fp8, which isn’t installed.')
    expect(await within(dialog).findByRole('button', { name: 'Install fp8' })).toBeTruthy()
    fireEvent.click(within(dialog).getByRole('button', { name: 'Use what’s here (not exact)' }))
    await waitFor(() => expect(againPosts()).toHaveLength(2))
    expect(againPosts()[1]!.body).toEqual({ asset: 'gen1', mode: 'exact', allowNotExact: true, actor: { kind: 'human', name: 'user' } })
    expect(screen.queryByRole('dialog')).toBeNull()
  })

  it('Install <version> is the library’s install of that version: only for the main denoiser of a family OVS made from Hugging Face', async () => {
    againReplies.push(missing)
    storeCards = HF
    renderBoth()
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /Make again/ }))
    fireEvent.click(await screen.findByRole('button', { name: 'Install fp8' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/models/hf/install')?.body).toEqual({ repo: 'Tongyi-MAI/Z-Image-Turbo', version: 'fp8', actor: { kind: 'human', name: 'user' } }))
    await waitFor(() => expect(useStudio.getState().jobs.some((j) => j.id === 'i1')).toBe(true))
  })

  it('Install <version> only when the model has that version: one it does not list offers Open in the model library', async () => {
    againReplies.push(refusal([{ part: 'transformer', variant: 'q4_k_m' }]))
    storeCards = HF
    renderBoth()
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /Make again/ }))
    const dialog = await screen.findByRole('dialog')
    expect(await within(dialog).findByRole('button', { name: 'Open in the model library' })).toBeTruthy()
    expect(within(dialog).queryByRole('button', { name: /^Install/ })).toBeNull()
    expect(calls.some((c) => c.url === '/api/models/hf/inspect?repo=Tongyi-MAI%2FZ-Image-Turbo')).toBe(true)
  })

  it('an install the library refuses says why, and opens the model library', async () => {
    againReplies.push(missing)
    storeCards = HF
    installRefusal = { status: 409, body: { error: { code: 'AlreadyInstalled', message: 'Z-Image Turbo fp8 is installed already.' } } }
    renderBoth()
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /Make again/ }))
    fireEvent.click(await screen.findByRole('button', { name: 'Install fp8' }))
    await waitFor(() => expect(useStudio.getState().toast).toBe(`Couldn’t install fp8. ${en.modelStore.refused.AlreadyInstalled}`))
    await waitFor(() => expect(opened).toHaveBeenCalled())
  })

  it('a verified model (no install of one version) offers Open in the model library', async () => {
    againReplies.push(missing)
    storeCards = [{ id: 'z-image-turbo', name: 'Z-Image Turbo', source: 'verified', repo: null }]
    renderBoth()
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /Make again/ }))
    const dialog = await screen.findByRole('dialog')
    expect(within(dialog).queryByRole('button', { name: /^Install/ })).toBeNull()
    fireEvent.click(await within(dialog).findByRole('button', { name: 'Open in the model library' }))
    await waitFor(() => expect(opened).toHaveBeenCalled())
    expect((opened.mock.calls[0]![0] as CustomEvent).detail).toEqual({ view: 'models', q: 'Z-Image Turbo' })
    expect(calls.some((c) => c.url === '/api/models/hf/install')).toBe(false)
  })

  it('a part that is not the main denoiser, or several parts, are not installed by version: every missing one is listed', async () => {
    againReplies.push(refusal([{ part: 'text_encoder', variant: 'bf16' }, { part: 'transformer', variant: 'fp8' }]))
    storeCards = HF
    renderBoth()
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /Make again/ }))
    const dialog = await screen.findByRole('dialog')
    expect(dialog.textContent).toContain('Z-Image Turbo was made with versions that aren’t installed: text_encoder bf16, transformer fp8.')
    expect(await within(dialog).findByRole('button', { name: 'Open in the model library' })).toBeTruthy()
    expect(within(dialog).queryByRole('button', { name: /^Install/ })).toBeNull()
    cleanup()
    againReplies.push(refusal([{ part: 'text_encoder', variant: 'bf16' }]))
    renderBoth()
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /Make again/ }))
    expect(await within(await screen.findByRole('dialog')).findByRole('button', { name: 'Open in the model library' })).toBeTruthy()
  })

  it('in Korean', async () => {
    useStudio.setState({ lang: 'ko' })
    againReplies.push(refusal([{ part: 'text_encoder', variant: 'bf16' }, { part: 'transformer', variant: 'fp8' }]))
    renderBoth()
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /다시 만들기/ }))
    const dialog = await screen.findByRole('dialog')
    expect(dialog.textContent).toContain('Z-Image Turbo을(를) 만든 버전 중 설치되지 않은 것이 있어요: text_encoder bf16, transformer fp8.')
    expect(await within(dialog).findByRole('button', { name: '모델 라이브러리에서 열기' })).toBeTruthy()
  })
})

describe('Change the prompt', () => {
  it('opens Generate with the model, its inputs, LoRAs and guides from the card, the prompt focused', async () => {
    render(
      <>
        <MediaPanel />
        <GeneratePanel />
      </>,
    )
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /Change the prompt/ }))
    await waitFor(() => expect(useStudio.getState().tab).toBe('generate'))
    const prompt = (await screen.findByRole('textbox', { name: 'Prompt' })) as HTMLTextAreaElement
    await waitFor(() => expect(prompt.value).toBe('a red fox in the snow'))
    await waitFor(() => expect(document.activeElement).toBe(prompt))
    expect((screen.getByRole('radio', { name: '9:16' }) as HTMLInputElement).checked).toBe(true)
    // A new seed, as Change the prompt does (the card's seed is on Show recipe).
    expect((screen.getByRole('spinbutton', { name: 'Seed' }) as HTMLInputElement).value).toBe('')
    const s = useStudio.getState()
    expect(s.generateForm.chosen).toBe('z-image-turbo')
    expect(s.generateForm.picked['z-image-turbo']).toEqual([{ id: 'lora-ink', name: 'Ink Wash', strength: 0.7 }])
    expect(s.guides['z-image-turbo']).toEqual([expect.objectContaining({ kind: 'pose', source: 'map', map: 'map1', strength: 1.2, start: 0, end: 0.8 })])
    // Generate sends what the card had (new seed), as the person at the keyboard.
    fireEvent.click(await screen.findByRole('button', { name: 'Generate' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/generate')?.body).toEqual({
      model: 'z-image-turbo',
      inputs: { prompt: 'a red fox in the snow', aspect: '9:16' },
      addons: [{ id: 'lora-ink', strength: 0.7 }, { id: 'cn-union', strength: 1.2, image: 'map1', mode: 'pose', start: 0, end: 0.8 }],
      actor: { kind: 'human', name: 'user' },
    }))
  })
})

describe('Show recipe', () => {
  it('shows the card in the Media side: model, versions, add-ons, guides, prompt, seed, size, badge, notes', async () => {
    render(<MediaPanel />)
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /Show recipe/ }))
    const card = await screen.findByRole('region', { name: 'Recipe' })
    const text = card.textContent!
    for (const s of ['Z-Image Turbo', 'transformer', 'fp8', 'text_encoder', 'bf16', 'Ink Wash', '0.7', 'Pose', '1.2', 'a red fox in the snow', '42', '768 × 1344', 'torch 2.7.0+cu128', 'diffusers 0.35.1', 'NVIDIA GeForce RTX 5090', 'a1b2c3d4e5f6'])
      expect(text).toContain(s)
    expect(within(card).getByText('Non-commercial')).toBeTruthy()
    expect(within(card).getByText('Credit required')).toBeTruthy()
    expect(text).toContain('Made with an older engine: may differ slightly.')
    expect(await within(card).findByRole('img', { name: /Pose/ })).toBeTruthy()
    // Back to the list.
    fireEvent.click(within(card).getByRole('button', { name: 'Back to Media' }))
    expect(screen.queryByRole('region', { name: 'Recipe' })).toBeNull()
    expect(screen.getAllByTestId('media-item').length).toBeGreaterThan(0)
  })

  it('Copy as JSON copies the card', async () => {
    const writeText = vi.fn(async (_text: string) => undefined)
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
    useStudio.setState({ recipeView: 'gen1' })
    render(<MediaPanel />)
    fireEvent.click(screen.getByRole('button', { name: 'Copy as JSON' }))
    await waitFor(() => expect(writeText).toHaveBeenCalled())
    expect(JSON.parse(writeText.mock.calls[0]![0])).toEqual(CARD)
    await waitFor(() => expect(useStudio.getState().toast).toBe('Recipe copied.'))
  })

  it('a not-exact result says which version ran instead; the card view in Korean', async () => {
    useStudio.setState({
      lang: 'ko',
      recipeView: 'gen2',
      project: {
        ...useStudio.getState().project!,
        assets: {
          ...useStudio.getState().project!.assets,
          gen2: picture('gen2', 'generated/j2/fox.png', { recipe: { ...CARD, approximate: undefined, variants: { transformer: 'bf16' }, notExact: { transformer: 'fp8' }, from: { asset: 'gen1', mode: 'exact' } }, made: MADE }),
        },
      } as never,
    })
    render(<MediaPanel />)
    const card = screen.getByRole('region', { name: '레시피' })
    expect(card.textContent).toContain('똑같지 않음: transformer에 fp8 대신 bf16을(를) 썼어요.')
    expect(card.textContent).toContain('fox.png에서 다시 만들었어요.')
    expect(within(card).getByRole('button', { name: 'JSON으로 복사' })).toBeTruthy()
  })
})

describe('review fixes', () => {
  it('keys pressed in a clip menu stay in the menu: Delete, S and Ctrl+Z change nothing on the timeline', async () => {
    render(<Timeline />)
    fireEvent.contextMenu(screen.getByTestId('timeline-canvas'), { clientX: 50, clientY: 26 + 28 + 120 + 20 })
    const item = within(screen.getByRole('menu')).getAllByRole('menuitem').find((x) => !x.getAttribute('aria-disabled'))!
    expect(document.activeElement).toBe(item)
    fireEvent.keyDown(item, { key: 'Delete' })
    fireEvent.keyDown(item, { key: 'Backspace' })
    fireEvent.keyDown(item, { key: 's' })
    fireEvent.keyDown(item, { key: 'z', ctrlKey: true })
    await new Promise((r) => setTimeout(r, 20))
    expect(calls.filter((c) => c.url === '/api/ops' || c.url === '/api/undo')).toEqual([])
    expect(useStudio.getState().selection).toEqual(['clipA'])
  })

  it('the menu points to its reason line', () => {
    render(<MediaPanel />)
    const menu = openMenu('a.mp4')
    const note = within(menu).getByText('Only pictures and videos made in OVS have a recipe.')
    expect(menu.getAttribute('aria-describedby')).toBe(note.id)
  })

  it('a not-exact result, or one that may differ, says so in its toast', async () => {
    againReplies.push({ status: 200, body: { jobs: [jobOf('g7')], notExact: { transformer: 'fp8' } } })
    render(<MediaPanel />)
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /Make again/ }))
    await waitFor(() => expect(useStudio.getState().jobs.map((j) => j.id)).toContain('g7'))
    act(() => useStudio.getState().handleEvent({ type: 'job', job: { ...jobOf('g7', 'done'), result: { assets: ['gen1'] } } }))
    expect(useStudio.getState().toast).toBe('Made again (not exact) — in Media')
    // gen1's card says it may differ (olderEngine).
    useStudio.setState({ toast: null })
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /Make again/ }))
    await waitFor(() => expect(useStudio.getState().jobs.map((j) => j.id)).toContain('g1'))
    act(() => useStudio.getState().handleEvent({ type: 'job', job: { ...jobOf('g1', 'done'), result: { assets: ['gen1'] } } }))
    expect(useStudio.getState().toast).toBe('Made again — in Media. It may differ slightly.')
  })

  it('a More batch with mixed outcomes says how many of each; jobs already ended when they come back still toast', async () => {
    render(<MediaPanel />)
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /More like this/ }))
    await waitFor(() => expect(useStudio.getState().jobs).toHaveLength(2))
    act(() => useStudio.getState().handleEvent({ type: 'job', job: jobOf('g1', 'done') }))
    act(() => useStudio.getState().handleEvent({ type: 'job', job: { ...jobOf('g2', 'failed'), error: 'out of memory' } }))
    expect(useStudio.getState().toast).toBe('1 made, 1 failed — the new one is in Media')
    useStudio.setState({ toast: null, jobs: [] })
    againReplies.push({ status: 200, body: { jobs: [jobOf('g9', 'done')] } })
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /Make again/ }))
    await waitFor(() => expect(useStudio.getState().toast).toBe('Made again — in Media'))
  })

  it('one Make again at a time per picture: a second click while the first is asked does not post twice', async () => {
    useStudio.setState({ recipeView: 'gen1' })
    render(<MediaPanel />)
    const again = within(screen.getByRole('region', { name: 'Recipe' })).getByRole('button', { name: 'Make again' })
    fireEvent.click(again)
    fireEvent.click(again)
    await waitFor(() => expect(useStudio.getState().jobs).toHaveLength(1))
    expect(againPosts()).toHaveLength(1)
  })

  it('Change the prompt asks first when the control editor holds pose edits for that model', async () => {
    useStudio.setState({ controlEdit: { asset: 'map1', model: 'z-image-turbo', key: 'g0', dirty: true } })
    render(<MediaPanel />)
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /Change the prompt/ }))
    await waitFor(() => expect(useStudio.getState().confirm?.text).toBe('Discard your pose changes?'))
    act(() => useStudio.getState().confirm!.resolve(false))
    await new Promise((r) => setTimeout(r, 20))
    expect(useStudio.getState().tab).toBe('media')
    expect(useStudio.getState().generateForm.chosen).toBeNull()
    useStudio.setState({ confirm: null })
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /Change the prompt/ }))
    await waitFor(() => expect(useStudio.getState().confirm).not.toBeNull())
    act(() => useStudio.getState().confirm!.resolve(true))
    await waitFor(() => expect(useStudio.getState().tab).toBe('generate'))
    expect(useStudio.getState().controlEdit).toBeNull()
    expect(useStudio.getState().generateForm.chosen).toBe('z-image-turbo')
  })

  it('the prompt focus request is dropped when the chosen model has no prompt', async () => {
    useStudio.setState({ generateForm: { chosen: 'upscale-x', values: {}, picked: {} }, generateFocus: 1 })
    render(<GeneratePanel />)
    await screen.findByRole('radio', { name: /Upscale X/ })
    await waitFor(() => expect(useStudio.getState().generateFocus).toBe(0))
  })

  it('Show recipe puts focus on Back; Back gives it to the picture in Media', async () => {
    render(<MediaPanel />)
    fireEvent.click(within(openMenu('fox.png')).getByRole('menuitem', { name: /Show recipe/ }))
    const back = await screen.findByRole('button', { name: 'Back to Media' })
    await waitFor(() => expect(document.activeElement).toBe(back))
    fireEvent.click(back)
    await waitFor(() => expect(document.activeElement).toBe(itemOf('fox.png')))
  })

  it('a guide whose kind cannot be worked out is named in a note; a malformed card shows what it can', () => {
    const odd = { ...CARD, approximate: undefined, addons: [{ id: 'cn-mystery', kind: 'controlnet', strength: 1, image: 'a' }] }
    const broken = { v: 1, model: 'z-image-turbo', modelName: 'Z-Image Turbo', addons: 'x', inputs: null, variants: [1], size: {}, engine: 'old', seed: 'nan', notExact: 3 }
    useStudio.setState({
      recipeView: 'odd1',
      project: {
        ...useStudio.getState().project!,
        assets: {
          ...useStudio.getState().project!.assets,
          odd1: picture('odd1', 'generated/j3/odd.png', { recipe: odd, made: { ...MADE, guides: [] } }),
          bad1: picture('bad1', 'generated/j4/bad.png', { recipe: broken }),
        },
      } as never,
    })
    const { unmount } = render(<MediaPanel />)
    expect(screen.getByRole('region', { name: 'Recipe' }).textContent).toContain('The guide of cn-mystery can’t be read, so Change the prompt leaves it out.')
    unmount()
    useStudio.setState({ recipeView: 'bad1' })
    render(<MediaPanel />)
    const card = screen.getByRole('region', { name: 'Recipe' })
    expect(card.textContent).toContain('Z-Image Turbo')
  })
})

describe('fix wave (live check)', () => {
  it('a generated picture in Media shows its picture and its prompt as its name; the file name is the second line', async () => {
    const long = 'a very long prompt about a lighthouse on a cliff at sunset with waves and gulls and a storm far away'
    useStudio.setState({
      project: {
        ...useStudio.getState().project!,
        assets: { ...useStudio.getState().project!.assets, gen3: picture('gen3', 'generated/j9/image.png', { recipe: { ...CARD, inputs: { prompt: long } }, made: MADE }) },
      } as never,
    })
    render(<MediaPanel />)
    const row = itemOf('a red fox in the snow')
    expect(row.querySelector('.media-name')!.textContent).toBe('a red fox in the snow')
    expect(row.querySelector('.media-meta')!.textContent).toContain('fox.png')
    expect(row.getAttribute('title')).toBe('generated/j1/fox.png')
    // A picture is its own thumbnail (no thumbnail job runs for one).
    await waitFor(() => expect((row.querySelector('.media-thumb') as HTMLElement).style.backgroundImage).toContain('/media/asset/gen1'))
    const name = itemOf('image.png').querySelector('.media-name')!.textContent!
    expect(name.endsWith('…')).toBe(true)
    expect(name.length).toBeLessThanOrEqual(49)
    expect(long.startsWith(name.slice(0, -1).trimEnd())).toBe(true)
    // Without a card it is the file name, as before.
    expect(itemOf('a.mp4').querySelector('.media-name')!.textContent).toBe('a.mp4')
  })

  it('a picture with a thumbnail sheet shows its small tile and never reads the full-size file', async () => {
    const base = globalThis.fetch
    vi.stubGlobal('fetch', async (url: string, init?: object) =>
      String(url).startsWith('/media/cache/thumbs/gen9.json')
        ? new Response(JSON.stringify({ count: 1, cols: 1, tileWidth: 160, tileHeight: 280, everySec: 1, tilesPerSheet: 600, sheets: ['gen9.jpg'] }))
        : base(url, init as never),
    )
    useStudio.setState({
      project: {
        ...useStudio.getState().project!,
        assets: { ...useStudio.getState().project!.assets, gen9: picture('gen9', 'generated/j9/tall.png', { made: MADE, thumbs: 'cache/thumbs/gen9.jpg' }) },
      } as never,
    })
    render(<MediaPanel />)
    const thumb = itemOf('tall.png').querySelector('.media-thumb') as HTMLElement
    await waitFor(() => expect(thumb.style.backgroundImage).toContain('/media/cache/thumbs/gen9.jpg'))
    expect(thumb.classList.contains('is-picture')).toBe(false)
    expect(calls.some((c) => c.url.includes('/media/asset/gen9'))).toBe(false)
  })

  it('a picture whose sheet is being made waits for it (sweeping), and reads the original only if the job fails', async () => {
    const loads: string[] = []
    class Img {
      onload: (() => void) | null = null
      onerror: (() => void) | null = null
      set src(u: string) {
        loads.push(u)
        setTimeout(() => this.onload?.(), 0)
      }
    }
    vi.stubGlobal('Image', Img)
    const job = (state: string) => ({ id: 'tj', kind: 'thumbs', label: 'Thumbnails: new.png', subject: 'new.png', state, progress: 0, etaSec: null, error: null, result: null, log: [] })
    useStudio.setState({
      jobs: [job('running')],
      project: {
        ...useStudio.getState().project!,
        assets: { ...useStudio.getState().project!.assets, new1: picture('new1', 'generated/j7/new.png', { made: MADE }) },
      } as never,
    })
    render(<MediaPanel />)
    const thumb = () => itemOf('new.png').querySelector('.media-thumb') as HTMLElement
    await new Promise((r) => setTimeout(r, 20))
    expect(thumb().classList.contains('sweep')).toBe(true)
    expect(loads.filter((u) => u.includes('/media/asset/new1'))).toEqual([])
    act(() => useStudio.setState({ jobs: [job('failed')] }))
    await waitFor(() => expect(thumb().style.backgroundImage).toContain('/media/asset/new1'))
  })

  it('the Generate line "Added to Media." goes away when the form changes or another job starts', async () => {
    useStudio.setState({ tab: 'generate', generateForm: { chosen: 'z-image-turbo', values: { 'z-image-turbo': { prompt: 'a cat' } }, picked: {} } })
    render(<GeneratePanel />)
    fireEvent.click(await screen.findByRole('button', { name: 'Generate' }))
    await waitFor(() => expect(useStudio.getState().jobs.map((j) => j.id)).toEqual(['f1']))
    act(() => useStudio.getState().handleEvent({ type: 'job', job: { ...jobOf('f1', 'done'), result: { assets: ['gen1'] } } }))
    expect(await screen.findByText('Added to Media.')).toBeTruthy()
    fireEvent.change(screen.getByRole('textbox', { name: 'Prompt' }), { target: { value: 'a cat on a roof' } })
    expect(screen.queryByText('Added to Media.')).toBeNull()
    // Again: then another job for the model starts (Make again); its end does not bring the line back.
    fireEvent.click(screen.getByRole('button', { name: 'Generate' }))
    await waitFor(() => expect(useStudio.getState().jobs.map((j) => j.id)).toEqual(['f1', 'f2']))
    act(() => useStudio.getState().handleEvent({ type: 'job', job: { ...jobOf('f2', 'done'), result: { assets: ['gen1'] } } }))
    expect(await screen.findByText('Added to Media.')).toBeTruthy()
    act(() => useStudio.getState().handleEvent({ type: 'job', job: jobOf('g5', 'running') }))
    expect(screen.queryByText('Added to Media.')).toBeNull()
    act(() => useStudio.getState().handleEvent({ type: 'job', job: { ...jobOf('g5', 'done'), result: { assets: ['gen1'] } } }))
    expect(screen.queryByText('Added to Media.')).toBeNull()
  })

  it('Generate says which version runs when it is not the one installed by choice', async () => {
    runs = { runs: { transformer: 'bf16', text_encoder: 'bf16', vae: 'bf16' }, chosen: { transformer: ['fp8'], text_encoder: ['bf16'], vae: ['bf16'] }, differs: { transformer: 'bf16' }, slow: false }
    useStudio.setState({ tab: 'generate', generateForm: { chosen: 'z-image-turbo', values: {}, picked: {} } })
    const { unmount } = render(<GeneratePanel />)
    expect(await screen.findByText('Runs: bf16 — fits this GPU')).toBeTruthy()
    expect(calls.some((c) => c.url === '/api/models/z-image-turbo/runs')).toBe(true)
    unmount()
    useStudio.setState({ lang: 'ko' })
    render(<GeneratePanel />)
    expect(await screen.findByText('실행 버전: bf16 — 이 GPU에 맞아요')).toBeTruthy()
    cleanup()
    // Installed as it runs: nothing to say.
    runs = { runs: { transformer: 'fp8' }, chosen: { transformer: ['fp8'] }, differs: {}, slow: false }
    render(<GeneratePanel />)
    await screen.findByRole('radio', { name: /Z-Image Turbo/ })
    await new Promise((r) => setTimeout(r, 20))
    expect(screen.queryByText(/실행 버전/)).toBeNull()
  })
})
