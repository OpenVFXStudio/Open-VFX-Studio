// Techniques in the studio (model engine stage 3c, Decision 9): the Model | Technique switch at the top of Generate;
// the technique tiles, its form from the declared inputs, Uses with Install for what is missing, the version and pin
// line with Update, Show code, and Run; a pipeline result's recipe card (its steps, the technique and version, the code
// collapsed) with Make again; Save as technique… from the card or the context menu; the Techniques manager in
// Settings › Models (rename, delete, the versions kept and their code); Korean.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { GeneratePanel } from '../src/panels/GeneratePanel'
import { MediaPanel } from '../src/panels/MediaPanel'
import { ProjectBar } from '../src/panels/Layout'
import { SaveTechniqueDialog } from '../src/panels/SaveTechniqueDialog'
import { MakeAgainDialog } from '../src/panels/MakeAgainDialog'
import { ConfirmDialog } from '../src/ui/ConfirmDialog'
import { describeEdit } from '../src/panels/HistoryPanel'
import { jobLine } from '../src/panels/JobsPanel'
import { en } from '../src/i18n/en'
import { ko } from '../src/i18n/ko'
import { useStudio, type Job } from '../src/store'
import { buildFixture } from './fixtures'

const HUMAN = { kind: 'human', name: 'user' }

/** Not pinned yet, everything installed. */
const GRAIN = {
  id: 'film-grain',
  name: 'Film grain',
  version: 1,
  description: 'Adds film grain to a picture.',
  code: 'v1-pipeline.py',
  inputs: [
    { id: 'picture', type: 'asset', label: 'Picture', required: true, accepts: ['image'] },
    { id: 'amount', type: 'integer', label: 'Amount', required: false, default: 3, min: 1, max: 9 },
  ],
  models: ['z-image-turbo'],
  addons: [],
  at: 1,
  versions: [1],
  missing: [],
  pin: null,
  updateAvailable: false,
  familyChanged: false,
}
/** Version 2 is the newest; this project pins version 1, whose form differs. */
const RELIGHT_V1 = {
  id: 'depth-relight',
  name: 'Depth relight',
  version: 1,
  code: 'v1-pipeline.py',
  inputs: [
    { id: 'photo', type: 'asset', label: 'Photo', required: true, accepts: ['image'] },
    { id: 'prompt', type: 'text', label: 'Prompt', required: true },
    { id: 'steps', type: 'integer', label: 'Steps', required: false, default: 8 },
  ],
  models: ['z-image-turbo', 'depth-anything-v2-small'],
  addons: [],
  at: 1,
  missing: [],
}
const RELIGHT = {
  ...RELIGHT_V1,
  version: 2,
  description: 'Relights a photo from its depth.',
  code: 'v2-pipeline.py',
  inputs: [
    { id: 'photo', type: 'asset', label: 'Photo', required: true, accepts: ['image'] },
    { id: 'prompt', type: 'text', label: 'Prompt', required: true },
    { id: 'light', type: 'choice', label: 'Light', required: false, options: ['warm', 'cold'], default: 'warm' },
  ],
  preview: 'v2-preview.png',
  versions: [1, 2],
  pin: { version: 1, models: { 'z-image-turbo': { familyVersion: 'a1b2', variants: { transformer: 'bf16' } } } },
  pinned: RELIGHT_V1,
  updateAvailable: true,
  familyChanged: true,
}
/** Its model and its add-on are not installed. */
const ZOOM = {
  id: 'slow-zoom',
  name: 'Slow zoom',
  version: 1,
  code: 'v1-pipeline.py',
  inputs: [{ id: 'prompt', type: 'text', label: 'Prompt', required: true }],
  models: ['sdxl'],
  addons: ['lora-ink'],
  at: 1,
  versions: [1],
  missing: [
    { id: 'sdxl', kind: 'model', name: 'SDXL', verified: true },
    { id: 'lora-ink', kind: 'addon', name: 'Ink Wash', verified: true },
  ],
  pin: null,
  updateAvailable: false,
  familyChanged: false,
}
const GONE = { id: 'old-trick', name: 'Old trick', deleted: true, pin: { version: 1, models: {} }, updateAvailable: false, familyChanged: false }

const MODELS = {
  gpu: { vendor: 'nvidia', name: 'RTX', vramGb: 32 },
  models: [
    {
      id: 'z-image-turbo', name: 'Z-Image Turbo', kind: 'image', output: 'image', summary: '', license: 'Apache-2.0', commercial: true, vramGb: 16, diskGb: 20,
      installed: true, fit: 'fits', family: 'z-image-turbo', addons: { base: ['z-image'], lora: true, controlnet: false, ipadapter: false },
      inputs: [{ id: 'prompt', type: 'text', label: 'Prompt', required: true }],
    },
    { id: 'depth-anything-v2-small', name: 'Depth Anything V2 Small', kind: 'depth', output: 'depth', summary: '', license: 'Apache-2.0', commercial: true, vramGb: 1, diskGb: 0.1, installed: true, fit: 'fits', inputs: [] },
    { id: 'sdxl', name: 'SDXL', kind: 'image', output: 'image', summary: '', license: 'openrail++', commercial: true, vramGb: 10, diskGb: 7, installed: false, fit: 'fits', family: 'sdxl', inputs: [] },
  ],
}
const CODE = (v: number) => `def pipeline(kit, inputs):\n    # version ${v}\n    return []\n`
const PIPE_CARD = {
  v: 1,
  model: 'z-image-turbo',
  modelName: 'Film grain',
  addons: [],
  inputs: { picture: { asset: 'src1' }, amount: 3, seed: 7 },
  seed: 7,
  pipeline: {
    code: CODE(1),
    sha256: 'ab'.repeat(32),
    name: 'Film grain',
    models: ['z-image-turbo', 'depth-anything-v2-small'],
    addons: [],
    steps: [
      { model: 'depth-anything-v2-small', familyVersion: '0123456789abcdef0123456789abcdef01234567' },
      { model: 'z-image-turbo', familyVersion: 'a1b2c3d4e5f6', variants: { transformer: 'bf16' } },
    ],
  },
  technique: { id: 'film-grain', version: 1 },
}
const ONE_OFF_CARD = { ...PIPE_CARD, modelName: 'Quick test', technique: undefined, pipeline: { ...PIPE_CARD.pipeline, name: 'Quick test' } }
const MADE = {
  pipeline: true,
  model: 'z-image-turbo',
  modelName: 'Z-Image Turbo',
  status: { use: 'commercial', credit: false },
  models: [
    { id: 'z-image-turbo', name: 'Z-Image Turbo' },
    { id: 'depth-anything-v2-small', name: 'Depth Anything V2 Small' },
  ],
  addons: [],
  guides: [],
}
const picture = (id: string, path: string, meta: Record<string, unknown>) => ({
  id, path, kind: 'image', durationFrames: 1, srcFps: 30, width: 768, height: 768, hasAudio: false, vfr: false, proxy: null, meta,
})

type Reply = { status: number; body: unknown }
let calls: { method: string; url: string; body: any }[] = []
let techniques: unknown[] = []
let runReplies: Reply[] = []
let saveReplies: Reply[] = []
let renameReplies: Reply[] = []
let againReply: Reply | null = null
let job = 0
const jobOf = (id: string, state = 'queued'): Job => ({ id, kind: 'pipeline', label: 'Technique: Film grain', subject: 'Film grain', state, progress: 0, etaSec: null, error: null, result: null, log: [] })
const posts = (url: string) => calls.filter((c) => c.method !== 'GET' && c.url === url)
const gets = (url: string) => calls.filter((c) => c.method === 'GET' && c.url === url)

beforeEach(() => {
  calls = []
  techniques = [GRAIN, RELIGHT, ZOOM, GONE]
  runReplies = []
  saveReplies = []
  renameReplies = []
  againReply = null
  job = 0
  HTMLCanvasElement.prototype.getContext = (() => null) as never
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    const method = init?.method ?? 'GET'
    calls.push({ method, url: u, body: init?.body ? JSON.parse(init.body) : undefined })
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    const reply = (r: Reply) => new Response(JSON.stringify(r.body), { status: r.status })
    if (u === '/api/techniques' && method === 'GET') return ok(techniques)
    if (u === '/api/techniques' && method === 'POST') {
      const r = saveReplies.shift()
      return r ? reply(r) : ok({ ...GRAIN, name: calls.at(-1)!.body.name, version: 2, versions: [1, 2] })
    }
    let mm = /^\/api\/techniques\/([^/]+)\/code\?version=(\d+)$/.exec(u)
    if (mm) return ok({ id: mm[1], name: 'x', version: Number(mm[2]), file: `v${mm[2]}-pipeline.py`, code: CODE(Number(mm[2])), sha256: 'ab' })
    if ((mm = /^\/api\/techniques\/([^/]+)\/run$/.exec(u))) {
      const r = runReplies.shift()
      return r ? reply(r) : ok({ ...jobOf(`p${++job}`), technique: { id: mm[1], version: 1, pins: true } })
    }
    if ((mm = /^\/api\/techniques\/([^/]+)\/rename$/.exec(u))) {
      const r = renameReplies.shift()
      return r ? reply(r) : ok({ ...GRAIN, name: calls.at(-1)!.body.name })
    }
    if (u === '/api/techniques/depth-relight/update') return ok({ ...RELIGHT, pin: { version: 2, models: {} }, updateAvailable: false })
    if (u.startsWith('/api/techniques/') && method === 'DELETE') return ok({ removed: u.split('/').at(-1) })
    if (u === '/api/recipes/again') return againReply ? reply(againReply) : ok({ jobs: [jobOf('again1')] })
    if (/^\/api\/models\/[^/]+\/install$/.test(u)) return ok({ id: 'i1', kind: 'install-model', label: 'Install SDXL (7 GB)', state: 'queued', progress: 0, etaSec: null, error: null, result: null, log: [] })
    if (u === '/api/models') return ok(MODELS)
    if (/^\/api\/models\/[^/]+\/runs$/.test(u)) return ok({})
    if (u === '/api/addons') return ok([])
    if (u === '/api/looks') return ok([])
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
      src1: picture('src1', 'media/street.png', {}),
      pipe1: picture('pipe1', 'generated/p1/grain.png', { recipe: PIPE_CARD, made: MADE }),
      pipe2: picture('pipe2', 'generated/p2/quick.png', { recipe: ONE_OFF_CARD, made: MADE }),
    },
    techniquePins: { 'depth-relight': RELIGHT.pin, 'old-trick': { version: 1, models: {} } },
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
    techniqueForm: { on: false, chosen: null, values: {}, ran: null },
    generateFocus: 0,
    controlEdit: null,
    confirm: null,
    looks: null,
    techniques: null,
    saveLook: null,
    saveTechnique: null,
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const toTechniques = async () => {
  fireEvent.click(within(await screen.findByRole('radiogroup', { name: 'Make with' })).getByRole('radio', { name: 'Technique' }))
  return screen.findByRole('radiogroup', { name: 'Technique' })
}
const choose = async (name: RegExp) => {
  fireEvent.click(within(await toTechniques()).getByRole('radio', { name }))
}

describe('the Model | Technique switch', () => {
  it('shows the technique tiles, then the chosen one’s form from its declared inputs; Run posts the inputs', async () => {
    render(<GeneratePanel />)
    const tiles = await toTechniques()
    // The models' list and form are not shown in this view.
    expect(screen.queryByRole('radiogroup', { name: 'Models' })).toBeNull()
    expect(within(tiles).getAllByRole('radio').map((r) => r.closest('label')!.querySelector('.gen-look-name')!.textContent)).toEqual(['Film grain', 'Depth relight', 'Slow zoom'])
    // A tile with no picture shows the technique's name, never a blank box.
    const thumb = within(tiles).getByRole('radio', { name: /Film grain/ }).closest('label')!.querySelector('.gen-look-thumb')!
    expect(thumb.classList.contains('empty')).toBe(false)
    expect(thumb.textContent).toBe('Film grain')
    // A deleted technique is named by its last name (the core keeps it).
    expect(screen.getByText('Deleted techniques this project used: Old trick.')).toBeTruthy()
    fireEvent.click(within(tiles).getByRole('radio', { name: /Film grain/ }))
    const form = await screen.findByRole('region', { name: 'Film grain' })
    expect(form.textContent).toContain('Adds film grain to a picture.')
    expect(form.textContent).toContain('Version 1')
    expect(form.textContent).toContain('This project will keep version 1 from its first run.')
    // Uses: its models by name.
    expect(within(form).getByRole('list', { name: 'Uses' }).textContent).toContain('Z-Image Turbo')
    const run = within(form).getByRole('button', { name: 'Run' }) as HTMLButtonElement
    expect(run.disabled).toBe(true)
    expect(form.textContent).toContain('Picture is empty.')
    expect((within(form).getByRole('spinbutton', { name: 'Amount' }) as HTMLInputElement).value).toBe('3')
    fireEvent.change(within(form).getByRole('combobox', { name: 'Picture' }), { target: { value: 'src1' } })
    fireEvent.click(run)
    // A second press before the core has answered is the same press.
    fireEvent.click(run)
    await waitFor(() => expect(posts('/api/techniques/film-grain/run')[0]?.body).toEqual({ inputs: { picture: 'src1', amount: 3 }, actor: HUMAN }))
    await waitFor(() => expect(useStudio.getState().jobs.some((j) => j.id === 'p1')).toBe(true))
    act(() => useStudio.setState((s) => ({ jobs: s.jobs.map((j) => (j.id === 'p1' ? { ...j, state: 'done', result: { assets: ['x'] } } : j)) })))
    await waitFor(() => expect(useStudio.getState().toast).toBe('Made with Film grain (version 1) — in Media. This project now uses version 1 of the technique.'))
    expect(posts('/api/techniques/film-grain/run')).toHaveLength(1)
    // Back to Model: the model list again.
    fireEvent.click(within(screen.getByRole('radiogroup', { name: 'Make with' })).getByRole('radio', { name: 'Model' }))
    expect(await screen.findByRole('radiogroup', { name: 'Models' })).toBeTruthy()
  })

  it('Show code shows the code of the version in use, and says it runs on this PC', async () => {
    render(<GeneratePanel />)
    await choose(/Film grain/)
    const form = await screen.findByRole('region', { name: 'Film grain' })
    fireEvent.click(within(form).getByRole('button', { name: 'Show code' }))
    await waitFor(() => expect(gets('/api/techniques/film-grain/code?version=1')).toHaveLength(1))
    const code = await within(form).findByLabelText('Code of Film grain, version 1')
    expect(code.textContent).toBe(CODE(1))
    expect(form.textContent).toContain('Runs on this PC, not in a sandbox')
    fireEvent.click(within(form).getByRole('button', { name: 'Hide code' }))
    expect(within(form).queryByLabelText('Code of Film grain, version 1')).toBeNull()
  })

  it('a project pinned to an older version shows that version’s form and code and runs it; Update moves the pin', async () => {
    render(<GeneratePanel />)
    await choose(/Depth relight/)
    const form = await screen.findByRole('region', { name: 'Depth relight' })
    expect(form.textContent).toContain('Update available: version 2. This project uses version 1.')
    expect(form.textContent).toContain('A model it uses has changed since.')
    expect(form.textContent).toContain('Version 1')
    // Version 1's form: Steps, not Light.
    expect(within(form).getByRole('spinbutton', { name: 'Steps' })).toBeTruthy()
    expect(within(form).queryByRole('radiogroup', { name: 'Light' })).toBeNull()
    fireEvent.click(within(form).getByRole('button', { name: 'Show code' }))
    await waitFor(() => expect(gets('/api/techniques/depth-relight/code?version=1')).toHaveLength(1))
    fireEvent.change(within(form).getByRole('combobox', { name: 'Photo' }), { target: { value: 'src1' } })
    fireEvent.change(within(form).getByRole('textbox', { name: 'Prompt' }), { target: { value: 'a street at dusk' } })
    fireEvent.click(within(form).getByRole('button', { name: 'Run' }))
    await waitFor(() => expect(posts('/api/techniques/depth-relight/run')[0]?.body).toEqual({ inputs: { photo: 'src1', prompt: 'a street at dusk', steps: 8 }, actor: HUMAN }))
    fireEvent.click(within(form).getByRole('button', { name: 'Update' }))
    await waitFor(() => expect(posts('/api/techniques/depth-relight/update')[0]?.body).toEqual({ actor: HUMAN }))
    await waitFor(() => expect(useStudio.getState().toast).toBe('This project now uses version 2 of Depth relight. Results made before keep their recipes.'))
  })

  it('what is missing has Install (its size first) or Open in the library; Run waits for the models', async () => {
    const opened = vi.fn()
    window.addEventListener('ovs:show-model-store', opened)
    render(<GeneratePanel />)
    await choose(/Slow zoom/)
    const form = await screen.findByRole('region', { name: 'Slow zoom' })
    const uses = within(form).getByRole('list', { name: 'Uses' })
    expect(uses.textContent).toContain('SDXL')
    expect(uses.textContent).toContain('Not installed')
    expect((within(form).getByRole('button', { name: 'Run' }) as HTMLButtonElement).disabled).toBe(true)
    expect(form.textContent).toContain('Install the models it uses first.')
    // The name is on the row already: the button says the size (its name says which).
    expect(within(uses).getByRole('button', { name: 'Install SDXL (7\u00a0GB)' }).textContent).toBe('Install (7\u00a0GB)')
    fireEvent.click(within(uses).getByRole('button', { name: 'Install SDXL (7\u00a0GB)' }))
    await waitFor(() => expect(posts('/api/models/sdxl/install')).toHaveLength(1))
    await waitFor(() => expect(useStudio.getState().jobs.some((j) => j.id === 'i1')).toBe(true))
    // The add-on: the library, on its name.
    fireEvent.click(within(uses).getByRole('button', { name: 'Find Ink Wash in the library' }))
    await waitFor(() => expect(opened).toHaveBeenCalled())
    expect((opened.mock.calls[0]![0] as CustomEvent).detail).toEqual({ view: 'addons', q: 'Ink Wash' })
    window.removeEventListener('ovs:show-model-store', opened)
  })

  it('only an add-on missing: Run asks to go on without it, then sends withoutMissing', async () => {
    techniques = [{ ...ZOOM, models: ['z-image-turbo'], missing: [ZOOM.missing[1]] }]
    runReplies = [{ status: 409, body: { error: { code: 'TechniqueNeedsModels', message: 'needs', technique: 'slow-zoom', missing: [ZOOM.missing[1]], whyCode: 'techniqueNeedsModels' } } }]
    render(
      <>
        <GeneratePanel />
        <ConfirmDialog />
      </>,
    )
    await choose(/Slow zoom/)
    const form = await screen.findByRole('region', { name: 'Slow zoom' })
    fireEvent.change(within(form).getByRole('textbox', { name: 'Prompt' }), { target: { value: 'a fox' } })
    fireEvent.click(within(form).getByRole('button', { name: 'Run' }))
    const ask = await screen.findByRole('dialog')
    expect(ask.textContent).toContain('Slow zoom uses Ink Wash, which isn’t installed. Run without it?')
    fireEvent.click(within(ask).getByRole('button', { name: 'Run anyway' }))
    await waitFor(() => expect(posts('/api/techniques/slow-zoom/run')).toHaveLength(2))
    expect(posts('/api/techniques/slow-zoom/run')[1]!.body).toEqual({ inputs: { prompt: 'a fox' }, withoutMissing: true, actor: HUMAN })
  })

  it('an install that ends reads the techniques again: Uses, the tile and Run follow', async () => {
    techniques = [{ ...ZOOM, addons: [], missing: [ZOOM.missing[0]] }]
    render(<GeneratePanel />)
    await toTechniques()
    const form = await screen.findByRole('region', { name: 'Slow zoom' })
    fireEvent.change(within(form).getByRole('textbox', { name: 'Prompt' }), { target: { value: 'a fox' } })
    const run = () => within(form).getByRole('button', { name: 'Run' }) as HTMLButtonElement
    expect(run().disabled).toBe(true)
    await waitFor(() => expect(gets('/api/techniques').length).toBeGreaterThan(0))
    const before = gets('/api/techniques').length
    techniques = [{ ...ZOOM, addons: [], missing: [] }]
    act(() => useStudio.setState({ jobs: [{ id: 'i1', kind: 'install-model', label: 'Install SDXL (7 GB)', state: 'done', progress: 1, etaSec: null, error: null, result: null, log: [] }] }))
    await waitFor(() => expect(run().disabled).toBe(false))
    expect(gets('/api/techniques').length).toBeGreaterThan(before)
    expect(within(form).getByRole('list', { name: 'Uses' }).textContent).not.toContain('Not installed')
    expect(within(screen.getByRole('radiogroup', { name: 'Technique' })).getByRole('radio', { name: /Slow zoom/ }).closest('label')!.textContent).toContain('Version 1')
  })

  it('a pinned version no longer kept says the newest runs next', async () => {
    techniques = [{ ...GRAIN, version: 3, versions: [2, 3], pin: { version: 1, models: {} }, updateAvailable: true }]
    render(<GeneratePanel />)
    await toTechniques()
    const form = await screen.findByRole('region', { name: 'Film grain' })
    expect(form.textContent).toContain('Version 1 is gone: the next run uses version 3.')
    expect(form.textContent).not.toContain('This project uses version 1')
  })

  it('the run toast names the models that ran on another version', async () => {
    runReplies = [{ status: 200, body: { ...jobOf('p7'), technique: { id: 'film-grain', version: 1, notExact: { 'z-image-turbo': { transformer: 'fp8' } } } } }]
    render(<GeneratePanel />)
    await choose(/Film grain/)
    const form = await screen.findByRole('region', { name: 'Film grain' })
    fireEvent.change(within(form).getByRole('combobox', { name: 'Picture' }), { target: { value: 'src1' } })
    fireEvent.click(within(form).getByRole('button', { name: 'Run' }))
    await waitFor(() => expect(useStudio.getState().jobs.some((j) => j.id === 'p7')).toBe(true))
    act(() => useStudio.setState((s) => ({ jobs: s.jobs.map((j) => (j.id === 'p7' ? { ...j, state: 'done' } : j)) })))
    await waitFor(() => expect(useStudio.getState().toast).toBe('Made with Film grain (version 1) — in Media. Not exact: Z-Image Turbo transformer fp8 isn’t installed, so another version ran.'))
  })

  it('the job line belongs to the technique that ran', async () => {
    render(<GeneratePanel />)
    await choose(/Film grain/)
    let form = await screen.findByRole('region', { name: 'Film grain' })
    fireEvent.change(within(form).getByRole('combobox', { name: 'Picture' }), { target: { value: 'src1' } })
    fireEvent.click(within(form).getByRole('button', { name: 'Run' }))
    await waitFor(() => expect(form.querySelector('.gen-job')).not.toBeNull())
    fireEvent.click(within(screen.getByRole('radiogroup', { name: 'Technique' })).getByRole('radio', { name: /Slow zoom/ }))
    form = await screen.findByRole('region', { name: 'Slow zoom' })
    expect(form.querySelector('.gen-job')).toBeNull()
  })

  it('a refusal is said in words', async () => {
    runReplies = [{ status: 400, body: { error: { code: 'MissingInput', message: 'missing (picture).', technique: 'film-grain', input: 'picture', whyCode: 'missingInput' } } }]
    render(<GeneratePanel />)
    await choose(/Film grain/)
    const form = await screen.findByRole('region', { name: 'Film grain' })
    fireEvent.change(within(form).getByRole('combobox', { name: 'Picture' }), { target: { value: 'src1' } })
    fireEvent.click(within(form).getByRole('button', { name: 'Run' }))
    await waitFor(() => expect(useStudio.getState().toast).toBe('Fill in Picture.'))
  })

  it('reads the techniques again on the core’s event and when the window comes back', async () => {
    render(<GeneratePanel />)
    await toTechniques()
    await waitFor(() => expect(gets('/api/techniques').length).toBeGreaterThan(0))
    const before = gets('/api/techniques').length
    techniques = [GRAIN, { ...GRAIN, id: 'ink', name: 'Ink' }]
    act(() => useStudio.getState().handleEvent({ type: 'techniques' }))
    await waitFor(() => expect(within(screen.getByRole('radiogroup', { name: 'Technique' })).getByRole('radio', { name: /Ink/ })).toBeTruthy())
    expect(gets('/api/techniques').length).toBe(before + 1)
    act(() => {
      window.dispatchEvent(new Event('focus'))
    })
    await waitFor(() => expect(gets('/api/techniques').length).toBe(before + 2))
  })
})

describe('a pipeline result’s recipe card', () => {
  it('shows the steps, the technique and version, the code collapsed; Make again posts the asset', async () => {
    render(<MediaPanel />)
    act(() => useStudio.setState({ tab: 'media', recipeView: 'pipe1' }))
    const card = await screen.findByRole('region', { name: 'Recipe' })
    await waitFor(() => expect(card.textContent).toContain('Film grain · version 1'))
    const steps = within(card).getByRole('list', { name: 'Steps' })
    expect(within(steps).getAllByRole('listitem').map((li) => li.textContent)).toEqual([expect.stringContaining('Depth Anything V2 Small'), expect.stringContaining('Z-Image Turbo')])
    expect(steps.textContent).toContain('transformer')
    expect(steps.textContent).toContain('bf16')
    // An asset input by its name.
    expect(card.textContent).toContain('street.png')
    const code = card.querySelector('details.recipe-code') as HTMLDetailsElement
    expect(code.open).toBe(false)
    expect(code.querySelector('summary')!.textContent).toBe('Code')
    expect(code.querySelector('pre')!.textContent).toBe(CODE(1))
    expect(code.textContent).toContain('not in a sandbox')
    // A pipeline's result is saved as a technique, not a look.
    expect(within(card).queryByRole('button', { name: 'Save look' })).toBeNull()
    expect(within(card).getByRole('button', { name: 'Save technique' })).toBeTruthy()
    fireEvent.click(within(card).getByRole('button', { name: 'Make again' }))
    await waitFor(() => expect(posts('/api/recipes/again')[0]?.body).toEqual({ asset: 'pipe1', mode: 'exact', actor: HUMAN }))
  })

  it('Change… on a technique result opens the technique with the card’s inputs; a one-off pipeline has no Change', async () => {
    render(<MediaPanel />)
    fireEvent.contextMenu(screen.getAllByTestId('media-item').find((li) => li.textContent?.includes('quick.png'))!, { clientX: 40, clientY: 50 })
    // The library's own four stand first (media-library.test.tsx).
    let labels = within(screen.getByRole('menu'))
      .getAllByRole('menuitem')
      .map((i) => i.querySelector('.menu-label')!.textContent)
    expect(labels.slice(4)).toEqual(['Make again', 'More like this', 'Show recipe', 'Save as technique…'])
    fireEvent.keyDown(screen.getByRole('menu'), { key: 'Escape' })
    fireEvent.contextMenu(screen.getAllByTestId('media-item').find((li) => li.textContent?.includes('grain.png'))!, { clientX: 40, clientY: 50 })
    labels = within(screen.getByRole('menu'))
      .getAllByRole('menuitem')
      .map((i) => i.querySelector('.menu-label')!.textContent)
    expect(labels.slice(4)).toEqual(['Make again', 'More like this', 'Change the inputs…', 'Show recipe', 'Save as technique…'])
    fireEvent.click(within(screen.getByRole('menu')).getByRole('menuitem', { name: /Change the inputs/ }))
    await waitFor(() => expect(useStudio.getState().tab).toBe('generate'))
    expect(useStudio.getState().techniqueForm).toEqual(expect.objectContaining({ on: true, chosen: 'film-grain', values: { 'film-grain': { picture: 'src1', amount: 3 } } }))
  })
})

describe('how long a result’s toast stays', () => {
  const ranDone = async (assets: string[]) => {
    render(<GeneratePanel />)
    await choose(/Film grain/)
    const form = await screen.findByRole('region', { name: 'Film grain' })
    fireEvent.change(within(form).getByRole('combobox', { name: 'Picture' }), { target: { value: 'src1' } })
    fireEvent.click(within(form).getByRole('button', { name: 'Run' }))
    await waitFor(() => expect(useStudio.getState().jobs.some((j) => j.id === 'p1')).toBe(true))
    act(() => useStudio.setState((s) => ({ jobs: s.jobs.map((j) => (j.id === 'p1' ? { ...j, state: 'done', result: { assets } } : j)) })))
    await waitFor(() => expect(useStudio.getState().toast).toMatch(/^Made with Film grain/))
  }

  it('a run’s toast goes when the next job starts, as the Generate line does', async () => {
    await ranDone(['pipe1'])
    // Tabs and time leave it.
    act(() => useStudio.setState({ tab: 'media' }))
    expect(useStudio.getState().toast).toMatch(/^Made with Film grain/)
    act(() => useStudio.setState((s) => ({ jobs: [...s.jobs, { ...jobOf('g9'), kind: 'generate' }] })))
    expect(useStudio.getState().toast).toBeNull()
  })

  it('a run’s toast goes when the form changes', async () => {
    await ranDone(['pipe1'])
    fireEvent.change(within(screen.getByRole('region', { name: 'Film grain' })).getByRole('spinbutton', { name: 'Amount' }), { target: { value: '5' } })
    expect(useStudio.getState().toast).toBeNull()
  })

  it('an undo that takes the result away closes its toast', async () => {
    await ranDone(['pipe1'])
    // Another edit leaves it.
    act(() => useStudio.setState((s) => ({ project: { ...s.project!, fps: s.project!.fps } })))
    expect(useStudio.getState().toast).toMatch(/^Made with Film grain/)
    act(() =>
      useStudio.setState((s) => {
        const { pipe1: _gone, ...assets } = s.project!.assets
        return { project: { ...s.project!, assets } }
      }),
    )
    expect(useStudio.getState().toast).toBeNull()
  })

  it('an undo of Update closes its toast', async () => {
    render(<GeneratePanel />)
    await choose(/Depth relight/)
    const form = await screen.findByRole('region', { name: 'Depth relight' })
    fireEvent.click(within(form).getByRole('button', { name: 'Update' }))
    await waitFor(() => expect(useStudio.getState().toast).toMatch(/^This project now uses version 2/))
    act(() => useStudio.setState((s) => ({ project: { ...s.project!, techniquePins: { ...s.project!.techniquePins, 'depth-relight': { version: 2, models: {} } } } as never })))
    expect(useStudio.getState().toast).toMatch(/^This project now uses version 2/)
    act(() => useStudio.setState((s) => ({ project: { ...s.project!, techniquePins: { ...s.project!.techniquePins, 'depth-relight': RELIGHT.pin } } as never })))
    expect(useStudio.getState().toast).toBeNull()
  })

  it('a Make again toast goes when its results are undone', async () => {
    render(<MediaPanel />)
    act(() => useStudio.setState({ tab: 'media', recipeView: 'pipe1' }))
    fireEvent.click(within(await screen.findByRole('region', { name: 'Recipe' })).getByRole('button', { name: 'Make again' }))
    await waitFor(() => expect(useStudio.getState().jobs.some((j) => j.id === 'again1')).toBe(true))
    act(() => useStudio.setState((s) => ({ jobs: s.jobs.map((j) => (j.id === 'again1' ? { ...j, state: 'done', result: { assets: ['pipe2'] } } : j)) })))
    await waitFor(() => expect(useStudio.getState().toast).toMatch(/^Made again/))
    act(() =>
      useStudio.setState((s) => {
        const { pipe2: _gone, ...assets } = s.project!.assets
        return { project: { ...s.project!, assets } }
      }),
    )
    expect(useStudio.getState().toast).toBeNull()
  })
})

describe('a technique result made again', () => {
  it('says when the card’s technique version is gone, so the card’s own code ran', async () => {
    againReply = { status: 200, body: { jobs: [jobOf('a1')], technique: { id: 'film-grain', version: 1, note: 'versionGone' } } }
    render(<MediaPanel />)
    act(() => useStudio.setState({ tab: 'media', recipeView: 'pipe1' }))
    const card = await screen.findByRole('region', { name: 'Recipe' })
    fireEvent.click(within(card).getByRole('button', { name: 'Make again' }))
    await waitFor(() => expect(useStudio.getState().jobs.some((j) => j.id === 'a1')).toBe(true))
    act(() => useStudio.setState((s) => ({ jobs: s.jobs.map((j) => (j.id === 'a1' ? { ...j, state: 'done', result: { assets: [] } } : j)) })))
    await waitFor(() => expect(useStudio.getState().toast).toBe('Made again — in Media. That version of the technique is no longer kept, so the code on its recipe ran.'))
  })

  it('versions missing in several models are listed by model', async () => {
    againReply = {
      status: 409,
      body: { error: { code: 'VariantMissing', message: 'x', model: 'z-image-turbo', modelName: 'Z-Image Turbo', part: 'transformer', variant: 'bf16', whyCode: 'variantMissing', missing: [{ model: 'z-image-turbo', part: 'transformer', variant: 'bf16' }, { model: 'depth-anything-v2-small', part: 'model', variant: 'fp16' }] } },
    }
    render(
      <>
        <MediaPanel />
        <MakeAgainDialog />
      </>,
    )
    act(() => useStudio.setState({ tab: 'media', recipeView: 'pipe1' }))
    const card = await screen.findByRole('region', { name: 'Recipe' })
    fireEvent.click(within(card).getByRole('button', { name: 'Make again' }))
    const ask = await screen.findByRole('dialog')
    expect(ask.textContent).toContain('Film grain was made with versions that aren’t installed: Z-Image Turbo transformer bf16, Depth Anything V2 Small model fp16.')
  })

  it('the card says what the run noted: the version gone, add-ons left out, a step not exact', async () => {
    const s = useStudio.getState()
    const card = { ...PIPE_CARD, technique: { id: 'film-grain', version: 1, note: 'versionGone', without: ['lora-ink'] }, pipeline: { ...PIPE_CARD.pipeline, steps: [{ ...PIPE_CARD.pipeline.steps[1], notExact: { transformer: 'fp16' } }] } }
    useStudio.setState({ project: { ...s.project!, assets: { ...s.project!.assets, pipe3: picture('pipe3', 'generated/p3/x.png', { recipe: card, made: MADE }) } } as never })
    render(<MediaPanel />)
    act(() => useStudio.setState({ tab: 'media', recipeView: 'pipe3' }))
    const view = await screen.findByRole('region', { name: 'Recipe' })
    expect(view.textContent).toContain('This version of the technique is no longer kept, so the code on this recipe ran.')
    expect(view.textContent).toContain('Made without the technique’s lora-ink (not installed).')
    expect(within(view).getByRole('list', { name: 'Steps' }).textContent).toContain('not exact: transformer fp16 wasn’t installed')
    expect(view.querySelector('details.recipe-code pre')!.getAttribute('aria-label')).toBe('Code of Film grain')
  })
})

describe('Save as technique…', () => {
  it('from the context menu: a name, then the card is saved; a taken name asks to save its next version', async () => {
    saveReplies = [{ status: 409, body: { error: { code: 'TechniqueExists', message: 'taken', technique: 'film-grain', name: 'Film grain', version: 1, whyCode: 'techniqueExists' } } }]
    render(
      <>
        <MediaPanel />
        <SaveTechniqueDialog />
      </>,
    )
    fireEvent.contextMenu(screen.getAllByTestId('media-item').find((li) => li.textContent?.includes('quick.png'))!, { clientX: 40, clientY: 50 })
    fireEvent.click(within(screen.getByRole('menu')).getByRole('menuitem', { name: /Save as technique/ }))
    const dialog = await screen.findByRole('dialog', { name: 'Save as technique' })
    const save = within(dialog).getByRole('button', { name: 'Save technique' }) as HTMLButtonElement
    expect(save.disabled).toBe(true)
    fireEvent.change(within(dialog).getByRole('textbox', { name: 'Name' }), { target: { value: 'Film grain' } })
    fireEvent.change(within(dialog).getByRole('textbox', { name: 'Description (optional)' }), { target: { value: 'Grain on a still.' } })
    fireEvent.click(save)
    await waitFor(() => expect(posts('/api/techniques')[0]?.body).toEqual({ from: { asset: 'pipe2' }, name: 'Film grain', description: 'Grain on a still.', actor: HUMAN }))
    expect(await within(dialog).findByText('There is already a technique named Film grain. Save this as its version 2? Version 1 is kept.')).toBeTruthy()
    fireEvent.click(within(dialog).getByRole('button', { name: 'Save version 2' }))
    await waitFor(() => expect(posts('/api/techniques')[1]?.body).toEqual({ from: { asset: 'pipe2' }, name: 'Film grain', description: 'Grain on a still.', overwrite: true, actor: HUMAN }))
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
    expect(useStudio.getState().toast).toBe('Saved the technique Film grain. Run it from Generate › Technique.')
  })

  it('a new version starts from the technique’s description, which can be changed or cleared', async () => {
    const taken = { status: 409, body: { error: { code: 'TechniqueExists', message: 'taken', technique: 'film-grain', name: 'Film grain', version: 1, description: 'Adds film grain to a picture.', whyCode: 'techniqueExists' } } }
    render(<SaveTechniqueDialog />)
    for (const [typed, sent] of [
      [null, 'Adds film grain to a picture.'],
      ['', ''],
    ] as const) {
      saveReplies = [taken]
      act(() => useStudio.setState({ saveTechnique: { asset: 'pipe2' } }))
      const dialog = await screen.findByRole('dialog', { name: 'Save as technique' })
      fireEvent.change(within(dialog).getByRole('textbox', { name: 'Name' }), { target: { value: 'film grain' } })
      fireEvent.click(within(dialog).getByRole('button', { name: 'Save technique' }))
      await within(dialog).findByText(/Save this as its version 2\?/)
      const kept = within(dialog).getByRole('textbox', { name: 'Description (optional)' }) as HTMLTextAreaElement
      expect(kept.value).toBe('Adds film grain to a picture.')
      if (typed !== null) fireEvent.change(kept, { target: { value: typed } })
      saveReplies = [{ status: 500, body: { error: { code: 'Io', message: 'No space left on device (os error 112)' } } }]
      fireEvent.click(within(dialog).getByRole('button', { name: 'Save version 2' }))
      expect((await within(dialog).findByRole('alert')).textContent).toContain('The disk is full')
      const n = posts('/api/techniques').length
      fireEvent.click(within(dialog).getByRole('button', { name: 'Save version 2' }))
      await waitFor(() => expect(posts('/api/techniques')[n]?.body).toEqual({ from: { asset: 'pipe2' }, name: 'film grain', description: sent, overwrite: true, actor: HUMAN }))
      await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
    }
  })

  it('a refusal stays in the dialog, in words', async () => {
    saveReplies = [{ status: 409, body: { error: { code: 'CardInvalid', message: 'bad', asset: 'pipe2', whyCode: 'cardInvalid' } } }]
    render(<SaveTechniqueDialog />)
    act(() => useStudio.setState({ saveTechnique: { asset: 'pipe2' } }))
    const dialog = await screen.findByRole('dialog', { name: 'Save as technique' })
    fireEvent.change(within(dialog).getByRole('textbox', { name: 'Name' }), { target: { value: 'X' } })
    fireEvent.click(within(dialog).getByRole('button', { name: 'Save technique' }))
    expect(await within(dialog).findByText('This result’s code doesn’t match its recipe, so it can’t be used.')).toBeTruthy()
  })
})

describe('Settings › Models › Techniques', () => {
  const open = async () => {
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
    const list = await within(dialog).findByRole('list', { name: 'Techniques' })
    await waitFor(() => expect(within(list).getAllByRole('listitem', { name: /./ })).toHaveLength(3))
    return list
  }
  const row = (list: HTMLElement, name: string) => within(list).getByRole('listitem', { name })

  it('lists each technique with its version, models and versions kept; the code of each version', async () => {
    const list = await open()
    const relight = row(list, 'Depth relight')
    await waitFor(() => expect(relight.textContent).toContain('Version 2 · Z-Image Turbo, Depth Anything V2 Small'))
    expect(relight.textContent).toContain('Versions kept: 1, 2')
    // No picture: the name in the box.
    expect(row(list, 'Film grain').querySelector('.look-row-thumb')!.textContent).toBe('Film grain')
    fireEvent.click(within(relight).getByRole('button', { name: 'Code of Depth relight' }))
    await waitFor(() => expect(gets('/api/techniques/depth-relight/code?version=2')).toHaveLength(1))
    expect((await within(relight).findByLabelText('Code of Depth relight, version 2')).textContent).toBe(CODE(2))
    expect(relight.textContent).toContain('not in a sandbox')
    fireEvent.click(within(within(relight).getByRole('radiogroup', { name: 'Version' })).getByRole('radio', { name: '1' }))
    await waitFor(() => expect(gets('/api/techniques/depth-relight/code?version=1')).toHaveLength(1))
    expect((await within(relight).findByLabelText('Code of Depth relight, version 1')).textContent).toBe(CODE(1))
  })

  it('Rename edits the name in place; Delete asks first', async () => {
    renameReplies = [{ status: 409, body: { error: { code: 'TechniqueExists', message: 'taken', technique: 'slow-zoom', name: 'Slow zoom', version: 1, whyCode: 'techniqueExists' } } }]
    const list = await open()
    const grain = () => row(list, 'Film grain')
    fireEvent.click(within(grain()).getByRole('button', { name: 'Rename Film grain' }))
    const box = within(grain()).getByRole('textbox', { name: 'Name' }) as HTMLInputElement
    expect(document.activeElement).toBe(box)
    fireEvent.change(box, { target: { value: 'Slow zoom' } })
    fireEvent.keyDown(box, { key: 'Enter' })
    await waitFor(() => expect(posts('/api/techniques/film-grain/rename')[0]?.body).toEqual({ name: 'Slow zoom', actor: HUMAN }))
    expect(await within(grain()).findByText('There is already a technique named Slow zoom.')).toBeTruthy()
    fireEvent.change(box, { target: { value: '필름 그레인' } })
    fireEvent.click(within(grain()).getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(posts('/api/techniques/film-grain/rename')[1]?.body).toEqual({ name: '필름 그레인', actor: HUMAN }))
    await waitFor(() => expect(within(grain()).queryByRole('textbox')).toBeNull())
    fireEvent.click(within(grain()).getByRole('button', { name: 'Delete Film grain' }))
    const ask = await screen.findByRole('dialog', { name: /Delete the technique Film grain/ })
    expect(calls.some((c) => c.method === 'DELETE')).toBe(false)
    fireEvent.click(within(ask).getByRole('button', { name: 'Delete' }))
    await waitFor(() => expect(calls.find((c) => c.method === 'DELETE')).toEqual({ method: 'DELETE', url: '/api/techniques/film-grain', body: { actor: HUMAN } }))
  })
})

describe('words', () => {
  it('in Korean', async () => {
    useStudio.setState({ lang: 'ko' })
    render(<GeneratePanel />)
    fireEvent.click(within(await screen.findByRole('radiogroup', { name: '만들 방법' })).getByRole('radio', { name: '기법' }))
    const tiles = await screen.findByRole('radiogroup', { name: '기법' })
    fireEvent.click(within(tiles).getByRole('radio', { name: /Depth relight/ }))
    const form = await screen.findByRole('region', { name: 'Depth relight' })
    expect(within(form).getByRole('button', { name: '실행' })).toBeTruthy()
    expect(within(form).getByRole('button', { name: '코드 보기' })).toBeTruthy()
    expect(within(form).getByRole('button', { name: '업데이트' })).toBeTruthy()
    expect(form.textContent).toContain('업데이트가 있어요: 버전 2. 이 프로젝트는 버전 1을(를) 써요.')
    // The labels OVS made from a card's keys read in Korean; the why-line too.
    expect(within(form).getByRole('combobox', { name: '사진' })).toBeTruthy()
    expect(within(form).getByRole('textbox', { name: '프롬프트' })).toBeTruthy()
    expect(within(form).getByRole('spinbutton', { name: '단계' })).toBeTruthy()
    expect(form.textContent).toContain('사진 칸이 비어 있어요.')
  })

  it('labels an agent or a person wrote stay as written, in any language', async () => {
    techniques = [
      {
        ...GRAIN,
        inputs: [
          { id: 'photo', type: 'asset', label: 'Street photo', required: true, accepts: ['image'] },
          { id: 'prompt', type: 'text', label: 'Scene', required: false },
          { id: 'mood', type: 'text', label: 'Mood', required: false },
        ],
      },
    ]
    useStudio.setState({ lang: 'ko' })
    render(<GeneratePanel />)
    fireEvent.click(within(await screen.findByRole('radiogroup', { name: '만들 방법' })).getByRole('radio', { name: '기법' }))
    fireEvent.click(within(await screen.findByRole('radiogroup', { name: '기법' })).getByRole('radio', { name: /Film grain/ }))
    const form = await screen.findByRole('region', { name: 'Film grain' })
    expect(within(form).getByRole('combobox', { name: 'Street photo' })).toBeTruthy()
    expect(within(form).getByRole('textbox', { name: 'Scene' })).toBeTruthy()
    // A key with no word of OVS's own keeps the label made from it.
    expect(within(form).getByRole('textbox', { name: 'Mood' })).toBeTruthy()
  })

  it('history and jobs lines for techniques and pipelines, in both languages', () => {
    expect(describeEdit('Update technique Film grain', en)).toBe('Update technique: Film grain')
    expect(describeEdit('Update technique Film grain', ko)).toBe('기법 업데이트: Film grain')
    const j = (label: string, subject: string): Job => ({ ...jobOf('j'), label, subject })
    expect(jobLine(j('Pipeline: Quick test', 'Quick test'), en)).toBe('Pipeline: Quick test')
    expect(jobLine(j('Pipeline: Quick test', 'Quick test'), ko)).toBe('파이프라인: Quick test')
    expect(jobLine(j('Technique: Film grain', 'Film grain'), en)).toBe('Technique: Film grain')
    expect(jobLine(j('Technique: Film grain', 'Film grain'), ko)).toBe('기법: Film grain')
  })
})
