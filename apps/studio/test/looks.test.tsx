// Looks in the studio (model engine stage 3b, Decision 7): a look picker above the model's form (None, then every look
// with its preview; choosing one selects its model), what the look sets as read-only chips with Change (which detaches
// into the normal fields: a generation without the look), Update available with Update, the model-changed and deleted
// notes, Save as look… on the recipe card and in the context menu (a name, and a question when the name is taken), the
// Looks manager in Settings › Models, the missing model and add-on questions, and the toast of a look result.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { GeneratePanel } from '../src/panels/GeneratePanel'
import { MediaPanel } from '../src/panels/MediaPanel'
import { ProjectBar } from '../src/panels/Layout'
import { SaveLookDialog } from '../src/panels/SaveLookDialog'
import { ConfirmDialog } from '../src/ui/ConfirmDialog'
import { useStudio, type Job } from '../src/store'
import { buildFixture } from './fixtures'

const HUMAN = { kind: 'human', name: 'user' }
const NEON = {
  id: 'neon',
  name: 'Neon noir',
  version: 3,
  model: 'z-image-turbo',
  addons: [
    { id: 'lora-ink', strength: 0.7 },
    { id: 'cn-union', strength: 1.2, mode: 'pose', start: 0, end: 0.8 },
  ],
  style: { before: 'neon noir,', after: 'rain, 35mm' },
  references: [{ file: 'ref-1.png', kind: 'control', addon: 'cn-union', control: { kind: 'pose' } }],
  defaults: { aspect: '9:16' },
  preview: 'preview.png',
  at: 1765300000000,
  versions: [1, 2, 3],
  pin: { version: 2, familyVersion: 'a1b2' },
  updateAvailable: true,
  familyChanged: true,
}
const SOFT = { id: 'soft', name: 'Soft light', version: 1, model: 'sdxl', addons: [], style: {}, references: [], defaults: {}, at: 1, versions: [1], pin: null, updateAvailable: false, familyChanged: false }
const GONE = { id: 'old-look', deleted: true, pin: { version: 1 }, updateAvailable: false, familyChanged: false }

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
    // A model this PC has not installed: a look of it offers the model library.
    { id: 'sdxl', name: 'SDXL', kind: 'image', output: 'image', summary: '', license: 'openrail++', commercial: true, vramGb: 10, diskGb: 7, installed: false, fit: 'fits', family: 'sdxl', inputs: [{ id: 'prompt', type: 'text', label: 'Prompt', required: true }] },
  ],
}
const CARD = {
  v: 1,
  model: 'z-image-turbo',
  modelName: 'Z-Image Turbo',
  addons: [{ id: 'lora-ink', kind: 'lora', strength: 0.7 }],
  inputs: { prompt: 'a red fox in the snow', aspect: '9:16' },
  seed: 42,
  look: { id: 'neon', version: 2 },
  style: { before: 'neon noir,', after: 'rain, 35mm' },
}
const picture = (id: string, path: string, meta: Record<string, unknown>) => ({
  id, path, kind: 'image', durationFrames: 1, srcFps: 30, width: 768, height: 1344, hasAudio: false, vfr: false, proxy: null, meta,
})

type Reply = { status: number; body: unknown }
let calls: { method: string; url: string; body: any }[] = []
let looks: unknown[] = []
let generateReplies: Reply[] = []
let saveReplies: Reply[] = []
let renameReplies: Reply[] = []
let job = 0
const jobOf = (id: string, state = 'queued'): Job => ({ id, kind: 'generate', label: 'Z-Image Turbo: a fox', state, progress: 0, etaSec: null, error: null, result: null, log: [] })
const posts = (url: string) => calls.filter((c) => c.method !== 'GET' && c.url === url)

beforeEach(() => {
  calls = []
  looks = [NEON, SOFT, GONE]
  generateReplies = []
  saveReplies = []
  renameReplies = []
  job = 0
  HTMLCanvasElement.prototype.getContext = (() => null) as never
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    const method = init?.method ?? 'GET'
    calls.push({ method, url: u, body: init?.body ? JSON.parse(init.body) : undefined })
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    const reply = (r: Reply) => new Response(JSON.stringify(r.body), { status: r.status })
    if (u === '/api/looks' && method === 'GET') return ok(looks)
    if (u === '/api/looks' && method === 'POST') {
      const r = saveReplies.shift()
      return r ? reply(r) : ok({ ...NEON, version: 4 })
    }
    if (u === '/api/looks/neon/rename') {
      const r = renameReplies.shift()
      return r ? reply(r) : ok({ ...NEON, name: calls.at(-1)!.body.name })
    }
    if (u === '/api/looks/neon/update') return ok({ ...NEON, pin: { version: 3 }, updateAvailable: false })
    if (u.startsWith('/api/looks/') && method === 'DELETE') return ok({ removed: u.split('/').at(-1) })
    if (u === '/api/generate') {
      const r = generateReplies.shift()
      return r ? reply(r) : ok(jobOf(`g${++job}`))
    }
    if (u === '/api/models') return ok(MODELS)
    if (/^\/api\/models\/[^/]+\/runs$/.test(u)) return ok({})
    if (u === '/api/addons') return ok([{ id: 'lora-ink', name: 'Ink Wash', kind: 'lora', base: ['z-image'], installed: true, label: { use: 'nonCommercial', credit: true } }])
    if (u.startsWith('/api/controls/guides')) return ok({ pose: { addon: 'cn-union', name: 'Union ControlNet', kind: 'controlnet', label: { use: 'commercial', credit: false }, mode: 'pose' }, depth: null, edges: null, softedge: null, normal: null, reference: null, install: {} })
    if (u === '/api/session') return ok({ mediaToken: 'mt' })
    if (u.endsWith('/api/settings')) return ok({ modelQuality: 'balanced', engineIdleMinutes: 15, engineRamShare: 0.5 })
    if (u.endsWith('/api/models/engine')) return ok({ running: false, parts: [] })
    return ok({ projects: [] })
  })
  const fx = buildFixture()
  const project = {
    ...fx.project,
    assets: {
      ...fx.project.assets,
      gen1: picture('gen1', 'generated/j1/fox.png', { recipe: CARD }),
    },
    lookPins: { neon: { version: 2, familyVersion: 'a1b2' }, 'old-look': { version: 1 } },
  }
  useStudio.setState({
    project: project as never,
    sequences: fx.sequences,
    currentSequence: fx.seqId,
    jobs: [],
    lang: 'en',
    tab: 'generate',
    toast: null,
    guides: {},
    recipeView: null,
    generateForm: { chosen: null, values: {}, picked: {} },
    generateFocus: 0,
    controlEdit: null,
    confirm: null,
    looks: null,
    saveLook: null,
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const lookPicker = () => screen.findByRole('radiogroup', { name: 'Look' })
const chooseNeon = async () => {
  fireEvent.click(within(await lookPicker()).getByRole('radio', { name: /Neon noir/ }))
  return screen.findByRole('region', { name: 'What the look sets' })
}

describe('the look picker', () => {
  it('lists None and every look, for any model; choosing one selects its model and shows what it sets', async () => {
    render(<GeneratePanel />)
    const picker = await lookPicker()
    const radios = within(picker).getAllByRole('radio')
    expect(radios.map((r) => r.closest('label')!.querySelector('.gen-look-name')!.textContent)).toEqual(['None', 'Neon noir', 'Soft light'])
    expect((radios[0] as HTMLInputElement).checked).toBe(true)
    // A deleted look this project used is said, not offered.
    expect(screen.getByText('Deleted looks this project used: old-look.')).toBeTruthy()
    const sets = await chooseNeon()
    expect(useStudio.getState().generateForm).toEqual(expect.objectContaining({ chosen: 'z-image-turbo', look: 'neon' }))
    // The LoRA by its name, once the installed add-ons are read.
    await waitFor(() => expect(sets.textContent).toContain('Ink Wash'))
    const text = sets.textContent!
    for (const s of ['Ink Wash', '0.7', 'Pose', '1.2', 'Shape', '9:16', 'neon noir,', 'rain, 35mm']) expect(text).toContain(s)
    // The look's add-ons, guides and settings are read-only: their fields are not shown.
    expect(screen.queryByRole('radiogroup', { name: 'Shape' })).toBeNull()
    expect(screen.queryByRole('combobox', { name: 'Add an add-on' })).toBeNull()
    expect(screen.queryByRole('combobox', { name: 'Add a guide' })).toBeNull()
    // The prompt and the seed stay the person's.
    fireEvent.change(screen.getByRole('textbox', { name: 'Prompt' }), { target: { value: 'a fox' } })
    fireEvent.click(screen.getByRole('button', { name: 'Generate' }))
    await waitFor(() => expect(posts('/api/generate').at(-1)?.body).toEqual({ look: 'neon', inputs: { prompt: 'a fox' }, actor: HUMAN }))
  })

  it('picking another model, or None, leaves the look', async () => {
    render(<GeneratePanel />)
    await chooseNeon()
    fireEvent.click(within(await lookPicker()).getByRole('radio', { name: /None/ }))
    expect(useStudio.getState().generateForm.look ?? null).toBeNull()
    expect(screen.queryByRole('region', { name: 'What the look sets' })).toBeNull()
    expect(await screen.findByRole('radiogroup', { name: 'Shape' })).toBeTruthy()
  })

  it('Update available, with Update; the model-changed note', async () => {
    render(<GeneratePanel />)
    await chooseNeon()
    expect(screen.getByText('Update available: version 3. This project uses version 2.')).toBeTruthy()
    expect(screen.getByText('The model has changed since.')).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Update' }))
    await waitFor(() => expect(posts('/api/looks/neon/update')[0]?.body).toEqual({ actor: HUMAN }))
    await waitFor(() => expect(useStudio.getState().toast).toBe('This project now uses version 3 of Neon noir. Pictures made before keep their recipes.'))
  })

  it('Change detaches the look into the normal fields: settings, LoRAs, guides, the style joined to the prompt', async () => {
    // The look's pose picture is in this project already (a generation with the look imported it).
    const s = useStudio.getState()
    useStudio.setState({ project: { ...s.project!, assets: { ...s.project!.assets, ref1: picture('ref1', 'looks/neon/ref-1.png', { lookRef: { look: 'neon', file: 'ref-1.png', sha256: 'x' }, control: { kind: 'pose' } }) } } as never })
    render(<GeneratePanel />)
    await chooseNeon()
    fireEvent.change(screen.getByRole('textbox', { name: 'Prompt' }), { target: { value: 'a fox' } })
    await waitFor(() => expect(screen.getByRole('region', { name: 'What the look sets' }).textContent).toContain('Ink Wash'))
    fireEvent.click(screen.getByRole('button', { name: 'Change' }))
    expect(screen.queryByRole('region', { name: 'What the look sets' })).toBeNull()
    const st = useStudio.getState()
    expect(st.generateForm.look ?? null).toBeNull()
    expect(st.generateForm.picked['z-image-turbo']).toEqual([{ id: 'lora-ink', name: 'Ink Wash', strength: 0.7 }])
    expect(st.guides['z-image-turbo']).toEqual([expect.objectContaining({ kind: 'pose', source: 'map', map: 'ref1', strength: 1.2, start: 0, end: 0.8 })])
    expect(((await screen.findByRole('textbox', { name: 'Prompt' })) as HTMLTextAreaElement).value).toBe('neon noir, a fox rain, 35mm')
    expect((screen.getByRole('radio', { name: '9:16' }) as HTMLInputElement).checked).toBe(true)
    fireEvent.click(screen.getByRole('button', { name: 'Generate' }))
    await waitFor(() => expect(posts('/api/generate').at(-1)?.body).toEqual(expect.objectContaining({ model: 'z-image-turbo', inputs: { prompt: 'neon noir, a fox rain, 35mm', aspect: '9:16' } })))
    expect(posts('/api/generate').at(-1)?.body.look).toBeUndefined()
  })

  it('Change says which reference pictures it leaves out (not in this project yet)', async () => {
    render(<GeneratePanel />)
    await chooseNeon()
    fireEvent.click(screen.getByRole('button', { name: 'Change' }))
    expect(useStudio.getState().toast).toBe('Left out until you generate with this look once: pose.')
    expect(useStudio.getState().guides['z-image-turbo'] ?? []).toEqual([])
  })

  it('a look whose model is not installed offers the model library', async () => {
    const opened = vi.fn()
    window.addEventListener('ovs:show-model-store', opened)
    render(
      <>
        <GeneratePanel />
        <ConfirmDialog />
      </>,
    )
    fireEvent.click(within(await lookPicker()).getByRole('radio', { name: /Soft light/ }))
    const ask = await screen.findByRole('dialog')
    expect(ask.textContent).toContain('Soft light uses SDXL, which isn’t installed.')
    fireEvent.click(within(ask).getByRole('button', { name: 'Show model' }))
    await waitFor(() => expect(opened).toHaveBeenCalled())
    expect((opened.mock.calls[0]![0] as CustomEvent).detail).toEqual({ view: 'models', q: 'SDXL' })
    expect(useStudio.getState().generateForm.look ?? null).toBeNull()
    window.removeEventListener('ovs:show-model-store', opened)
  })

  it('an add-on the look needs that is gone asks to run without it, then sends withoutMissing', async () => {
    generateReplies = [
      { status: 409, body: { error: { code: 'LookAddonMissing', message: 'the add-on lora-old of the look Neon noir is not installed', look: 'neon', addon: 'lora-old', installed: false, whyCode: 'lookAddonMissing' } } },
    ]
    render(
      <>
        <GeneratePanel />
        <ConfirmDialog />
      </>,
    )
    await chooseNeon()
    fireEvent.change(screen.getByRole('textbox', { name: 'Prompt' }), { target: { value: 'a fox' } })
    fireEvent.click(screen.getByRole('button', { name: 'Generate' }))
    const ask = await screen.findByRole('dialog')
    expect(ask.textContent).toContain('The add-on lora-old of Neon noir isn’t installed: it may have been removed from where it came from.')
    fireEvent.click(within(ask).getByRole('button', { name: 'Generate anyway' }))
    await waitFor(() => expect(posts('/api/generate')).toHaveLength(2))
    expect(posts('/api/generate')[1]!.body).toEqual({ look: 'neon', inputs: { prompt: 'a fox' }, withoutMissing: true, actor: HUMAN })
  })

  it('the model refused at Generate asks to open the library; other refusals are said in words', async () => {
    generateReplies = [{ status: 409, body: { error: { code: 'LookDeleted', message: 'deleted', look: 'neon', whyCode: 'lookDeleted' } } }]
    render(<GeneratePanel />)
    await chooseNeon()
    fireEvent.change(screen.getByRole('textbox', { name: 'Prompt' }), { target: { value: 'a fox' } })
    fireEvent.click(screen.getByRole('button', { name: 'Generate' }))
    await waitFor(() => expect(useStudio.getState().toast).toBe('Neon noir was deleted. Generate without it (None), or save a new look.'))
  })

  it('the toast of a look result says what the core noted', async () => {
    generateReplies = [{ status: 200, body: { ...jobOf('g9'), look: { id: 'neon', version: 2, pins: false, without: ['lora-old'], droppedDefaults: ['steps'], notes: ['The look Neon noir sets steps, which Z-Image Turbo no longer takes: left out.'] } } }]
    render(<GeneratePanel />)
    await chooseNeon()
    fireEvent.change(screen.getByRole('textbox', { name: 'Prompt' }), { target: { value: 'a fox' } })
    fireEvent.click(screen.getByRole('button', { name: 'Generate' }))
    await waitFor(() => expect(useStudio.getState().jobs.some((j) => j.id === 'g9')).toBe(true))
    expect(useStudio.getState().toast).toBeNull()
    act(() => useStudio.setState((s) => ({ jobs: s.jobs.map((j) => (j.id === 'g9' ? { ...j, state: 'done', result: { assets: ['x'] } } : j)) })))
    await waitFor(() =>
      expect(useStudio.getState().toast).toBe(
        'Made with Neon noir (version 2) — in Media. Without lora-old. The model no longer takes the look’s “Steps”, so it was left out.',
      ),
    )
  })

  it('a project pinned to an older version shows and sends that version, not the newest', async () => {
    // Version 3 (newest) sets nothing; version 2, which this project pins, sets the shape, another LoRA strength and style.
    looks = [{ ...NEON, defaults: {}, addons: [{ id: 'lora-ink', strength: 0.3 }], style: { before: 'v3,' }, references: [], pinned: { ...NEON, version: 2, versions: undefined, pin: undefined, defaults: { aspect: '1:1' }, addons: [{ id: 'lora-ink', strength: 0.9 }], style: { before: 'old style,', after: 'v2' } } }]
    render(<GeneratePanel />)
    const sets = await chooseNeon()
    await waitFor(() => expect(sets.textContent).toContain('Ink Wash'))
    expect(sets.textContent).toContain('0.9')
    expect(sets.textContent).toContain('1:1')
    expect(sets.textContent).toContain('old style,')
    expect(sets.textContent).not.toContain('v3,')
    expect(screen.getByText('Update available: version 3. This project uses version 2.')).toBeTruthy()
    // The pinned version sets the shape: no Shape field, and the body does not override it.
    expect(screen.queryByRole('radiogroup', { name: 'Shape' })).toBeNull()
    fireEvent.change(screen.getByRole('textbox', { name: 'Prompt' }), { target: { value: 'a fox' } })
    fireEvent.click(screen.getByRole('button', { name: 'Generate' }))
    await waitFor(() => expect(posts('/api/generate').at(-1)?.body).toEqual({ look: 'neon', inputs: { prompt: 'a fox' }, actor: HUMAN }))
    // Change puts the pinned version in the fields.
    fireEvent.click(screen.getByRole('button', { name: 'Change' }))
    const st = useStudio.getState()
    expect(st.generateForm.picked['z-image-turbo']).toEqual([{ id: 'lora-ink', name: 'Ink Wash', strength: 0.9 }])
    expect(st.generateForm.values['z-image-turbo']).toEqual(expect.objectContaining({ aspect: '1:1', prompt: 'old style, a fox v2' }))
  })

  it('the style is joined with one space between parts, the prompt kept as typed', async () => {
    render(<GeneratePanel />)
    await chooseNeon()
    fireEvent.change(screen.getByRole('textbox', { name: 'Prompt' }), { target: { value: '  a fox,  at night ' } })
    fireEvent.click(screen.getByRole('button', { name: 'Change' }))
    expect(useStudio.getState().generateForm.values['z-image-turbo']!.prompt).toBe('neon noir, a fox,  at night rain, 35mm')
  })

  it('the licence badge with a look counts its guide maps', async () => {
    looks = [{ ...SOFT, id: 'nc', name: 'NC map', model: 'z-image-turbo', references: [{ file: 'r.png', kind: 'control', addon: 'cn-union', control: { kind: 'pose', label: { use: 'nonCommercial', credit: false } } }] }]
    render(<GeneratePanel />)
    fireEvent.click(within(await lookPicker()).getByRole('radio', { name: /NC map/ }))
    await screen.findByRole('region', { name: 'What the look sets' })
    expect(document.querySelector('.gen-foot')!.textContent).toContain('Non-commercial')
  })

  it('reads the looks again when the core says they changed (an agent saved one) and when the window comes back', async () => {
    render(<GeneratePanel />)
    await lookPicker()
    const reads = () => calls.filter((c) => c.method === 'GET' && c.url === '/api/looks').length
    await waitFor(() => expect(reads()).toBeGreaterThan(0))
    const before = reads()
    looks = [NEON, SOFT, GONE, { ...SOFT, id: 'ink', name: 'Ink', model: 'z-image-turbo' }]
    act(() => useStudio.getState().handleEvent({ type: 'looks' }))
    await waitFor(() => expect(within(screen.getByRole('radiogroup', { name: 'Look' })).getByRole('radio', { name: /Ink/ })).toBeTruthy())
    expect(reads()).toBe(before + 1)
    act(() => {
      window.dispatchEvent(new Event('focus'))
    })
    await waitFor(() => expect(reads()).toBe(before + 2))
  })

  it('a look with no picture shows its model’s name in the tile, not a blank box', async () => {
    looks = [{ ...SOFT, model: 'z-image-turbo' }]
    render(<GeneratePanel />)
    const tile = within(await lookPicker()).getByRole('radio', { name: /Soft light/ }).closest('label')!
    const thumb = tile.querySelector('.gen-look-thumb')!
    expect(thumb.classList.contains('empty')).toBe(false)
    expect(thumb.textContent).toBe('Z-Image Turbo')
  })

  it('a reference no add-on of the look takes is not shown as a guide, and Change leaves it', async () => {
    // Saved before 3b's fix: a picture with no add-on, which generation never used.
    looks = [{ ...NEON, references: [...NEON.references, { file: 'ref-2.png', kind: 'reference' }] }]
    const s = useStudio.getState()
    useStudio.setState({
      project: {
        ...s.project!,
        assets: {
          ...s.project!.assets,
          ref1: picture('ref1', 'looks/neon/ref-1.png', { lookRef: { look: 'neon', file: 'ref-1.png', sha256: 'x' }, control: { kind: 'pose' } }),
          ref2: picture('ref2', 'looks/neon/ref-2.png', { lookRef: { look: 'neon', file: 'ref-2.png', sha256: 'y' } }),
        },
      } as never,
    })
    render(<GeneratePanel />)
    const sets = await chooseNeon()
    expect(sets.querySelectorAll('.recipe-guides li')).toHaveLength(1)
    expect(sets.textContent).not.toContain('Reference picture')
    fireEvent.click(screen.getByRole('button', { name: 'Change' }))
    expect(useStudio.getState().guides['z-image-turbo']).toEqual([expect.objectContaining({ kind: 'pose', map: 'ref1' })])
    expect(useStudio.getState().toast).toBeNull()
  })

  it('in Korean', async () => {
    useStudio.setState({ lang: 'ko' })
    render(<GeneratePanel />)
    const picker = await screen.findByRole('radiogroup', { name: '룩' })
    expect(within(picker).getByRole('radio', { name: /없음/ })).toBeTruthy()
    fireEvent.click(within(picker).getByRole('radio', { name: /Neon noir/ }))
    expect(await screen.findByRole('region', { name: '룩이 정하는 것' })).toBeTruthy()
    expect(screen.getByRole('button', { name: '바꾸기' })).toBeTruthy()
    expect(screen.getByRole('button', { name: '업데이트' })).toBeTruthy()
  })
})

describe('Save as look…', () => {
  const itemOf = (name: string) => screen.getAllByTestId('media-item').find((li) => `${li.textContent}${li.title}`.includes(name))!

  it('from the context menu: a name, then the card is saved as a look; a taken name asks to save its next version', async () => {
    saveReplies = [{ status: 409, body: { error: { code: 'LookExists', message: 'taken', look: 'neon', name: 'Neon noir', version: 3, whyCode: 'lookExists' } } }]
    render(
      <>
        <MediaPanel />
        <SaveLookDialog />
      </>,
    )
    fireEvent.contextMenu(itemOf('fox.png'), { clientX: 40, clientY: 50 })
    fireEvent.click(within(screen.getByRole('menu')).getByRole('menuitem', { name: /Save as look/ }))
    const dialog = await screen.findByRole('dialog', { name: 'Save as look' })
    const save = within(dialog).getByRole('button', { name: 'Save look' }) as HTMLButtonElement
    expect(save.disabled).toBe(true)
    fireEvent.change(within(dialog).getByRole('textbox', { name: 'Name' }), { target: { value: 'Neon noir' } })
    fireEvent.click(save)
    await waitFor(() => expect(posts('/api/looks')[0]?.body).toEqual({ from: { asset: 'gen1' }, name: 'Neon noir', actor: HUMAN }))
    expect(await within(dialog).findByText('There is already a look named Neon noir. Save this as its version 4? Version 3 is kept.')).toBeTruthy()
    // Refused: said there, and it can be pressed again.
    saveReplies = [{ status: 500, body: { error: { code: 'Io', message: 'No space left on device (os error 112)' } } }]
    fireEvent.click(within(dialog).getByRole('button', { name: 'Save version 4' }))
    expect((await within(dialog).findByRole('alert')).textContent).toContain('The disk is full')
    fireEvent.click(within(dialog).getByRole('button', { name: 'Save version 4' }))
    await waitFor(() => expect(posts('/api/looks')[2]?.body).toEqual({ from: { asset: 'gen1' }, name: 'Neon noir', overwrite: true, actor: HUMAN }))
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
    expect(useStudio.getState().toast).toBe('Saved the look Neon noir. Choose it in Generate.')
  })

  it('from the recipe card; the card names the look it was made with', async () => {
    render(
      <>
        <MediaPanel />
        <SaveLookDialog />
      </>,
    )
    act(() => useStudio.setState({ tab: 'media', recipeView: 'gen1' }))
    const card = await screen.findByRole('region', { name: 'Recipe' })
    await waitFor(() => expect(card.textContent).toContain('Neon noir · version 2'))
    fireEvent.click(within(card).getByRole('button', { name: 'Save look' }))
    expect(await screen.findByRole('dialog', { name: 'Save as look' })).toBeTruthy()
    expect(useStudio.getState().saveLook).toEqual({ asset: 'gen1' })
  })

  it('a refusal stays in the dialog, in words', async () => {
    saveReplies = [{ status: 409, body: { error: { code: 'GuideMissing', message: 'gone', asset: 'map1', addon: 'cn', whyCode: 'guideMissing' } } }]
    render(<SaveLookDialog />)
    act(() => useStudio.setState({ saveLook: { asset: 'gen1' } }))
    const dialog = await screen.findByRole('dialog', { name: 'Save as look' })
    fireEvent.change(within(dialog).getByRole('textbox', { name: 'Name' }), { target: { value: 'X' } })
    fireEvent.click(within(dialog).getByRole('button', { name: 'Save look' }))
    expect(await within(dialog).findByText('A guide picture of this recipe is no longer in the project, so the look can’t keep it.')).toBeTruthy()
  })
})

describe('Change the prompt… on a look result', () => {
  it('chooses the look again when it is here; when it is gone, the style goes into the prompt', async () => {
    const { changeThePrompt } = await import('../src/recipes')
    render(<GeneratePanel />)
    await lookPicker()
    await act(() => changeThePrompt('gen1'))
    expect(useStudio.getState().generateForm.look).toBe('neon')
    expect(useStudio.getState().generateForm.values['z-image-turbo']!.prompt).toBe('a red fox in the snow')
    // The look is gone (deleted): its style is kept in the prompt.
    looks = [SOFT]
    useStudio.setState({ looks: null })
    await act(() => changeThePrompt('gen1'))
    expect(useStudio.getState().generateForm.look ?? null).toBeNull()
    expect(useStudio.getState().generateForm.values['z-image-turbo']!.prompt).toBe('neon noir, a red fox in the snow rain, 35mm')
  })
})

describe('Settings › Models › Looks', () => {
  it('lists every look with its preview, model and versions; Delete asks first', async () => {
    useStudio.setState({ theme: 'system', language: 'system' })
    render(
      <>
        <ProjectBar />
        <ConfirmDialog />
      </>,
    )
    fireEvent.click(screen.getByRole('menuitem', { name: 'File' }))
    fireEvent.click(screen.getByRole('menuitem', { name: /Settings/ }))
    const dialog = screen.getAllByRole('dialog')[0]!
    fireEvent.click(within(dialog).getByRole('tab', { name: 'Models' }))
    const list = await within(dialog).findByRole('list', { name: 'Looks' })
    await waitFor(() => expect(within(list).getAllByRole('listitem')).toHaveLength(2))
    const neon = within(list).getAllByRole('listitem')[0]!
    expect(neon.textContent).toContain('Neon noir')
    await waitFor(() => expect(neon.textContent).toContain('Z-Image Turbo · version 3'))
    expect(neon.textContent).toContain('Versions kept: 1, 2, 3')
    // A look with no picture: its model's name where the picture would be.
    const soft = within(list).getAllByRole('listitem')[1]!
    await waitFor(() => expect(soft.querySelector('.look-row-thumb')!.textContent).toBe('SDXL'))
    fireEvent.click(within(neon).getByRole('button', { name: 'Delete Neon noir' }))
    const ask = await screen.findByRole('dialog', { name: /Delete the look Neon noir/ })
    expect(calls.some((c) => c.method === 'DELETE')).toBe(false)
    fireEvent.click(within(ask).getByRole('button', { name: 'Delete' }))
    await waitFor(() => expect(calls.find((c) => c.method === 'DELETE')).toEqual({ method: 'DELETE', url: '/api/looks/neon', body: { actor: HUMAN } }))
  })

  it('Rename edits the name in place; a name another look has is said in the row', async () => {
    renameReplies = [{ status: 409, body: { error: { code: 'LookExists', message: 'taken', look: 'soft', name: 'Soft light', version: 1, whyCode: 'lookExists' } } }]
    useStudio.setState({ theme: 'system', language: 'system' })
    render(<ProjectBar />)
    fireEvent.click(screen.getByRole('menuitem', { name: 'File' }))
    fireEvent.click(screen.getByRole('menuitem', { name: /Settings/ }))
    const dialog = screen.getAllByRole('dialog')[0]!
    fireEvent.click(within(dialog).getByRole('tab', { name: 'Models' }))
    const list = await within(dialog).findByRole('list', { name: 'Looks' })
    await waitFor(() => expect(within(list).getAllByRole('listitem')).toHaveLength(2))
    const neon = () => within(list).getAllByRole('listitem')[0]!
    fireEvent.click(within(neon()).getByRole('button', { name: 'Rename Neon noir' }))
    const box = within(neon()).getByRole('textbox', { name: 'Name' }) as HTMLInputElement
    expect(box.value).toBe('Neon noir')
    expect(document.activeElement).toBe(box)
    fireEvent.change(box, { target: { value: 'Soft light' } })
    fireEvent.keyDown(box, { key: 'Enter' })
    await waitFor(() => expect(posts('/api/looks/neon/rename')[0]?.body).toEqual({ name: 'Soft light', actor: HUMAN }))
    expect(await within(neon()).findByText('There is already a look named Soft light.')).toBeTruthy()
    fireEvent.change(box, { target: { value: '네온 밤' } })
    fireEvent.click(within(neon()).getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(posts('/api/looks/neon/rename')[1]?.body).toEqual({ name: '네온 밤', actor: HUMAN }))
    await waitFor(() => expect(within(neon()).queryByRole('textbox')).toBeNull())
    // Escape leaves the name as it was.
    fireEvent.click(within(neon()).getByRole('button', { name: /^Rename / }))
    fireEvent.keyDown(within(neon()).getByRole('textbox', { name: 'Name' }), { key: 'Escape' })
    expect(within(neon()).queryByRole('textbox')).toBeNull()
    expect(posts('/api/looks/neon/rename')).toHaveLength(2)
  })
})
