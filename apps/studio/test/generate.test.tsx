// The Generate tab: local models (Open-VFX-Studio-dev specs/2026-12-07-generator-design.md). Pick a model, install it in
// one click (size shown first), fill its form, generate; the result lands in Media. Settings › Models removes one.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { en } from '../src/i18n/en'
import { technicalOf } from '../src/errors'
import { GeneratePanel } from '../src/panels/GeneratePanel'
import { useStudio, type Job } from '../src/store'
import { buildFixture } from './fixtures'

const model = (o: Record<string, unknown>) => ({
  kind: 'image', capabilities: ['text-to-image'], summary: '', license: 'Apache-2.0', commercial: true, reviewed: true,
  vramGb: 20, diskGb: 33, platforms: {}, python: { packages: [], torch: true }, files: [], output: 'image', installed: false, fit: 'fits',
  ...o,
})
const MODELS = {
  gpu: { vendor: 'nvidia', name: 'NVIDIA GeForce RTX 5090', vramGb: 31.8 },
  models: [
    model({ id: 'z-image-turbo', name: 'Z-Image Turbo', installed: true, inputs: [
      { id: 'prompt', type: 'text', label: 'Prompt', required: true },
      { id: 'aspect', type: 'choice', label: 'Shape', options: ['16:9', '9:16', '1:1'], default: '16:9' },
      { id: 'seed', type: 'integer', label: 'Seed' },
    ] }),
    model({ id: 'wan-t2v-1.3b', name: 'Wan 2.1 (1.3B)', kind: 'video', diskGb: 29, inputs: [{ id: 'prompt', type: 'text', label: 'Prompt', required: true }] }),
    model({ id: 'whisper-turbo', name: 'Whisper large-v3 turbo', kind: 'captions', diskGb: 5, installed: true, inputs: [
      { id: 'audio', type: 'asset', label: 'Speech from', required: true, accepts: ['audio', 'video'] },
      { id: 'language', type: 'choice', label: 'Language', options: ['auto', 'ko', 'en'], default: 'auto' },
    ] }),
    // A VFX helper (finds objects by words): installed, but it makes no media, so the Generate tab leaves it out.
    model({ id: 'grounding-dino-tiny', name: 'Grounding DINO (tiny)', kind: 'objects', output: 'objects', installed: true, inputs: [] }),
  ],
}

let calls: { method: string; url: string; body: any }[] = []
let extraModels: unknown[] = []
let installedAddons: unknown[] = []
let addonsFail = false
let generateReply: { status: number; body: unknown } | null = null
beforeEach(() => {
  calls = []
  extraModels = []
  installedAddons = []
  generateReply = null
  addonsFail = false
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const method = init?.method ?? 'GET'
    calls.push({ method, url: String(url), body: init?.body ? JSON.parse(init.body) : undefined })
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (String(url) === '/api/models') return ok({ ...MODELS, models: [...MODELS.models, ...extraModels] })
    if (String(url) === '/api/addons') return addonsFail ? new Response('{}', { status: 500 }) : ok(installedAddons)
    if (String(url) === '/api/generate' && generateReply) return new Response(JSON.stringify(generateReply.body), { status: generateReply.status })
    if (method === 'POST') return ok({ id: 'j1', kind: String(url).includes('install') ? 'install-model' : 'generate', state: 'queued', progress: 0, label: '', log: [] })
    return ok({})
  })
  const fx = buildFixture()
  // The form lives in the store (a recipe card fills it): each test starts with an empty one.
  useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, jobs: [], lang: 'en', generateForm: { chosen: null, values: {}, picked: {} } })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

describe('Generate tab', () => {
  it('lists the installed models by what they make, with this GPU, and opens the store for more', async () => {
    const opened = vi.fn()
    window.addEventListener('ovs:show-model-store', opened)
    render(<GeneratePanel />)
    expect(await screen.findByText('NVIDIA GeForce RTX 5090 · 31.8 GB')).toBeTruthy()
    const list = screen.getByRole('radiogroup', { name: 'Models' })
    expect(within(list).getAllByRole('radio').map((r) => r.closest('label')!.querySelector('.gen-model-name')!.textContent)).toEqual(['Z-Image Turbo', 'Whisper large-v3 turbo'])
    fireEvent.click(screen.getByRole('button', { name: 'Browse' }))
    expect(opened).toHaveBeenCalled()
    window.removeEventListener('ovs:show-model-store', opened)
  })

  it('with nothing installed, it points to the model library', async () => {
    MODELS.models.forEach((m) => ((m as { installed: boolean }).installed = false))
    try {
      render(<GeneratePanel />)
      expect(await screen.findByText(/No models yet/)).toBeTruthy()
      expect(screen.getByRole('button', { name: 'Browse' })).toBeTruthy()
    } finally {
      MODELS.models[0]!.installed = true
      MODELS.models[2]!.installed = true
    }
  })

  it('an installed model shows its form; Generate sends the inputs as the person at the keyboard', async () => {
    render(<GeneratePanel />)
    await screen.findByRole('radio', { name: /Z-Image Turbo/ })
    fireEvent.change(screen.getByRole('textbox', { name: 'Prompt' }), { target: { value: 'a red bicycle at dawn' } })
    fireEvent.click(screen.getByRole('radio', { name: '9:16' }))
    fireEvent.click(screen.getByRole('button', { name: 'Generate' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/generate')?.body).toEqual({
      model: 'z-image-turbo',
      inputs: { prompt: 'a red bicycle at dawn', aspect: '9:16' },
      actor: { kind: 'human', name: 'user' },
    }))
  })

  it('two quick presses on Generate start one run', async () => {
    render(<GeneratePanel />)
    await screen.findByRole('radio', { name: /Z-Image Turbo/ })
    fireEvent.change(screen.getByRole('textbox', { name: 'Prompt' }), { target: { value: 'a red bicycle' } })
    const go = screen.getByRole('button', { name: 'Generate' })
    fireEvent.click(go)
    fireEvent.click(go)
    await waitFor(() => expect(calls.some((c) => c.url === '/api/generate')).toBe(true))
    expect(calls.filter((c) => c.url === '/api/generate')).toHaveLength(1)
  })

  it('an asset input lists the project media it accepts', async () => {
    render(<GeneratePanel />)
    fireEvent.click(await screen.findByRole('radio', { name: /Whisper/ }))
    const pick = screen.getByRole('combobox', { name: 'Speech from' }) as HTMLSelectElement
    const kinds = Object.values(useStudio.getState().project!.assets).filter((a) => a.kind === 'audio' || a.kind === 'video').length
    expect(pick.options.length).toBe(kinds + 1) // plus "Choose…"
    expect((screen.getByRole('button', { name: 'Generate' }) as HTMLButtonElement).disabled).toBe(true)
  })

  it('shows the running job for the chosen model with its progress', async () => {
    const job: Job = { id: 'g1', kind: 'generate', label: 'Z-Image Turbo: a red bicycle', state: 'running', progress: 0.4, etaSec: null, error: null, result: null, log: ['Drawing 1344×768…'] }
    useStudio.setState({ jobs: [job] })
    render(<GeneratePanel />)
    const bar = (await screen.findByRole('progressbar')) as HTMLProgressElement
    expect(bar.value).toBe(0.4)
    expect(document.querySelector('.gen-job')!.textContent).toBe('40%')
    // Why it failed, in plain words; the program's own behind Details.
    act(() => useStudio.setState((s) => ({ generateRan: { job: 'g1', form: s.generateForm, guides: s.guides['z-image-turbo'] }, jobs: [{ ...job, state: 'failed', error: 'Traceback (most recent call last): CUDA out of memory' }] })))
    expect(document.querySelector('.gen-job')!.textContent).toBe('The graphics card ran out of memory. Close other apps that use it. Details')
    fireEvent.click(screen.getByRole('button', { name: 'Details' }))
    expect(document.querySelector('.gen-job')!.textContent).toContain('Traceback')
  })
})

describe('Generate tab, details', () => {
  it("shows the shipped models' descriptions in the chosen language", async () => {
    useStudio.setState({ lang: 'ko' })
    render(<GeneratePanel />)
    await screen.findAllByRole('radio')
    expect(document.querySelector('.gen-summary')!.textContent).toContain('이미지')
  })
})

// Add-ons in the Generate tab (plan 2c, Task 11; Decisions 1 and 13).
const SDXL_BASE = 'stabilityai/stable-diffusion-xl-base-1.0'
const sdxl = (support: Record<string, unknown> = {}) =>
  model({
    id: 'sdxl', name: 'SDXL', family: 'sdxl', installed: true, license: 'openrail++', commercial: true,
    addons: { base: [SDXL_BASE], lora: true, controlnet: true, ipadapter: true, ...support },
    inputs: [{ id: 'prompt', type: 'text', label: 'Prompt', required: true }],
  })
const addon = (o: Record<string, unknown>) => ({
  id: 'x', name: 'X', kind: 'lora', base: [SDXL_BASE], licence: 'apache-2.0', label: { use: 'commercial', credit: false }, installed: true, trigger: [], ...o,
})
const LORA = addon({ id: 'pixel', name: 'pixel-art-xl', trigger: ['pixel art'] })
const LORA2 = addon({ id: 'lcm', name: 'lcm-lora', label: { use: 'check', credit: false } })
const CN = addon({ id: 'canny', name: 'canny', kind: 'controlnet', class: 'ControlNetModel' })
const UNION = addon({ id: 'union', name: 'union', kind: 'controlnet', class: 'ControlNetUnionModel', modes: ['openpose', 'depth'] })
const IPA = addon({ id: 'ipa', name: 'ip-adapter', kind: 'ipadapter', label: { use: 'nonCommercial', credit: true } })
const NC = addon({ id: 'nc', name: 'nc-lora', label: { use: 'nonCommercial', credit: true } })
const OTHER = addon({ id: 'sd15', name: 'sd15-lora', base: ['runwayml/stable-diffusion-v1-5'] })
const HIDDEN = addon({ id: 'adult', name: 'adult-lora', hidden: true })
const BLOCKED = addon({ id: 'bad', name: 'bad-lora', blocked: 'Blocked by the verified list' })

const addMenu = () => screen.getByRole('combobox', { name: 'Add an add-on' }) as HTMLSelectElement
const addOne = (id: string) => fireEvent.change(addMenu(), { target: { value: id } })
const choose = async () => {
  render(<GeneratePanel />)
  fireEvent.click(await screen.findByRole('radio', { name: /SDXL/ }))
  await waitFor(() => expect(addMenu()).toBeTruthy())
}
const typePrompt = (v = 'a cat') => fireEvent.change(screen.getByRole('textbox', { name: 'Prompt' }), { target: { value: v } })
const generateBtn = () => screen.getByRole('button', { name: 'Generate' }) as HTMLButtonElement
const posted = () => calls.find((c) => c.url === '/api/generate')

describe('Generate tab, add-ons', () => {
  beforeEach(() => {
    const fx = buildFixture()
    const img = { ...Object.values(fx.project.assets)[0]!, id: 'img1', kind: 'image', path: 'media/pose.png' }
    useStudio.setState({ project: { ...fx.project, assets: { ...fx.project.assets, img1: img } } as never })
    extraModels = [sdxl()]
    installedAddons = [LORA, LORA2, NC, CN, UNION, IPA, OTHER, HIDDEN, BLOCKED]
  })

  it('shows no add-ons block for a model whose family takes none', async () => {
    extraModels = [sdxl({ lora: false, controlnet: false, ipadapter: false }), model({ id: 'plain', name: 'Plain', installed: true, inputs: [] })]
    render(<GeneratePanel />)
    fireEvent.click(await screen.findByRole('radio', { name: /SDXL/ }))
    await screen.findByRole('textbox', { name: 'Prompt' })
    expect(screen.queryByText('Add-ons')).toBeNull()
    fireEvent.click(screen.getByRole('radio', { name: /Plain/ }))
    expect(screen.queryByText('Add-ons')).toBeNull()
  })

  it('the Add menu lists installed LoRAs that fit: not another base, not hidden, not blocked (ControlNets and IP-Adapters are guides)', async () => {
    await choose()
    const names = Array.from(addMenu().options).map((o) => o.textContent!)
    expect(names.some((n) => n.startsWith('pixel-art-xl'))).toBe(true)
    for (const n of ['sd15-lora', 'adult-lora', 'bad-lora', 'canny', 'union', 'ip-adapter']) expect(names.some((x) => x.startsWith(n))).toBe(false)
  })

  it('leaves out a verified LoRA that is not installed', async () => {
    installedAddons = [LORA, addon({ id: 'notyet', name: 'not-installed-lora', installed: false })]
    await choose()
    expect(Array.from(addMenu().options).map((o) => o.value)).toEqual(['', 'pixel'])
  })

  it('a family that takes no LoRA has no Add-ons block', async () => {
    extraModels = [sdxl({ lora: false })]
    render(<GeneratePanel />)
    fireEvent.click(await screen.findByRole('radio', { name: /SDXL/ }))
    await screen.findByText('Guides')
    expect(screen.queryByText('Add-ons')).toBeNull()
  })

  it('a new LoRA row has strength 1, up to 2', async () => {
    await choose()
    addOne('pixel')
    const strength = within(screen.getByRole('group', { name: 'pixel-art-xl' })).getByRole('slider', { name: 'Strength' }) as HTMLInputElement
    expect(strength.value).toBe('1')
    expect(strength.max).toBe('2')
    expect(within(screen.getByRole('group', { name: 'pixel-art-xl' })).queryByRole('combobox', { name: 'Image' })).toBeNull()
  })

  it('Remove takes the row away', async () => {
    await choose()
    addOne('pixel')
    fireEvent.click(screen.getByRole('button', { name: 'Remove pixel-art-xl' }))
    expect(screen.queryByRole('group', { name: 'pixel-art-xl' })).toBeNull()
  })

  it('a trigger word chip adds the word to the prompt', async () => {
    await choose()
    typePrompt('a cat')
    addOne('pixel')
    fireEvent.click(screen.getByRole('button', { name: 'pixel art' }))
    expect((screen.getByRole('textbox', { name: 'Prompt' }) as HTMLTextAreaElement).value).toBe('a cat, pixel art')
  })

  it('posts the chosen add-ons with the inputs, and leaves addons out when none', async () => {
    await choose()
    typePrompt()
    fireEvent.click(generateBtn())
    await waitFor(() => expect(posted()).toBeTruthy())
    expect(posted()!.body).not.toHaveProperty('addons')
    calls.length = 0
    addOne('pixel')
    fireEvent.change(within(screen.getByRole('group', { name: 'pixel-art-xl' })).getByRole('slider', { name: 'Strength' }), { target: { value: '1.5' } })
    addOne('lcm')
    fireEvent.click(generateBtn())
    await waitFor(() => expect(posted()).toBeTruthy())
    expect(posted()!.body.addons).toEqual([
      { id: 'pixel', strength: 1.5 },
      { id: 'lcm', strength: 1 },
    ])
  })

  it('the footer shows the strictest label of the model and its add-ons', async () => {
    await choose()
    const foot = () => within(document.querySelector('.gen-foot') as HTMLElement)
    expect(document.querySelector('.gen-foot .licence-badge')).toBeNull()
    addOne('lcm')
    expect(foot().getByText('Check licence')).toBeTruthy()
    addOne('nc')
    expect(foot().getByText('Non-commercial')).toBeTruthy()
    expect(foot().getByText('Credit required')).toBeTruthy()
    expect(foot().queryByText('Check licence')).toBeNull()
  })

  it("says the core's refusal in the user's language, one it has no words for in general ones", async () => {
    await choose()
    typePrompt()
    generateReply = { status: 400, body: { error: { code: 'AddonRefused', message: 'core words', whyCode: 'addonOtherBase' } } }
    fireEvent.click(generateBtn())
    await waitFor(() => expect(useStudio.getState().toast).toMatch(/another model/i))
    useStudio.setState({ toast: null })
    generateReply = { status: 400, body: { error: { code: 'AddonRefused', message: 'core words', whyCode: 'addonNew' } } }
    fireEvent.click(generateBtn())
    await waitFor(() => expect(useStudio.getState().toast).toBe(en.errors.general))
  })

  it('keeps each model rows to itself and never sends rows of another model', async () => {
    extraModels = [sdxl(), model({ id: 'sdxl2', name: 'SDXL Two', family: 'sdxl2', installed: true, addons: { base: [SDXL_BASE], lora: true, controlnet: true, ipadapter: true }, inputs: [{ id: 'prompt', type: 'text', label: 'Prompt', required: true }] })]
    render(<GeneratePanel />)
    fireEvent.click(await screen.findByRole('radio', { name: /^SDXL(?! Two)/ }))
    await waitFor(() => expect(addMenu()).toBeTruthy())
    addOne('pixel')
    fireEvent.click(screen.getByRole('radio', { name: /SDXL Two/ }))
    expect(screen.queryByRole('group', { name: 'pixel-art-xl' })).toBeNull()
    typePrompt()
    fireEvent.click(generateBtn())
    await waitFor(() => expect(posted()).toBeTruthy())
    expect(posted()!.body).not.toHaveProperty('addons')
    fireEvent.click(screen.getByRole('radio', { name: /^SDXL(?! Two)/ }))
    expect(screen.getByRole('group', { name: 'pixel-art-xl' })).toBeTruthy()
  })

  it('an add-on that is gone shows No longer available and holds Generate shut until removed', async () => {
    await choose()
    typePrompt()
    addOne('pixel')
    expect(generateBtn().disabled).toBe(false)
    installedAddons = [LORA2]
    act(() => {
      useStudio.setState({ jobs: [{ id: 'i1', kind: 'install-addon', label: 'x', state: 'done', progress: 1, etaSec: null, error: null, result: null, log: [] }] })
    })
    await screen.findByText(/No longer available/)
    expect(generateBtn().disabled).toBe(true)
    fireEvent.click(screen.getByRole('button', { name: 'Remove pixel-art-xl' }))
    expect(generateBtn().disabled).toBe(false)
  })

  it('a failed refetch keeps the rows and offers a retry', async () => {
    await choose()
    typePrompt()
    addOne('pixel')
    addonsFail = true
    act(() => {
      useStudio.setState({ jobs: [{ id: 'i2', kind: 'install-addon', label: 'x', state: 'failed', progress: 0, etaSec: null, error: null, result: null, log: [] }] })
    })
    await screen.findByText(/Could not read the installed add-ons/)
    expect(screen.getByRole('group', { name: 'pixel-art-xl' })).toBeTruthy()
    expect(screen.queryByText(/No longer available/)).toBeNull()
    expect(generateBtn().disabled).toBe(false)
    addonsFail = false
    fireEvent.click(screen.getByRole('button', { name: 'Retry' }))
    await waitFor(() => expect(screen.queryByText(/Could not read the installed add-ons/)).toBeNull())
  })

  it('a typed strength out of range is blocked with its own message, and a field can be cleared while typing', async () => {
    await choose()
    typePrompt()
    addOne('pixel')
    const g = within(screen.getByRole('group', { name: 'pixel-art-xl' }))
    const n = g.getByRole('spinbutton', { name: 'Strength (number)' }) as HTMLInputElement
    fireEvent.change(n, { target: { value: '2.5' } })
    expect(generateBtn().disabled).toBe(true)
    expect(g.getByText(/Strength must be a number from 0 to 2/)).toBeTruthy()
    fireEvent.change(n, { target: { value: '' } })
    expect(n.value).toBe('')
    expect(generateBtn().disabled).toBe(true)
    fireEvent.change(n, { target: { value: '0.5' } })
    expect(generateBtn().disabled).toBe(false)
  })

  it('other errors are said in general words, the core’s behind Details', async () => {
    await choose()
    typePrompt()
    generateReply = { status: 409, body: { error: { code: 'NeedsGpu', message: 'No GPU free' } } }
    fireEvent.click(generateBtn())
    await waitFor(() => expect(useStudio.getState().toast).toBe(en.errors.general))
    expect(technicalOf(en.errors.general)).toBe('NeedsGpu: No GPU free')
  })

  it('says a refusal in Korean', async () => {
    useStudio.setState({ lang: 'ko' })
    render(<GeneratePanel />)
    fireEvent.click(await screen.findByRole('radio', { name: /SDXL/ }))
    await waitFor(() => expect(screen.getByRole('combobox', { name: '애드온 추가' })).toBeTruthy())
    fireEvent.change(screen.getByRole('textbox', { name: '프롬프트' }), { target: { value: 'a' } })
    generateReply = { status: 400, body: { error: { code: 'AddonRefused', message: 'core words', whyCode: 'addonOtherBase' } } }
    fireEvent.click(screen.getByRole('button', { name: '생성' }))
    await waitFor(() => expect(useStudio.getState().toast).toContain('다른 모델용'))
  })

  it('reads in Korean', async () => {
    useStudio.setState({ lang: 'ko' })
    render(<GeneratePanel />)
    fireEvent.click(await screen.findByRole('radio', { name: /SDXL/ }))
    await waitFor(() => expect(screen.getByRole('combobox', { name: '애드온 추가' })).toBeTruthy())
    expect(screen.getByText('애드온')).toBeTruthy()
  })
})
