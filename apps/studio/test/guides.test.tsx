// Guides in the Generate tab (plan 2d, Task 5; Decisions 6, 9, 11): a guide is a picture that steers the generation —
// a pose, depth, edges, soft edges or normal map for a ControlNet, or a reference picture for an IP-Adapter. Each
// guide finds the installed add-on that serves it (or says which verified one to install), makes its map from the
// frame at the playhead, a picture in Media or a file, and goes to the core as an add-on use whose image is the map.
import { Profiler } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { GeneratePanel } from '../src/panels/GeneratePanel'
import { SHOW_MODEL_STORE } from '../src/panels/ModelStore'
import { useNeeds } from '../src/needs/state'
import { useStudio, type Job } from '../src/store'
import { buildFixture } from './fixtures'

const SDXL_BASE = 'stabilityai/stable-diffusion-xl-base-1.0'
const model = (o: Record<string, unknown>) => ({
  kind: 'image', capabilities: ['text-to-image'], summary: '', license: 'Apache-2.0', commercial: true, reviewed: true,
  vramGb: 8, diskGb: 7, platforms: {}, python: { packages: [], torch: true }, files: [], output: 'image', installed: true, fit: 'fits',
  ...o,
})
const sdxl = (support: Record<string, unknown> = {}) =>
  model({
    id: 'sdxl', name: 'SDXL', family: 'sdxl', license: 'openrail++',
    addons: { base: [SDXL_BASE], lora: true, controlnet: true, ipadapter: true, ...support },
    inputs: [{ id: 'prompt', type: 'text', label: 'Prompt', required: true }],
  })
// The detectors are models too (recipes), but they make no media: the Generate tab leaves them out.
const VITPOSE = model({ id: 'vitpose', name: 'ViTPose (base)', kind: 'pose', output: 'pose', diskGb: 0.52, installed: false, inputs: [] })
const DWPOSE = model({ id: 'dwpose', name: 'DWPose', kind: 'pose', output: 'pose', diskGb: 0.35, installed: true, commercial: false, inputs: [] })
const DEPTH = model({ id: 'depth-anything-v2-small', name: 'Depth Anything V2 (small)', kind: 'depth', output: 'depth', diskGb: 0.1, installed: true, inputs: [] })

const addon = (o: Record<string, unknown>) => ({
  id: 'x', name: 'X', kind: 'lora', base: [SDXL_BASE], licence: 'apache-2.0', label: { use: 'commercial', credit: false }, installed: true, verified: true, trigger: [], ...o,
})
const LORA = addon({ id: 'pixel', name: 'pixel-art-xl' })
const UNION = addon({ id: 'union', name: 'ControlNet Union SDXL', kind: 'controlnet', class: 'ControlNetUnionModel', modes: ['openpose', 'depth', 'scribble', 'canny', 'normal'] })
const IPA = addon({ id: 'ipa', name: 'IP-Adapter SDXL', kind: 'ipadapter', label: { use: 'nonCommercial', credit: false } })

// The core's answer to GET /api/controls/guides?model=sdxl (which add-on serves each kind: Decision 6 lives there).
const served = (addon: string, name: string, mode?: string, kind = 'controlnet', label = { use: 'commercial', credit: false }) => ({ addon, name, kind, label, ...(mode ? { mode } : {}) })
const ALL_SERVED = () => ({
  pose: served('union', 'ControlNet Union SDXL', 'openpose'),
  depth: served('union', 'ControlNet Union SDXL', 'depth'),
  edges: served('canny', 'controlnet-canny-sdxl-1.0'),
  softedge: served('union', 'ControlNet Union SDXL', 'scribble'),
  normal: served('union', 'ControlNet Union SDXL', 'normal'),
  reference: served('ipa', 'IP-Adapter SDXL', undefined, 'ipadapter', { use: 'nonCommercial', credit: false }),
  install: {},
})
const NONE_SERVED = () => ({
  pose: null, depth: null, edges: null, softedge: null, normal: null, reference: null,
  install: { depth: { id: 'hf--xinsir--controlnet-union-sdxl-1.0', name: 'ControlNet Union SDXL (xinsir)', repo: 'xinsir/controlnet-union-sdxl-1.0' } },
})

let calls: { method: string; url: string; body: any }[] = []
let addons: unknown[] = []
let guidesAnswer: unknown = ALL_SERVED()
let replies: Record<string, { status: number; body: unknown }> = {}
const posts = (url: string) => calls.filter((c) => c.method === 'POST' && c.url === url).map((c) => c.body)

beforeEach(() => {
  calls = []
  replies = {}
  addons = [LORA, UNION, IPA]
  guidesAnswer = ALL_SERVED()
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    const method = init?.method ?? 'GET'
    calls.push({ method, url: u, body: init?.body ? JSON.parse(init.body) : undefined })
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (replies[u]) return new Response(JSON.stringify(replies[u].body), { status: replies[u].status })
    if (u === '/api/session') return ok({ mediaToken: 'mt' })
    if (u === '/api/models') return ok({ gpu: { vendor: 'nvidia', name: 'RTX', vramGb: 24 }, models: [sdxl(), VITPOSE, DWPOSE, DEPTH] })
    if (u === '/api/addons') return ok(addons)
    if (u === '/api/controls/guides?model=sdxl') return ok(guidesAnswer)
    if (u === '/api/controls/make') return ok({ id: 'cj1', kind: 'control-make', label: 'Control map: Pose', state: 'queued', progress: 0, log: [] })
    if (u === '/api/import') return ok({ assets: [{ id: 'imp1', path: 'C:/My Pictures/사진.png', kind: 'image' }] })
    if (u === '/api/controls/reference') return ok({ id: 'rj1', kind: 'control-reference', label: 'Reference', state: 'queued', progress: 0, log: [] })
    if (method === 'POST') return ok({ id: 'j1', kind: 'generate', state: 'queued', progress: 0, label: '', log: [] })
    return ok({})
  })
  const fx = buildFixture()
  const img = { ...fx.project.assets.a!, id: 'img1', kind: 'image', path: 'media/dancer.png', width: 1000, height: 500, durationFrames: 0 }
  useStudio.setState({
    project: { ...fx.project, assets: { ...fx.project.assets, img1: img } } as never,
    sequences: fx.sequences,
    currentSequence: fx.seqId,
    playhead: 60,
    jobs: [],
    lang: 'en',
    guides: {},
    generateForm: { chosen: null, values: {}, picked: {} },
    controlEdit: null,
    toast: null,
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  delete (globalThis as any).ovsDesktop
})

const open = async () => {
  render(<GeneratePanel />)
  await screen.findByRole('textbox', { name: 'Prompt' })
  await waitFor(() => expect(addGuide()).toBeTruthy())
}
const addGuide = () => screen.getByRole('combobox', { name: 'Add a guide' }) as HTMLSelectElement
const add = (kind: string) => fireEvent.change(addGuide(), { target: { value: kind } })
const guide = (name: string) => within(screen.getByRole('group', { name }))
const generateBtn = () => screen.getByRole('button', { name: 'Generate' }) as HTMLButtonElement
const typePrompt = () => fireEvent.change(screen.getByRole('textbox', { name: 'Prompt' }), { target: { value: 'a dancer' } })
const pickMedia = (name: string, asset: string) => {
  fireEvent.click(guide(name).getByRole('radio', { name: 'Media' }))
  fireEvent.change(guide(name).getByRole('combobox', { name: 'Picture' }), { target: { value: asset } })
}
/** The map job ends: the map is in the project and the job says so. */
function mapMade(id = 'map1', kind = 'pose', label = { use: 'commercial', credit: false }, detector: string | null = 'vitpose', people: unknown[] = [{ body: [[0.5, 0.2]] }]) {
  const s = useStudio.getState()
  const map = { ...s.project!.assets.img1!, id, path: `generated/cj1/control.png`, role: 'control', of: 'img1', meta: { control: { kind, detector, label, licence: 'Apache-2.0', settings: {}, ...(kind === 'pose' ? { pose: { width: 64, height: 36, people } } : {}) } } }
  const job: Job = { id: 'cj1', kind: 'control-make', label: 'Control map', state: 'done', progress: 1, etaSec: null, error: null, result: { asset: id, kind, path: map.path }, log: [] }
  act(() => {
    useStudio.setState({ project: { ...s.project!, assets: { ...s.project!.assets, [id]: map } } as never, jobs: [...s.jobs.filter((j) => j.id !== 'cj1'), job] })
  })
}

/** A control map already in the project (one the agent made, or made for another model). */
function controlMap(id: string, kind: string) {
  const s = useStudio.getState()
  const map = { ...s.project!.assets.img1!, id, path: `generated/${id}/control.png`, role: 'control', of: 'img1', meta: { control: { kind, detector: null, label: { use: 'commercial', credit: false }, licence: 'OVS', settings: {} } } }
  act(() => {
    useStudio.setState({ project: { ...s.project!, assets: { ...s.project!.assets, [id]: map } } as never })
  })
}
/** The words next to Generate saying why it cannot go (null: none). */
const why = () => document.querySelector('.gen-foot .gen-why')?.textContent ?? null

describe('Guides in the Generate tab', () => {
  it('offers the kinds the model takes: ControlNet kinds and a reference picture for an IP-Adapter', async () => {
    await open()
    const kinds = Array.from(addGuide().options).map((o) => o.textContent)
    expect(kinds).toEqual(['Add…', 'Pose', 'Depth', 'Edges', 'Soft edges', 'Normal map', 'Reference picture'])
    cleanup()
    vi.stubGlobal('fetch', async (url: string) => {
      const u = String(url)
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
      if (u === '/api/models') return ok({ gpu: { vendor: 'nvidia', name: 'RTX', vramGb: 24 }, models: [sdxl({ controlnet: false })] })
      if (u === '/api/addons') return ok(addons)
      return ok({})
    })
    await open()
    expect(Array.from(addGuide().options).map((o) => o.textContent)).toEqual(['Add…', 'Reference picture'])
  })

  it('a model that takes no ControlNet nor IP-Adapter has no Guides', async () => {
    vi.stubGlobal('fetch', async (url: string) => {
      const u = String(url)
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
      if (u === '/api/models') return ok({ gpu: { vendor: 'nvidia', name: 'RTX', vramGb: 24 }, models: [sdxl({ controlnet: false, ipadapter: false })] })
      if (u === '/api/addons') return ok(addons)
      return ok({})
    })
    render(<GeneratePanel />)
    await screen.findByRole('textbox', { name: 'Prompt' })
    await screen.findByText('Add-ons')
    expect(screen.queryByText('Guides')).toBeNull()
  })

  it('leaves the detectors out of the model list', async () => {
    await open()
    const names = screen.getAllByRole('radio').map((r) => r.closest('label')!.textContent)
    expect(names.some((n) => /SDXL/.test(n!))).toBe(true)
    for (const n of ['ViTPose', 'DWPose', 'Depth Anything']) expect(names.some((x) => x!.includes(n))).toBe(false)
  })

  it('the Add-ons block keeps LoRAs only: ControlNets and IP-Adapters are guides', async () => {
    await open()
    const menu = screen.getByRole('combobox', { name: 'Add an add-on' }) as HTMLSelectElement
    const names = Array.from(menu.options).map((o) => o.value)
    expect(names).toEqual(['', 'pixel'])
  })

  it('each kind takes the add-on the core says serves it (Decision 6)', async () => {
    await open()
    add('pose')
    expect(guide('Pose').getByText('ControlNet Union SDXL')).toBeTruthy()
    add('reference')
    expect(guide('Reference picture').getByText('IP-Adapter SDXL')).toBeTruthy()
    fireEvent.click(guide('Pose').getByRole('button', { name: 'Remove Pose' }))
    add('edges')
    expect(guide('Edges').getByText('controlnet-canny-sdxl-1.0')).toBeTruthy()
    expect(calls.some((c) => c.url === '/api/controls/guides?model=sdxl')).toBe(true)
  })

  it('asks the core again when an add-on install ends', async () => {
    guidesAnswer = NONE_SERVED()
    await open()
    add('pose')
    await guide('Pose').findByText(/No installed add-on for pose fits this model/i)
    guidesAnswer = ALL_SERVED()
    act(() => {
      useStudio.setState({ jobs: [{ id: 'i1', kind: 'install-addon', label: 'x', state: 'done', progress: 1, etaSec: null, error: null, result: null, log: [] }] })
    })
    await waitFor(() => expect(guide('Pose').getByText('ControlNet Union SDXL')).toBeTruthy())
  })

  it("a failed read says so with Retry, not that no add-on is installed", async () => {
    replies['/api/controls/guides?model=sdxl'] = { status: 500, body: { error: { code: 'Internal', message: 'boom' } } }
    await open()
    add('pose')
    await screen.findByText(/Could not read the installed add-ons/)
    expect(guide('Pose').queryByText(/No installed add-on/)).toBeNull()
    delete replies['/api/controls/guides?model=sdxl']
    fireEvent.click(within(document.querySelector('.gen-guides') as HTMLElement).getByRole('button', { name: 'Retry' }))
    await waitFor(() => expect(guide('Pose').getByText('ControlNet Union SDXL')).toBeTruthy())
  })

  it('one ControlNet guide and one reference at a time: the menu greys the others', async () => {
    await open()
    add('depth')
    add('reference')
    const opt = (v: string) => Array.from(addGuide().options).find((o) => o.value === v)!
    for (const k of ['pose', 'depth', 'edges', 'softedge', 'normal', 'reference']) expect(opt(k).disabled).toBe(true)
  })

  it('with no add-on for the kind, Install … opens the add-on library on the verified entry', async () => {
    guidesAnswer = NONE_SERVED()
    await open()
    add('depth')
    const g = guide('Depth')
    expect(await g.findByText(/No installed add-on for depth fits this model/i)).toBeTruthy()
    const seen: unknown[] = []
    const on = (e: Event) => seen.push((e as CustomEvent).detail)
    window.addEventListener(SHOW_MODEL_STORE, on)
    fireEvent.click(g.getByRole('button', { name: 'Install ControlNet Union SDXL (xinsir)' }))
    window.removeEventListener(SHOW_MODEL_STORE, on)
    expect(seen).toEqual([{ view: 'addons', family: 'sdxl', kind: 'controlnet', q: 'xinsir/controlnet-union-sdxl-1.0' }])
  })

  it('makes the map from the frame at the playhead: the clip under it, at that time', async () => {
    await open()
    add('pose')
    const g = guide('Pose')
    expect((g.getByRole('radio', { name: 'Frame at playhead' }) as HTMLInputElement).checked).toBe(true)
    fireEvent.click(g.getByRole('button', { name: 'Make map' }))
    await waitFor(() => expect(posts('/api/controls/make')).toHaveLength(1))
    expect(posts('/api/controls/make')[0]).toEqual({
      from: { item: 'clipA', atSec: 2, sequence: useStudio.getState().currentSequence },
      kind: 'pose',
      detector: 'vitpose',
      actor: { kind: 'human', name: 'user' },
    })
  })

  it('makes the map from a picture in Media, or from a file it imports first', async () => {
    await open()
    add('depth')
    pickMedia('Depth', 'img1')
    fireEvent.click(guide('Depth').getByRole('button', { name: 'Make map' }))
    await waitFor(() => expect(posts('/api/controls/make')).toHaveLength(1))
    expect(posts('/api/controls/make')[0]).toMatchObject({ from: { asset: 'img1' }, kind: 'depth' })
    expect(posts('/api/controls/make')[0]).not.toHaveProperty('detector')
    // One map job at a time per guide.
    await waitFor(() => expect((guide('Depth').getByRole('button', { name: 'Make map' }) as HTMLButtonElement).disabled).toBe(true))
    mapMade('map1', 'depth')

    // No system picker (the browser): the path is typed.
    fireEvent.click(guide('Depth').getByRole('radio', { name: 'File' }))
    fireEvent.change(guide('Depth').getByRole('textbox', { name: 'File path' }), { target: { value: 'C:/My Pictures/사진.png' } })
    fireEvent.click(guide('Depth').getByRole('button', { name: 'Import' }))
    await waitFor(() => expect(posts('/api/import')).toEqual([{ paths: ['C:/My Pictures/사진.png'], actor: { kind: 'human', name: 'user' } }]))
    fireEvent.click(guide('Depth').getByRole('button', { name: 'Make map' }))
    await waitFor(() => expect(posts('/api/controls/make')).toHaveLength(2))
    expect(posts('/api/controls/make')[1]).toMatchObject({ from: { asset: 'imp1' } })
  })

  it('takes a file from the system picker in the desktop app', async () => {
    const pick = vi.fn(async () => ['D:/사진 폴더/pose.png'])
    ;(globalThis as any).ovsDesktop = { shell: 'electron', pick }
    await open()
    add('edges')
    fireEvent.click(guide('Edges').getByRole('radio', { name: 'File' }))
    fireEvent.click(guide('Edges').getByRole('button', { name: 'Choose file' }))
    await waitFor(() => expect(posts('/api/import')).toEqual([{ paths: ['D:/사진 폴더/pose.png'], actor: { kind: 'human', name: 'user' } }]))
    expect(pick).toHaveBeenCalledWith({ kind: 'importMedia', lang: 'en' })
  })

  it('a reference picture is the picture itself: from Media at once, from the playhead as a grabbed frame', async () => {
    await open()
    add('reference')
    expect(guide('Reference picture').queryByRole('button', { name: 'Make map' })).toBeNull()
    fireEvent.click(guide('Reference picture').getByRole('button', { name: 'Use frame' }))
    await waitFor(() => expect(posts('/api/controls/reference')).toEqual([{ item: 'clipA', atSec: 2, sequence: useStudio.getState().currentSequence, actor: { kind: 'human', name: 'user' } }]))
    // A job: the grabbed frame is the guide's picture when it ends.
    await waitFor(() => expect(useStudio.getState().jobs.some((j) => j.id === 'rj1')).toBe(true))
    expect(useStudio.getState().guides.sdxl![0]!.map).toBeUndefined()
    act(() => {
      useStudio.setState((s) => ({ jobs: s.jobs.map((j) => (j.id === 'rj1' ? { ...j, state: 'done', result: { asset: 'ref9', grabbed: true, path: 'generated/rj1/reference.png' } } : j)) }))
    })
    await waitFor(() => expect(useStudio.getState().guides.sdxl![0]!.map).toBe('ref9'))
    pickMedia('Reference picture', 'img1')
    expect(useStudio.getState().guides.sdxl![0]!.map).toBe('img1')
  })

  it('pose: ViTPose by default; DWPose says it is non-commercial', async () => {
    await open()
    add('pose')
    const g = guide('Pose')
    expect((g.getByRole('radio', { name: /ViTPose/ }) as HTMLInputElement).checked).toBe(true)
    const dw = g.getByRole('radio', { name: /DWPose/ })
    expect(dw.closest('label')!.textContent).toContain('Non-commercial')
    fireEvent.click(dw)
    fireEvent.click(g.getByRole('button', { name: 'Make map' }))
    await waitFor(() => expect(posts('/api/controls/make')[0]?.detector).toBe('dwpose'))
  })

  it('a detector that is not installed: the card opens for it, and installs nothing', async () => {
    replies['/api/controls/make'] = { status: 409, body: { error: { code: 'ModelNotInstalled', message: 'This needs ViTPose…', item: 'vitpose' } } }
    await open()
    add('pose')
    fireEvent.click(guide('Pose').getByRole('button', { name: 'Make map' }))
    await waitFor(() => expect(useNeeds.getState().need).toEqual({ tool: 'Pose', job: 'pose', model: 'vitpose' }))
    expect(calls.some((c) => /install/.test(c.url))).toBe(false)
  })

  it('a guide row does not draw again on every frame of playback', async () => {
    let commits = 0
    render(
      <Profiler id="gen" onRender={() => (commits += 1)}>
        <GeneratePanel />
      </Profiler>,
    )
    await waitFor(() => expect(addGuide()).toBeTruthy())
    add('pose')
    expect(guide('Pose').getByText('a.mp4 at the playhead')).toBeTruthy()
    const before = commits
    act(() => useStudio.getState().setPlayhead(61))
    act(() => useStudio.getState().setPlayhead(62))
    expect(commits).toBe(before)
    // Another clip under the playhead: the row says so.
    act(() => useStudio.getState().setPlayhead(5000))
    expect(guide('Pose').getByText('No clip under the playhead.')).toBeTruthy()
  })

  it('Make map shows the job, then the map as a thumbnail with Edit when it ends', async () => {
    await open()
    add('pose')
    fireEvent.click(guide('Pose').getByRole('button', { name: 'Make map' }))
    await waitFor(() => expect(useStudio.getState().jobs.some((j) => j.id === 'cj1')).toBe(true))
    expect(guide('Pose').queryByRole('img')).toBeNull()
    mapMade()
    const img = (await waitFor(() => guide('Pose').getByRole('img', { name: 'Pose map' }))) as HTMLImageElement
    expect(img.src).toContain('/media/asset/map1')
    fireEvent.click(guide('Pose').getByRole('button', { name: 'Edit' }))
    expect(useStudio.getState().controlEdit).toMatchObject({ asset: 'map1', model: 'sdxl' })
  })

  it('says when no person was found in the picture: the map is empty', async () => {
    await open()
    add('pose')
    fireEvent.click(guide('Pose').getByRole('button', { name: 'Make map' }))
    await waitFor(() => expect(useStudio.getState().jobs.some((j) => j.id === 'cj1')).toBe(true))
    mapMade('map1', 'pose', undefined, 'vitpose', [])
    await waitFor(() => guide('Pose').getByRole('img', { name: 'Pose map' }))
    expect(guide('Pose').getByText('No one was found. Place the joints yourself.')).toBeTruthy()
    mapMade()
    expect(guide('Pose').queryByText(/No one was found/)).toBeNull()
  })

  it('a guide holds Generate shut until it has its map; then Generate sends it as an add-on use with the map', async () => {
    await open()
    typePrompt()
    add('pose')
    expect(generateBtn().disabled).toBe(true)
    expect(guide('Pose').getByText('Make the map first.')).toBeTruthy()
    fireEvent.click(guide('Pose').getByRole('button', { name: 'Make map' }))
    await waitFor(() => expect(useStudio.getState().jobs.some((j) => j.id === 'cj1')).toBe(true))
    mapMade()
    await waitFor(() => expect(generateBtn().disabled).toBe(false))
    fireEvent.change(guide('Pose').getByRole('spinbutton', { name: 'End' }), { target: { value: '0.6' } })
    add('reference')
    pickMedia('Reference picture', 'img1')
    fireEvent.click(generateBtn())
    await waitFor(() => expect(posts('/api/generate')).toHaveLength(1))
    expect(posts('/api/generate')[0].addons).toEqual([
      { id: 'union', strength: 1.2, image: 'map1', mode: 'openpose', start: 0, end: 0.6 },
      { id: 'ipa', strength: 0.6, image: 'img1' },
    ])
  })

  it('a guide with no add-on holds Generate shut', async () => {
    guidesAnswer = NONE_SERVED()
    await open()
    typePrompt()
    expect(generateBtn().disabled).toBe(false)
    add('depth')
    expect(generateBtn().disabled).toBe(true)
    expect(why()).toBe('Depth: No add-on for it is installed.')
  })

  // The live check (2026-12-10): 0.8 leaves a pose's arms where they were; a pose guide starts stronger.
  it('a pose guide starts at strength 1.2, the others at their add-on kind’s default', async () => {
    await open()
    add('pose')
    add('reference')
    const strength = (name: string) => (guide(name).getByRole('spinbutton', { name: 'Strength (number)' }) as HTMLInputElement).value
    expect(strength('Pose')).toBe('1.2')
    expect(strength('Reference picture')).toBe('0.6')
    fireEvent.click(guide('Pose').getByRole('button', { name: 'Remove Pose' }))
    add('depth')
    expect(strength('Depth')).toBe('0.8')
  })

  // Final review I2: a map already in the project (the agent's, or one made for another model) is a guide's map as it is.
  it('takes a control map from the project as the map: only maps of its kind, no detector run, Edit works on it', async () => {
    controlMap('cm1', 'pose')
    controlMap('cm2', 'depth')
    await open()
    typePrompt()
    add('pose')
    fireEvent.click(guide('Pose').getByRole('radio', { name: 'Control map' }))
    const list = guide('Pose').getByRole('combobox', { name: 'Map' }) as HTMLSelectElement
    expect(Array.from(list.options).map((o) => o.value)).toEqual(['', 'cm1'])
    expect(guide('Pose').queryByRole('button', { name: 'Make map' })).toBeNull()
    // A ready map runs no detector: none to choose.
    expect(guide('Pose').queryByRole('radiogroup', { name: 'Detector' })).toBeNull()
    fireEvent.change(list, { target: { value: 'cm1' } })
    expect(useStudio.getState().guides.sdxl![0]!.map).toBe('cm1')
    await waitFor(() => expect(guide('Pose').getByRole('img', { name: 'Pose map' })).toBeTruthy())
    fireEvent.click(guide('Pose').getByRole('button', { name: 'Edit' }))
    expect(useStudio.getState().controlEdit).toMatchObject({ asset: 'cm1', model: 'sdxl' })
    await waitFor(() => expect(generateBtn().disabled).toBe(false))
    fireEvent.click(generateBtn())
    await waitFor(() => expect(posts('/api/generate')).toHaveLength(1))
    expect(posts('/api/generate')[0].addons).toEqual([{ id: 'union', strength: 1.2, image: 'cm1', mode: 'openpose', start: 0, end: 1 }])
    expect(posts('/api/controls/make')).toHaveLength(0)
  })

  it('a reference picture takes no control map source', async () => {
    controlMap('cm1', 'pose')
    await open()
    add('reference')
    expect(guide('Reference picture').queryByRole('radio', { name: 'Control map' })).toBeNull()
  })

  // A ready-made control picture (an OpenPose skeleton, a depth picture) from Media or a file is used as the map as is.
  it('uses a picture from Media or a file as the map as it is, without a detector', async () => {
    await open()
    typePrompt()
    add('pose')
    const use = () => guide('Pose').getByRole('button', { name: 'Use as is' }) as HTMLButtonElement
    fireEvent.click(guide('Pose').getByRole('radio', { name: 'Media' }))
    expect(use().disabled).toBe(true)
    fireEvent.change(guide('Pose').getByRole('combobox', { name: 'Picture' }), { target: { value: 'img1' } })
    fireEvent.click(use())
    expect(useStudio.getState().guides.sdxl![0]!.map).toBe('img1')
    // Not a control map: nothing to edit in the control editor.
    await waitFor(() => expect(guide('Pose').getByRole('img', { name: 'Pose map' })).toBeTruthy())
    expect(guide('Pose').queryByRole('button', { name: 'Edit' })).toBeNull()
    await waitFor(() => expect(generateBtn().disabled).toBe(false))
    fireEvent.click(generateBtn())
    await waitFor(() => expect(posts('/api/generate')).toHaveLength(1))
    expect(posts('/api/generate')[0].addons[0]).toMatchObject({ id: 'union', image: 'img1', mode: 'openpose' })
    expect(posts('/api/controls/make')).toHaveLength(0)

    // A file: imported, then used as it is.
    fireEvent.click(guide('Pose').getByRole('radio', { name: 'File' }))
    fireEvent.change(guide('Pose').getByRole('textbox', { name: 'File path' }), { target: { value: 'C:/My Pictures/사진.png' } })
    fireEvent.click(guide('Pose').getByRole('button', { name: 'Import' }))
    await waitFor(() => expect(use().disabled).toBe(false))
    fireEvent.click(use())
    expect(useStudio.getState().guides.sdxl![0]!.map).toBe('imp1')
  })

  it('says next to Generate why it cannot go yet, and nothing when it can', async () => {
    await open()
    expect(generateBtn().disabled).toBe(true)
    expect(why()).toBe('Prompt is empty.')
    expect(generateBtn().getAttribute('aria-describedby')).toBe(document.querySelector('.gen-why')!.id)
    typePrompt()
    expect(why()).toBeNull()
    add('pose')
    expect(why()).toBe('Pose: Make the map first.')
    controlMap('cm1', 'pose')
    fireEvent.click(guide('Pose').getByRole('radio', { name: 'Control map' }))
    fireEvent.change(guide('Pose').getByRole('combobox', { name: 'Map' }), { target: { value: 'cm1' } })
    await waitFor(() => expect(generateBtn().disabled).toBe(false))
    expect(why()).toBeNull()
    expect(generateBtn().hasAttribute('aria-describedby')).toBe(false)
  })

  it('a guide card that changes is scrolled so its top shows in the panel', async () => {
    const body = document.createElement('div')
    body.className = 'tab-body'
    document.body.appendChild(body)
    render(<GeneratePanel />, { container: body })
    await waitFor(() => expect(addGuide()).toBeTruthy())
    add('pose')
    const card = screen.getByRole('group', { name: 'Pose' })
    // The card's top is above what the panel shows (scrolled past it).
    body.scrollTop = 500
    body.getBoundingClientRect = () => ({ top: 100, bottom: 600, left: 0, right: 380, width: 380, height: 500 }) as DOMRect
    card.getBoundingClientRect = () => ({ top: 40, bottom: 640, left: 0, right: 380, width: 380, height: 600 }) as DOMRect
    fireEvent.click(guide('Pose').getByRole('radio', { name: 'Media' }))
    await waitFor(() => expect(body.scrollTop).toBe(500 - (100 - 40) - 8))
    body.remove()
  })

  it("the footer counts a DWPose map: the result is non-commercial", async () => {
    await open()
    add('pose')
    fireEvent.click(guide('Pose').getByRole('button', { name: 'Make map' }))
    await waitFor(() => expect(useStudio.getState().jobs.some((j) => j.id === 'cj1')).toBe(true))
    const foot = () => within(document.querySelector('.gen-foot') as HTMLElement)
    expect(document.querySelector('.gen-foot .licence-badge')).toBeNull()
    mapMade('map1', 'pose', { use: 'nonCommercial', credit: false }, 'dwpose')
    await waitFor(() => expect(foot().getByText('Non-commercial')).toBeTruthy())
  })

  it('reads in Korean', async () => {
    useStudio.setState({ lang: 'ko' })
    render(<GeneratePanel />)
    await screen.findByRole('textbox', { name: '프롬프트' })
    const menu = await screen.findByRole('combobox', { name: '가이드 추가' })
    expect(screen.getByText('가이드')).toBeTruthy()
    fireEvent.change(menu, { target: { value: 'pose' } })
    const g = within(screen.getByRole('group', { name: '포즈' }))
    expect(g.getByRole('radio', { name: '재생 헤드의 프레임' })).toBeTruthy()
    expect(g.getByRole('button', { name: '맵 만들기' })).toBeTruthy()
    expect(g.getByRole('radio', { name: /DWPose/ }).closest('label')!.textContent).toContain('비상업')
  })
  // 2d UX (brief item 2): the card says where its map's picture came from, as the editor's bar does.
  it('says under the thumbnail where the picture came from: a file, or a clip’s file and source time', async () => {
    await open()
    add('pose')
    pickMedia('Pose', 'img1')
    fireEvent.click(guide('Pose').getByRole('button', { name: 'Make map' }))
    await waitFor(() => expect(useStudio.getState().guides.sdxl![0]!.job).toBe('cj1'))
    mapMade()
    await waitFor(() => expect(guide('Pose').getByText('From: dancer.png')).toBeTruthy())
    // A map made from a frame of clip A (media/a.mp4) at 2.5 s of its source.
    const s = useStudio.getState()
    const ref = { ...s.project!.assets.img1!, id: 'ref9', path: 'generated/cj2/reference.png', role: 'reference', of: 'a', meta: { reference: { item: 'clipA', atSec: 2.5, sourceSec: 2.5 } } }
    const map = { ...s.project!.assets.map1!, id: 'map2', of: 'ref9', meta: { control: { kind: 'pose', detector: 'vitpose', label: { use: 'commercial', credit: false }, licence: 'Apache-2.0', settings: {}, from: { item: 'clipA', atSec: 2.5 } } } }
    act(() => {
      useStudio.setState({ project: { ...s.project!, assets: { ...s.project!.assets, ref9: ref, map2: map } } as never })
      useStudio.setState((x) => ({ guides: { sdxl: x.guides.sdxl!.map((g) => ({ ...g, map: 'map2' })) } }))
    })
    await waitFor(() => expect(guide('Pose').getByText('From: a.mp4 · 0:02.50')).toBeTruthy())
  })

  // Brief item 3: a guide made from the frame at the playhead takes another frame in one click; a pose edited by hand
  // is not replaced without asking (its joints would not come along).
  it('Use the frame at the playhead makes the map again from the frame now under it, asking first over an edited pose', async () => {
    await open()
    add('pose')
    fireEvent.click(guide('Pose').getByRole('button', { name: 'Make map' }))
    await waitFor(() => expect(posts('/api/controls/make')).toHaveLength(1))
    mapMade()
    const again = () => guide('Pose').getByRole('button', { name: 'Use frame' })
    await waitFor(() => expect(again()).toBeTruthy())
    expect(guide('Pose').queryByRole('button', { name: 'Make map' })).toBeNull()
    act(() => useStudio.getState().setPlayhead(90))
    fireEvent.click(again())
    await waitFor(() => expect(posts('/api/controls/make')).toHaveLength(2))
    expect(posts('/api/controls/make')[1].from).toEqual({ item: 'clipA', atSec: 3, sequence: useStudio.getState().currentSequence })
    // The pose was edited by hand: asked first; Cancel keeps it.
    act(() => {
      useStudio.setState((s) => {
        const m = s.project!.assets.map1!
        return { project: { ...s.project!, assets: { ...s.project!.assets, map1: { ...m, meta: { control: { ...(m.meta as any).control, edited: true } } } } } as never, jobs: s.jobs.map((j) => ({ ...j, state: 'done' as const })) }
      })
      useStudio.setState((x) => ({ guides: { sdxl: x.guides.sdxl!.map((g) => ({ ...g, job: undefined, map: 'map1' })) } }))
    })
    fireEvent.click(again())
    await waitFor(() => expect(useStudio.getState().confirm).not.toBeNull())
    expect(useStudio.getState().confirm!.text).toMatch(/joints you moved/)
    act(() => {
      const c = useStudio.getState().confirm!
      useStudio.setState({ confirm: null })
      c.resolve(false)
    })
    await new Promise((r) => setTimeout(r, 0))
    expect(posts('/api/controls/make')).toHaveLength(2)
    fireEvent.click(again())
    await waitFor(() => expect(useStudio.getState().confirm).not.toBeNull())
    act(() => {
      const c = useStudio.getState().confirm!
      useStudio.setState({ confirm: null })
      c.resolve(true)
    })
    await waitFor(() => expect(posts('/api/controls/make')).toHaveLength(3))
  })

  // Brief item 4: the Control map list shows the map in use, whatever made it (here a picture used as the map).
  it('the Control map list shows the map the guide uses', async () => {
    await open()
    add('pose')
    pickMedia('Pose', 'img1')
    fireEvent.click(guide('Pose').getByRole('button', { name: 'Use as is' }))
    fireEvent.click(guide('Pose').getByRole('radio', { name: 'Control map' }))
    const list = guide('Pose').getByRole('combobox', { name: 'Map' }) as HTMLSelectElement
    expect(list.value).toBe('img1')
    expect(list.selectedOptions[0]!.textContent).toBe('dancer.png')
  })

  // Brief item 4: a map job that ends does not pull the panel back to its card once the person scrolled away.
  it('a map job that ends does not scroll the panel back when the card is out of view', async () => {
    const body = document.createElement('div')
    body.className = 'tab-body'
    document.body.appendChild(body)
    render(<GeneratePanel />, { container: body })
    await waitFor(() => expect(addGuide()).toBeTruthy())
    add('pose')
    fireEvent.click(guide('Pose').getByRole('button', { name: 'Make map' }))
    await waitFor(() => expect(useStudio.getState().guides.sdxl![0]!.job).toBe('cj1'))
    const card = screen.getByRole('group', { name: 'Pose' })
    body.scrollTop = 900
    body.getBoundingClientRect = () => ({ top: 100, bottom: 600, left: 0, right: 380, width: 380, height: 500 }) as DOMRect
    card.getBoundingClientRect = () => ({ top: -900, bottom: -300, left: 0, right: 380, width: 380, height: 600 }) as DOMRect
    mapMade()
    await waitFor(() => expect(useStudio.getState().guides.sdxl![0]!.map).toBe('map1'))
    await new Promise((r) => setTimeout(r, 0))
    expect(body.scrollTop).toBe(900)
    body.remove()
  })

  // Audit 13: the greyed kinds say why.
  it('the kinds that cannot be added say one at a time', async () => {
    await open()
    add('depth')
    const opt = (v: string) => Array.from(addGuide().options).find((o) => o.value === v)!
    expect(opt('pose').textContent).toBe('Pose (one at a time)')
    expect(opt('reference').textContent).toBe('Reference picture')
  })
  // The coordinator's call (2026-12-10): a result is never made from the old map while the editor holds pose edits.
  it('Generate waits while the control editor holds unsent pose edits for this model', async () => {
    controlMap('cm1', 'pose')
    await open()
    typePrompt()
    add('pose')
    fireEvent.click(guide('Pose').getByRole('radio', { name: 'Control map' }))
    fireEvent.change(guide('Pose').getByRole('combobox', { name: 'Map' }), { target: { value: 'cm1' } })
    await waitFor(() => expect(generateBtn().disabled).toBe(false))
    const key = useStudio.getState().guides.sdxl![0]!.key
    act(() => useStudio.setState({ controlEdit: { asset: 'cm1', model: 'sdxl', key } }))
    expect(generateBtn().disabled).toBe(false)
    act(() => useStudio.setState({ controlEdit: { asset: 'cm1', model: 'sdxl', key, dirty: true } }))
    expect(generateBtn().disabled).toBe(true)
    expect(why()).toBe('Finish the pose: Done or Cancel.')
    act(() => useStudio.setState({ controlEdit: { asset: 'cm1', model: 'other', key, dirty: true } }))
    expect(generateBtn().disabled).toBe(false)
    act(() => useStudio.setState({ controlEdit: null, lang: 'ko' }))
    act(() => useStudio.setState({ controlEdit: { asset: 'cm1', model: 'sdxl', key, dirty: true } }))
    expect(why()).toBe('포즈를 마무리해 주세요: 완료 또는 취소.')
  })
  // Review: while this guide's map is open in the editor, what would replace its map waits.
  it('a guide whose map is open in the editor keeps its map: Make map, Use as the map and the Map list wait', async () => {
    controlMap('cm1', 'pose')
    await open()
    add('pose')
    pickMedia('Pose', 'img1')
    const key = useStudio.getState().guides.sdxl![0]!.key
    act(() => useStudio.setState((s) => ({ guides: { sdxl: s.guides.sdxl!.map((g) => ({ ...g, map: 'cm1' })) } })))
    const make = () => guide('Pose').getByRole('button', { name: 'Make map' }) as HTMLButtonElement
    const useAs = () => guide('Pose').getByRole('button', { name: 'Use as is' }) as HTMLButtonElement
    expect(make().disabled).toBe(false)
    act(() => useStudio.setState({ controlEdit: { asset: 'cm1', model: 'sdxl', key } }))
    expect(make().disabled).toBe(true)
    expect(useAs().disabled).toBe(true)
    expect(guide('Pose').getByText('The map is open in the editor.')).toBeTruthy()
    fireEvent.click(guide('Pose').getByRole('radio', { name: 'Control map' }))
    expect((guide('Pose').getByRole('combobox', { name: 'Map' }) as HTMLSelectElement).disabled).toBe(true)
    act(() => useStudio.setState({ controlEdit: null }))
    expect((guide('Pose').getByRole('combobox', { name: 'Map' }) as HTMLSelectElement).disabled).toBe(false)
  })
})
