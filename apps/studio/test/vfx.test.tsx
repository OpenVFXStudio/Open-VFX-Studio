// VFX in the studio (spec: Open-VFX-Studio-dev specs/2026-12-07-vfx-compositing-design.md): picking a subject on the
// preview (the Select tool) and the VFX tab.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { FoundBox, SubjectPicker } from '../src/preview/SubjectPicker'
import { Overlay } from '../src/preview/Overlay'
import { usePreviewPrefs } from '../src/preview/prefs'
import { clipPoint, cropStyle } from '../src/vfx'
import { clipValuesAt, NEUTRAL } from '@ovs/project/values'
import { VfxPanel } from '../src/panels/VfxPanel'
import { MediaPanel } from '../src/panels/MediaPanel'
import { useNeeds } from '../src/needs/state'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

type Call = { method: string; url: string; body: any }
let calls: Call[] = []
const posts = (url: string) => calls.filter((c) => c.method === 'POST' && c.url === url).map((c) => c.body)

beforeEach(() => {
  calls = []
  const fx = buildFixture()
  useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, playhead: 150, lang: 'en', vfxPick: { item: 'clipA', session: 's1', mask: null, atSec: 5 } })
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    calls.push({ method: init?.method ?? 'GET', url: u, body: init?.body ? JSON.parse(init.body) : undefined })
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (u === '/api/session') return ok({ mediaToken: 'mt' })
    if (u === '/api/vfx/pick/point') return ok({ mask: 'cache/pick/s1-1.png', atSec: 5 })
    if (u === '/api/vfx/mask') return ok({ id: 'j1', kind: 'vfx-mask', state: 'queued' })
    return ok({})
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ vfxPick: null })
})

function stage() {
  render(<SubjectPicker />)
  const el = screen.getByTestId('subject-picker')
  el.getBoundingClientRect = () => ({ left: 0, top: 0, width: 1000, height: 500, right: 1000, bottom: 500, x: 0, y: 0, toJSON: () => ({}) })
  return el
}
const click = (el: HTMLElement, x: number, y: number, altKey = false) => {
  fireEvent.mouseDown(el, { clientX: x, clientY: y, button: 0, altKey })
  fireEvent.mouseUp(el, { clientX: x, clientY: y, altKey })
}

describe('Select subject on the preview', () => {
  it('a click keeps, an Alt-click leaves out', async () => {
    const el = stage()
    click(el, 500, 250)
    await waitFor(() => expect(posts('/api/vfx/pick/point')).toHaveLength(1))
    expect(posts('/api/vfx/pick/point')[0]).toEqual({ session: 's1', target: { points: [{ x: 0.5, y: 0.5, keep: true }] } })
    click(el, 100, 50, true)
    await waitFor(() => expect(posts('/api/vfx/pick/point')).toHaveLength(2))
    expect(posts('/api/vfx/pick/point')[1].target.points).toEqual([{ x: 0.5, y: 0.5, keep: true }, { x: 0.1, y: 0.1, keep: false }])
    await waitFor(() => expect(useStudio.getState().vfxPick?.mask).toBe('cache/pick/s1-1.png'))
  })

  it('a drag is a box', async () => {
    const el = stage()
    fireEvent.mouseDown(el, { clientX: 100, clientY: 50, button: 0 })
    fireEvent.mouseUp(el, { clientX: 300, clientY: 150 })
    await waitFor(() => expect(posts('/api/vfx/pick/point')[0]?.target).toEqual({ box: { x: 0.1, y: 0.1, w: 0.2, h: 0.2 } }))
  })

  it('Escape leaves the tool', async () => {
    stage()
    fireEvent.keyDown(window, { key: 'Escape' })
    await waitFor(() => expect(posts('/api/vfx/pick/stop')).toEqual([{ session: 's1' }]))
    expect(useStudio.getState().vfxPick).toBeNull()
  })

  it('Track through the clip starts the mask job with the picked points', async () => {
    const el = stage()
    expect((screen.getByRole('button', { name: 'Track' }) as HTMLButtonElement).disabled).toBe(true)
    click(el, 500, 250)
    await waitFor(() => expect(posts('/api/vfx/pick/point')).toHaveLength(1))
    // The playhead moved meanwhile: tracking still starts from the frame that was picked on (5 s).
    useStudio.setState({ playhead: 240 })
    fireEvent.click(screen.getByRole('button', { name: 'Track' }))
    await waitFor(() => expect(posts('/api/vfx/mask')).toHaveLength(1))
    expect(posts('/api/vfx/mask')[0]).toMatchObject({ item: 'clipA', method: 'select', atSec: 5, target: { points: [{ x: 0.5, y: 0.5, keep: true }] }, actor: { kind: 'human', name: 'user' } })
    await waitFor(() => expect(useStudio.getState().vfxPick).toBeNull())
  })

  it('a click while SAM loads waits, says so, and is sent once it is ready', async () => {
    let ready: (r: Response) => void = () => undefined
    const base = globalThis.fetch as any
    vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
      if (String(url) === '/api/vfx/pick/start') {
        calls.push({ method: 'POST', url: String(url), body: JSON.parse(init!.body!) })
        return new Promise<Response>((r) => (ready = r))
      }
      return base(url, init)
    })
    useStudio.setState({ vfxPick: null, selection: ['clipA'] })
    render(
      <>
        <VfxPanel />
        <SubjectPicker />
      </>,
    )
    fireEvent.click(screen.getByRole('button', { name: 'Select subject' }))
    // The tool is there at once, before SAM has loaded.
    const el = await screen.findByTestId('subject-picker')
    el.getBoundingClientRect = () => ({ left: 0, top: 0, width: 1000, height: 500, right: 1000, bottom: 500, x: 0, y: 0, toJSON: () => ({}) })
    expect(screen.getByText(/Loading the model/)).toBeTruthy()
    click(el, 500, 250)
    expect(posts('/api/vfx/pick/point')).toHaveLength(0)
    expect(screen.getByText(/your click is kept/i)).toBeTruthy()
    ready(new Response(JSON.stringify({ session: 's9', atSec: 5, frame: 'cache/pick/s9-frame.png' }), { status: 200 }))
    await waitFor(() => expect(posts('/api/vfx/pick/point')).toHaveLength(1))
    expect(posts('/api/vfx/pick/point')[0]).toEqual({ session: 's9', target: { points: [{ x: 0.5, y: 0.5, keep: true }] } })
  })

  it('a session Cancelled while SAM loads is stopped when it answers', async () => {
    let ready: (r: Response) => void = () => undefined
    const base = globalThis.fetch as any
    vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
      if (String(url) === '/api/vfx/pick/start') return new Promise<Response>((r) => (ready = r))
      return base(url, init)
    })
    useStudio.setState({ vfxPick: null, selection: ['clipA'] })
    calls = []
    render(
      <>
        <VfxPanel />
        <SubjectPicker />
      </>,
    )
    fireEvent.click(screen.getByRole('button', { name: 'Select subject' }))
    await screen.findByTestId('subject-picker')
    fireEvent.keyDown(window, { key: 'Escape' })
    expect(useStudio.getState().vfxPick).toBeNull()
    ready(new Response(JSON.stringify({ session: 's7', atSec: 5 }), { status: 200 }))
    await waitFor(() => expect(posts('/api/vfx/pick/stop')).toEqual([{ session: 's7' }]))
    expect(useStudio.getState().vfxPick).toBeNull()
  })

  it('a new pick starts with no clicks from the last one', async () => {
    const el = stage()
    click(el, 100, 50)
    await waitFor(() => expect(posts('/api/vfx/pick/point')).toHaveLength(1))
    act(() => useStudio.setState({ vfxPick: { item: 'clipA', session: 's2', mask: null, atSec: 5 } }))
    click(el, 500, 250)
    await waitFor(() => expect(posts('/api/vfx/pick/point')).toHaveLength(2))
    expect(posts('/api/vfx/pick/point')[1]).toEqual({ session: 's2', target: { points: [{ x: 0.5, y: 0.5, keep: true }] } })
  })

  it('shows the frame it picks on, placed as the clip is', async () => {
    useStudio.setState({ vfxPick: { item: 'clipB', session: 's1', mask: 'cache/pick/s1-1.png', atSec: 5, frame: 'cache/pick/s1-frame.png' } })
    stage()
    const frame = (await screen.findByTestId('subject-frame')) as HTMLImageElement
    expect(frame.getAttribute('src')).toBe('/media/cache/pick/s1-frame.png?mt=mt')
    // clipB: half size, moved right by 480 and up by 270 px of the 1920×1080 frame. The box is the portrait picture
    // fitted to the frame (607.5 × 1080), scaled by its transform.
    const box = frame.closest('.subject-place') as HTMLElement
    expect(box.style.left).toBe('75%')
    expect(box.style.top).toBe('25%')
    expect(box.style.width).toBe('31.640625%')
    expect(box.style.transform).toBe('translate(-50%, -50%) scale(0.5, 0.5) rotate(0deg)')
    expect(screen.getByTestId('subject-mask').closest('.subject-place')).toBe(box)
    // Not flipped: the frame is shown the source's way round.
    expect(frame.parentElement!.style.transform).toBe('')
  })

  it('shows a flipped clip’s frame flipped', async () => {
    const sequences = structuredClone(useStudio.getState().sequences)
    const clip = [...sequences.values()][0]!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipB') as any
    clip.transform = { ...clip.transform, flipX: true }
    useStudio.setState({ sequences, vfxPick: { item: 'clipB', session: 's1', mask: null, atSec: 5, frame: 'cache/pick/s1-frame.png' } })
    stage()
    const frame = (await screen.findByTestId('subject-frame')) as HTMLImageElement
    expect(frame.parentElement!.style.transform).toBe('scale(-1, 1)')
  })

  it('places the frame it picks on from the clip’s values at that moment (keys worked out)', async () => {
    // clipB (in 30, from frame 100): picked at 5 s = frame 150 = source frame 80, halfway along x 0 → 960.
    const sequences = structuredClone(useStudio.getState().sequences)
    const clip = [...sequences.values()][0]!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipB') as any
    clip.transform = { ...clip.transform, x: { keys: [{ f: 30, v: 0 }, { f: 130, v: 960 }] } }
    useStudio.setState({ sequences, vfxPick: { item: 'clipB', session: 's1', mask: null, atSec: 5, frame: 'cache/pick/s1-frame.png' } })
    const el = stage()
    const frame = (await screen.findByTestId('subject-frame')) as HTMLImageElement
    expect((frame.closest('.subject-place') as HTMLElement).style.left).toBe('75%')
    // A click on the picture there is sent; one where the picture is at the key's start is not.
    click(el, 750, 125)
    await waitFor(() => expect(posts('/api/vfx/pick/point')).toHaveLength(1))
    click(el, 500, 125)
    expect(screen.getByText(/not on the clip/)).toBeTruthy()
  })

  it('a click off the clip’s picture is not sent, and the bar says why', async () => {
    useStudio.setState({ vfxPick: { item: 'clipB', session: 's1', mask: null, atSec: 5 } })
    const el = stage()
    click(el, 100, 400)
    expect(screen.getByText(/not on the clip/)).toBeTruthy()
    click(el, 750, 125)
    await waitFor(() => expect(posts('/api/vfx/pick/point')).toHaveLength(1))
    expect(posts('/api/vfx/pick/point')[0].target.points).toEqual([{ x: 0.75, y: 0.25, keep: true }])
  })

  it('takes the click alone: the comment tool steps aside', async () => {
    useStudio.setState({ vfxPick: null })
    render(
      <>
        <Overlay />
        <SubjectPicker />
      </>,
    )
    // The preview starts with Select; the person then takes the comment tool.
    act(() => usePreviewPrefs.getState().setTool('comment'))
    const overlay = screen.getByTestId('overlay')
    fireEvent.mouseDown(overlay, { clientX: 10, clientY: 10, button: 0 })
    fireEvent.mouseUp(window, { clientX: 10, clientY: 10 })
    expect(await screen.findByTestId('comment-form')).toBeTruthy()
    // Select subject opens: the half-made comment goes and the overlay takes no click while it is open.
    useStudio.setState({ vfxPick: { item: 'clipA', session: null, mask: null, atSec: 5 } })
    await waitFor(() => expect(screen.queryByTestId('comment-form')).toBeNull())
    fireEvent.mouseDown(overlay, { clientX: 10, clientY: 10, button: 0 })
    fireEvent.mouseUp(window, { clientX: 10, clientY: 10 })
    expect(screen.queryByTestId('comment-form')).toBeNull()
  })
})

describe('clipPoint: a preview click on the clip’s picture', () => {
  const T = { x: 0, y: 0, scale: 1, rotation: 0 }
  const near = (a: { x: number; y: number } | null, b: { x: number; y: number }) => {
    expect(a).not.toBeNull()
    expect(a!.x).toBeCloseTo(b.x, 6)
    expect(a!.y).toBeCloseTo(b.y, 6)
  }
  it('maps through the clip’s position, size and turn (as the core does)', () => {
    // 640×360 in 1920×1080, as the core's geometry tests.
    near(clipPoint({ x: 0.5, y: 0.5 }, T, 1920, 1080, 640, 360), { x: 0.5, y: 0.5 })
    near(clipPoint({ x: 0.25, y: 0.25 }, { ...T, scale: 0.5 }, 1920, 1080, 640, 360), { x: 0, y: 0 })
    near(clipPoint({ x: 0.5, y: 0.5 }, { ...T, x: 480, scale: 0.5 }, 1920, 1080, 640, 360), { x: 0, y: 0.5 })
    near(clipPoint({ x: 0.5 + 540 / 1920, y: 0.5 }, { ...T, rotation: 90 }, 1920, 1080, 640, 360), { x: 0.5, y: 0 })
    // Scaled up 2×: the frame's middle quarter is the whole picture's middle.
    near(clipPoint({ x: 0.75, y: 0.75 }, { ...T, scale: 2 }, 1920, 1080, 1920, 1080), { x: 0.625, y: 0.625 })
    // A portrait picture in a landscape frame: its left edge is at (1920 − 607.5) / 2.
    near(clipPoint({ x: 656.25 / 1920, y: 0.25 }, T, 1920, 1080, 360, 640), { x: 0, y: 0.25 })
  })
  it('is null off the picture', () => {
    expect(clipPoint({ x: 0.05, y: 0.05 }, { ...T, scale: 0.5 }, 1920, 1080, 640, 360)).toBeNull()
    expect(clipPoint({ x: 0.1, y: 0.5 }, T, 1920, 1080, 360, 640)).toBeNull()
  })
  it('knows flip, anchor and width scale (as the core’s vfx::geometry tests)', () => {
    // Flipped left to right, anchored at the picture's top-left corner, 2× wide at half size: it fills the frame's
    // top half, mirrored.
    const F = { ...NEUTRAL, scale: 0.5, scaleX: 2, anchorX: -960, anchorY: -540, flipX: true }
    near(clipPoint({ x: 0.25, y: 0.25 }, F, 1920, 1080, 640, 360), { x: 0.75, y: 0.5 })
    expect(clipPoint({ x: 0.25, y: 0.75 }, F, 1920, 1080, 640, 360)).toBeNull()
  })
  it('is null on a cropped-away part, also when flipped', () => {
    const C = { ...NEUTRAL, cropLeft: 0.25 }
    expect(clipPoint({ x: 0.1, y: 0.5 }, C, 1920, 1080, 640, 360)).toBeNull()
    near(clipPoint({ x: 0.3, y: 0.5 }, C, 1920, 1080, 640, 360), { x: 0.3, y: 0.5 })
    expect(clipPoint({ x: 0.1, y: 0.5 }, { ...C, flipX: true }, 1920, 1080, 640, 360)).toBeNull()
    near(clipPoint({ x: 0.3, y: 0.5 }, { ...C, flipX: true }, 1920, 1080, 640, 360), { x: 0.7, y: 0.5 })
  })
  it('places a shaken clip where its shake has moved it (clipValuesAt)', () => {
    const clip = {
      id: 'c', type: 'clip' as const, asset: 'a', start: 30, in: 10, out: 70, version: 1, volumeDb: 0,
      transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 },
      effects: [{ id: 'e1', effect: 'shake' as const, on: true, settings: { at: 0, length: 30, strength: 1 }, channels: { x: [{ f: 10, v: 0 }, { f: 20, v: 192 }, { f: 30, v: 0 }] } }],
    }
    // Timeline 40 is source frame 20: the picture is 192 px right, so the frame's 0.6 is its centre.
    near(clipPoint({ x: 0.6, y: 0.5 }, clipValuesAt(clip, 40), 1920, 1080, 640, 360), { x: 0.5, y: 0.5 })
  })
})

describe('cropStyle: a found object’s thumbnail', () => {
  it('fills the thumbnail with the object’s box, kept inside the picture', () => {
    // A 100×100 box in the middle of a 1000×500 picture, into a 64×48 thumbnail.
    const s = cropStyle({ x: 0.45, y: 0.4, w: 0.1, h: 0.2 }, 1000, 500, 64, 48)
    expect(s.backgroundSize).toBe('417.39px 208.7px')
    expect(s.backgroundPosition).toBe('-176.7px -80.35px')
    // At the picture's corner it does not run past it.
    expect(cropStyle({ x: 0, y: 0, w: 0.05, h: 0.1 }, 1000, 500, 64, 48).backgroundPosition).toBe('0px 0px')
  })
})

describe('VFX tab', () => {
  let reply: (url: string, body: any) => Response | undefined
  beforeEach(() => {
    reply = () => undefined
    const base = (globalThis.fetch as any)
    vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
      const body = init?.body ? JSON.parse(init.body) : undefined
      const r = reply(String(url), body)
      if (r) {
        calls.push({ method: init?.method ?? 'GET', url: String(url), body })
        return r
      }
      return base(url, init)
    })
    useStudio.setState({ vfxPick: null, vfxOffers: [], selection: ['clipA'] })
  })
  const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
  function withMask(fromSec = 2, toSec = 8) {
    const s = useStudio.getState()
    const project = structuredClone(s.project!)
    project.assets.ka = { ...project.assets.a!, id: 'ka', path: 'generated/j/mask.mkv', proxy: null, hasAudio: false, role: 'mask', of: 'a', maskFromSec: fromSec, maskToSec: toSec }
    const seqs = structuredClone(s.sequences)
    const clip = seqs.get(s.currentSequence!)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipA') as any
    clip.mask = { asset: 'ka', invert: false, feather: 2, grow: 0 }
    useStudio.setState({ project, sequences: seqs })
  }

  it('asks for a clip when none is selected', () => {
    useStudio.setState({ selection: [] })
    render(<VfxPanel />)
    expect(screen.getByText('Select a clip.')).toBeTruthy()
  })

  it('effects wait while an agent works', () => {
    withMask()
    useStudio.setState({ agentWork: { editing: [{ actor: 'Claude', runId: 'r9', description: 'Cut', sinceSec: 1 }], stopped: null } })
    render(<VfxPanel />)
    const waits = (e: HTMLElement) => (e as HTMLButtonElement).disabled
    expect([screen.getByRole('button', { name: 'Subject on top' }), screen.getByRole('checkbox', { name: 'Invert' }), screen.getByRole('button', { name: 'Remove mask' })].map(waits)).toEqual([true, true, true])
    useStudio.setState({ agentWork: { editing: [], stopped: null } })
  })

  it('changes the mask with its controls', async () => {
    withMask()
    render(<VfxPanel />)
    fireEvent.click(screen.getByRole('checkbox', { name: 'Invert' }))
    await waitFor(() => expect(posts('/api/vfx/mask/set')[0]).toMatchObject({ item: 'clipA', invert: true, actor: { kind: 'human', name: 'user' } }))
    fireEvent.click(screen.getByRole('button', { name: 'Remove mask' }))
    await waitFor(() => expect(posts('/api/vfx/mask/set')[1]).toMatchObject({ item: 'clipA', remove: true }))
  })

  it('warns when the clip shows time outside its mask', () => {
    withMask(2, 8)
    render(<VfxPanel />)
    expect(screen.getByText(/The mask covers only 0:02–0:08 of this clip/)).toBeTruthy()
  })

  it('a tool without its model opens the card, and installs nothing', async () => {
    reply = (u) =>
      u === '/api/vfx/mask'
        ? new Response(JSON.stringify({ error: { code: 'NeedsModel', message: 'This needs BiRefNet (download: 3.3 GB).', item: 'birefnet' } }), { status: 409 })
        : undefined
    render(<VfxPanel />)
    fireEvent.click(screen.getByRole('button', { name: 'Cut out person' }))
    await waitFor(() => expect(useNeeds.getState().need).toEqual({ tool: 'Cut out person', job: 'cut-out', model: 'birefnet' }))
    expect(screen.queryByRole('button', { name: 'Install' })).toBeNull()
    expect(calls.some((c) => /install/.test(c.url))).toBe(false)
  })

  it('names the model of a tool, and lets the person choose between several', async () => {
    const LAMA = { id: 'big-lama', name: 'LaMa (big)' }
    const OTHER = { id: 'svor', name: 'SVOR' }
    let first = LAMA
    const jobs = () => ({ jobs: { 'remove-object': first === LAMA ? [LAMA, OTHER] : [OTHER, LAMA], 'cut-out': [{ id: 'birefnet', name: 'BiRefNet' }] } })
    reply = (u, body) => {
      if (u !== '/api/vfx/models') return undefined
      if (body?.model === 'svor') first = OTHER
      return new Response(JSON.stringify(jobs()), { status: 200 })
    }
    render(<VfxPanel />)
    expect(await screen.findByText('Model: BiRefNet')).toBeTruthy()
    const choice = screen.getByRole('combobox', { name: 'Remove object: Model' }) as HTMLSelectElement
    expect(choice.value).toBe('big-lama')
    fireEvent.change(choice, { target: { value: 'svor' } })
    await waitFor(() => expect(choice.value).toBe('svor'))
    expect(posts('/api/vfx/models')).toEqual([{ job: 'remove-object', model: 'svor' }])
  })

  it('draws a clip larger: the sizes there are, the one chosen, and the card without a model', async () => {
    let sizes: Record<string, number[] | null> = { project: [1706, 960], '2x': [1920, 1080], '4x': null }
    let seeThrough = false
    let made: Response | undefined
    reply = (u, body) => (u.startsWith('/api/vfx/upscale?') ? ok({ from: [960, 540], sizes, seeThrough }) : u === '/api/vfx/upscale' && body ? made : undefined)
    const { unmount } = render(<VfxPanel />)
    const size = screen.getByRole('combobox', { name: 'New size' }) as HTMLSelectElement
    await waitFor(() => expect([...size.options].map((o) => o.text)).toEqual(['Project size · 1706 x 960', '2x · 1920 x 1080']))
    const go = screen.getByRole('button', { name: 'Upscale' })
    made = ok({ id: 'j', kind: 'vfx-upscale', state: 'queued' })
    fireEvent.click(go)
    await waitFor(() => expect(posts('/api/vfx/upscale')).toEqual([{ item: 'clipA', sequence: useStudio.getState().currentSequence, size: 'project', actor: { kind: 'human', name: 'user' } }]))
    await waitFor(() => expect(useStudio.getState().toast).toBe('Started. Follow it in Jobs.'))
    // Made before: it is there at once, and nothing was started.
    useStudio.setState({ toast: null })
    made = ok({ applied: true, asset: 'x' })
    fireEvent.change(size, { target: { value: '2x' } })
    fireEvent.click(go)
    await waitFor(() => expect(posts('/api/vfx/upscale')[1]).toMatchObject({ size: '2x' }))
    await waitFor(() => expect((go as HTMLButtonElement).disabled).toBe(false))
    expect(useStudio.getState().toast).toBeNull()
    made = new Response(JSON.stringify({ error: { code: 'NeedsModel', message: 'none' } }), { status: 409 })
    fireEvent.click(go)
    await waitFor(() => expect(useNeeds.getState().need).toEqual({ tool: 'Upscale', job: 'upscale-video' }))
    unmount()

    sizes = { project: null, '2x': [1920, 1080], '4x': null }
    const again = render(<VfxPanel />)
    expect(await screen.findByText(/enough pixels where it stands/)).toBeTruthy()
    expect((screen.getByRole('combobox', { name: 'New size' }) as HTMLSelectElement).value).toBe('2x')
    again.unmount()
    ;[sizes, seeThrough] = [{ project: null, '2x': null, '4x': null }, true]
    render(<VfxPanel />)
    expect(await screen.findByText(/see-through parts/)).toBeTruthy()
    expect((screen.getByRole('button', { name: 'Upscale' }) as HTMLButtonElement).disabled).toBe(true)
  })

  it('applies a mask a job could not apply', async () => {
    reply = (u) => (u.startsWith('/api/vfx/offers/') ? ok({ item: 'clipA' }) : undefined)
    useStudio.setState({ vfxOffers: [{ id: 'o1', item: 'clipA', sequence: 'q', asset: {}, by: 'claude-code', at: 0 }] })
    render(<VfxPanel />)
    expect(screen.getByText('A mask made by Claude Code is ready for this clip.')).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Apply mask' }))
    await waitFor(() => expect(calls.some((c) => c.url === '/api/vfx/offers/o1/apply')).toBe(true))
  })

  it('finds by words, then masks or removes one match', async () => {
    reply = (u) =>
      u === '/api/vfx/find'
        ? ok({ objects: [{ id: 1, label: 'cup', score: 0.9, box: { x: 0.1, y: 0.2, w: 0.3, h: 0.4 } }], image: 'iVBORw==' })
        : u === '/api/vfx/mask' || u === '/api/vfx/remove-object'
          ? ok({ id: 'j1', kind: 'vfx', state: 'queued' })
          : undefined
    render(<VfxPanel />)
    fireEvent.change(screen.getByRole('textbox', { name: 'What to find' }), { target: { value: 'cup' } })
    fireEvent.click(screen.getByRole('button', { name: 'Find' }))
    await waitFor(() => expect(posts('/api/vfx/find')[0]).toMatchObject({ item: 'clipA', query: 'cup', atSec: 5 }))
    expect(await screen.findByText('1 · cup')).toBeTruthy()
    // The boxes are of the frame that was searched, wherever the playhead is by now.
    act(() => useStudio.setState({ playhead: 270 }))
    fireEvent.click(screen.getByRole('button', { name: '1 · cup · 90%' }))
    expect(useStudio.getState().vfxTarget).toMatchObject({ atSec: 5 })
    fireEvent.click(screen.getByRole('button', { name: 'Mask 1' }))
    await waitFor(() => expect(posts('/api/vfx/mask')[0]).toMatchObject({ item: 'clipA', method: 'select', atSec: 5, target: { box: { x: 0.1, y: 0.2, w: 0.3, h: 0.4 } } }))
    fireEvent.click(screen.getByRole('button', { name: 'Remove 1' }))
    await waitFor(() => expect(posts('/api/vfx/remove-object')[0]).toMatchObject({ item: 'clipA', atSec: 5, target: { box: { x: 0.1, y: 0.2, w: 0.3, h: 0.4 } } }))
    expect(screen.getByText(/Busy backgrounds may flicker/)).toBeTruthy()
  })

  it('reads in Korean', () => {
    useStudio.setState({ lang: 'ko', selection: [] })
    render(<VfxPanel />)
    expect(screen.getByText('클립을 선택하세요.')).toBeTruthy()
  })

  it('shows the selected clip mask settings after switching clips (final review)', async () => {
    withMask()
    const s = useStudio.getState()
    const seqs = structuredClone(s.sequences)
    const b = seqs.get(s.currentSequence!)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipB') as any
    const project = structuredClone(s.project!)
    project.assets.kb = { ...project.assets.ka!, id: 'kb', of: 'b' }
    b.mask = { asset: 'kb', invert: false, feather: 30, grow: -5 }
    useStudio.setState({ project, sequences: seqs })
    const { rerender } = render(<VfxPanel />)
    expect((screen.getAllByRole('slider')[0] as HTMLInputElement).value).toBe('2')
    useStudio.setState({ selection: ['clipB'] })
    rerender(<VfxPanel />)
    expect((screen.getAllByRole('slider')[0] as HTMLInputElement).value).toBe('30')
    expect((screen.getAllByRole('slider')[1] as HTMLInputElement).value).toBe('-5')
    // Each has a field to type in, as the rows of the other tabs have.
    const soft = screen.getByRole('textbox', { name: 'Soft edge' }) as HTMLInputElement
    expect(soft.value).toBe('30')
    fireEvent.change(soft, { target: { value: '12' } })
    fireEvent.blur(soft)
    await waitFor(() => expect(posts('/api/vfx/mask/set')).toMatchObject([{ item: 'clipB', feather: 12 }]))
  })

  it('Select subject without a model opens the card', async () => {
    reply = (u) =>
      u === '/api/vfx/pick/start' ? new Response(JSON.stringify({ error: { code: 'NeedsModel', message: 'This needs SAM 2.1 (download: 3.7 GB).', item: 'sam2-hiera-large' } }), { status: 409 }) : undefined
    render(<VfxPanel />)
    fireEvent.click(screen.getByRole('button', { name: 'Select subject' }))
    await waitFor(() => expect(useNeeds.getState().need).toEqual({ tool: 'Select subject', job: 'segment', model: 'sam2-hiera-large' }))
  })

  it('Remove object waits for something picked or found', () => {
    render(<VfxPanel />)
    expect((screen.getByRole('button', { name: 'Remove object' }) as HTMLButtonElement).disabled).toBe(true)
    expect(screen.getByText('Select the object first.')).toBeTruthy()
  })

  it('Remove object paints out the picked subject and closes the Select tool', async () => {
    reply = (u) => (u === '/api/vfx/remove-object' ? ok({ id: 'j2', kind: 'vfx-remove', state: 'queued' }) : u === '/api/vfx/pick/stop' ? ok({}) : undefined)
    useStudio.setState({
      vfxPick: { item: 'clipA', session: 's1', mask: 'cache/pick/s1-1.png', atSec: 5 },
      vfxTarget: { item: 'clipA', target: { points: [{ x: 0.4, y: 0.6, keep: true }] }, atSec: 5, from: 'pick' },
    })
    render(<VfxPanel />)
    calls = []
    expect(screen.getByText('Removes the subject you picked.')).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Remove object' }))
    await waitFor(() => expect(posts('/api/vfx/remove-object')).toHaveLength(1))
    expect(posts('/api/vfx/remove-object')[0]).toMatchObject({ item: 'clipA', atSec: 5, target: { points: [{ x: 0.4, y: 0.6, keep: true }] }, actor: { kind: 'human', name: 'user' } })
    await waitFor(() => expect(useStudio.getState().vfxPick).toBeNull())
    expect(posts('/api/vfx/pick/stop')).toEqual([{ session: 's1' }])
    expect(useStudio.getState().toast).toBe('Started. Follow it in Jobs.')
  })

  it('found objects are told apart: numbers, thumbnails, their box on the preview', async () => {
    const cups = [
      { id: 1, label: 'cup', score: 0.91, box: { x: 0.1, y: 0.2, w: 0.2, h: 0.3 }, crop: { x: 0.1, y: 0.2, w: 0.2, h: 0.3 } },
      { id: 2, label: 'cup', score: 0.42, box: { x: 0.6, y: 0.5, w: 0.1, h: 0.2 }, crop: { x: 0.6, y: 0.5, w: 0.1, h: 0.2 } },
    ]
    reply = (u) =>
      u === '/api/vfx/find'
        ? ok({ objects: cups, image: 'iVBORw==', size: { w: 1920, h: 1080 } })
        : u === '/api/vfx/remove-object'
          ? ok({ id: 'j3', kind: 'vfx-remove', state: 'queued' })
          : undefined
    render(<VfxPanel />)
    fireEvent.change(screen.getByRole('textbox', { name: 'What to find' }), { target: { value: 'cup' } })
    fireEvent.click(screen.getByRole('button', { name: 'Find' }))
    const second = await screen.findByRole('button', { name: /^2 · cup/ })
    expect(screen.getByRole('button', { name: /^1 · cup · 91%/ })).toBeTruthy()
    expect(second.textContent).toContain('42%')
    // Each has a thumbnail cut from the found picture.
    const thumb = screen.getByTestId('found-thumb-2')
    expect(thumb.style.backgroundImage).toContain('data:image/png;base64,iVBORw==')
    expect(thumb.style.backgroundSize).not.toBe('')
    // Pointing at one marks its box on the preview; leaving it takes the mark away.
    fireEvent.mouseEnter(second)
    expect(useStudio.getState().vfxShow).toEqual({ item: 'clipA', box: cups[1]!.box, n: 2 })
    fireEvent.mouseLeave(second)
    expect(useStudio.getState().vfxShow).toBeNull()
    // Choosing one keeps its mark and makes it what Remove object acts on.
    fireEvent.click(second)
    expect(second.getAttribute('aria-pressed')).toBe('true')
    expect(useStudio.getState().vfxShow).toEqual({ item: 'clipA', box: cups[1]!.box, n: 2 })
    expect(screen.getByText('Removes found object 2.')).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Remove object' }))
    await waitFor(() => expect(posts('/api/vfx/remove-object')[0]).toMatchObject({ item: 'clipA', target: { box: cups[1]!.box } }))
  })

  it('the preview marks the found object with its box and number', () => {
    useStudio.setState({ vfxShow: { item: 'clipA', box: { x: 0.1, y: 0.2, w: 0.3, h: 0.4 }, n: 2 } })
    render(<FoundBox />)
    const box = screen.getByTestId('found-box')
    expect(box.style.left).toBe('10%')
    expect(box.style.top).toBe('20%')
    expect(box.style.width).toBe('30%')
    expect(box.style.height).toBe('40%')
    expect(box.textContent).toBe('2')
  })

  it('backgrounds are pictures with thumbnails and their prompt as the name', async () => {
    reply = (u) => (u === '/api/vfx/replace-background' ? ok({ id: 'j4', kind: 'vfx-mask', state: 'queued' }) : undefined)
    const s = useStudio.getState()
    const project = structuredClone(s.project!)
    project.assets.g1 = { ...project.assets.a!, id: 'g1', kind: 'image', path: 'generated/j1/image.png', proxy: null, hasAudio: false, meta: { recipe: { inputs: { prompt: 'a quiet beach at dawn' } } } } as any
    project.assets.g2 = { ...project.assets.a!, id: 'g2', kind: 'image', path: 'generated/j2/image.png', proxy: null, hasAudio: false, meta: { recipe: { inputs: { prompt: 'a neon city street' } } } } as any
    useStudio.setState({ project })
    render(<VfxPanel />)
    const list = screen.getByRole('radiogroup', { name: 'Background' })
    expect(list.querySelectorAll('.media-thumb').length).toBeGreaterThanOrEqual(3)
    expect((screen.getByRole('button', { name: 'Replace background' }) as HTMLButtonElement).disabled).toBe(true)
    fireEvent.click(screen.getByRole('radio', { name: /a neon city street/ }))
    expect(screen.getByRole('radio', { name: /a neon city street/ }).getAttribute('aria-checked')).toBe('true')
    fireEvent.click(screen.getByRole('button', { name: 'Replace background' }))
    await waitFor(() => expect(posts('/api/vfx/replace-background')[0]).toMatchObject({ item: 'clipA', asset: 'g2' }))
  })
})

describe('Media tab', () => {
  it('does not list mask files as media', () => {
    const s = useStudio.getState()
    const project = structuredClone(s.project!)
    project.assets.ka = { ...project.assets.a!, id: 'ka', path: 'generated/j/mask.mkv', proxy: null, hasAudio: false, role: 'mask', of: 'a', maskFromSec: 0, maskToSec: 5 }
    useStudio.setState({ project })
    render(<MediaPanel />)
    expect(screen.queryByText('mask.mkv')).toBeNull()
  })
})
